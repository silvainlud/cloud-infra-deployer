// Package healthchecks est le client minimal de l'API v3 de Healthchecks.io (auto-hébergé, v5.0.3 lu dans son code source) :
// upsert d'un check par slug, lecture, suppression. Une clé d'API par projet (namespace) : en-tête X-Api-Key.
// La clé n'apparaît jamais dans une erreur ni un journal.
package healthchecks

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"sort"
	"strings"
	"time"
)

// Marque du deployer : seuls les checks qui la portent peuvent être supprimés par lui.
const TagGere = "cloud-infra-deployer"

// TagCrons marque les checks des crons applicatifs (internal/synccrons) : la synchronisation des sauvegardes les ignore et ne les écrase jamais.
const TagCrons = "cloud-infra-crons"

// Mots-clés des corps du webhook Databasus (backup_notification_service.go) : « ❌ Backup failed for database … » et
// « ✅ Backup completed for database … ».
const (
	MotSucces = "Backup completed"
	MotEchec  = "Backup failed"
)

type Client struct {
	Base string // https://hc.example (sans /api)
	Cle  string
	HTTP *http.Client
}

func New(base, cle string) *Client {
	return &Client{Base: strings.TrimRight(base, "/"), Cle: cle, HTTP: &http.Client{Timeout: 30 * time.Second}}
}

// Spec : état voulu d'un check (champs de POST /api/v3/checks/).
type Spec struct {
	Name     string
	Slug     string
	Tags     string
	Desc     string
	Schedule string // cron à cinq champs
	Tz       string
	// TimeoutSec : période attendue entre deux pings (check « simple »). Exclusif de Schedule : s'il est non nul, schedule et tz ne sont pas envoyés.
	TimeoutSec        int
	GraceSec          int
	Methods           string // "POST" : seules les requêtes POST comptent
	FilterHTTPBody    bool
	SuccessKw         string
	FailureKw         string
	FilterDefaultFail bool
	// Channels : « * » (tous), identifiants séparés par des virgules, ou vide (aucun) ; ignoré si ChannelsSet est faux.
	Channels    string
	ChannelsSet bool
}

// Canal : intégration d'un projet (GET /api/v3/channels/).
type Canal struct {
	ID   string `json:"id"`
	Name string `json:"name"`
	Kind string `json:"kind"`
}

// Check : état lu.
type Check struct {
	UUID              string `json:"uuid"`
	Name              string `json:"name"`
	Slug              string `json:"slug"`
	Tags              string `json:"tags"`
	Desc              string `json:"desc"`
	Schedule          string `json:"schedule"`
	Tz                string `json:"tz"`
	Timeout           int    `json:"timeout"`
	Grace             int    `json:"grace"`
	Methods           string `json:"methods"`
	FilterHTTPBody    bool   `json:"filter_http_body"`
	SuccessKw         string `json:"success_kw"`
	FailureKw         string `json:"failure_kw"`
	FilterDefaultFail bool   `json:"filter_default_fail"`
	Status            string `json:"status"`
	Channels          string `json:"channels"` // identifiants séparés par des virgules
}

// Differences liste les champs de c qui ne correspondent pas à l'état voulu (vide = inchangé).
func (s Spec) Differences(c Check) []string {
	var d []string
	add := func(ok bool, nom string) {
		if !ok {
			d = append(d, nom)
		}
	}
	add(s.Name == c.Name, "name")
	add(s.Tags == c.Tags, "tags")
	add(s.Desc == c.Desc, "desc")
	if s.TimeoutSec > 0 {
		add(s.TimeoutSec == c.Timeout && c.Schedule == "", "timeout")
	} else {
		add(s.Schedule == c.Schedule, "schedule")
		add(s.Tz == c.Tz, "tz")
	}
	add(s.GraceSec == c.Grace, "grace")
	add(s.Methods == c.Methods, "methods")
	add(s.FilterHTTPBody == c.FilterHTTPBody, "filter_http_body")
	add(s.SuccessKw == c.SuccessKw, "success_kw")
	add(s.FailureKw == c.FailureKw, "failure_kw")
	add(s.FilterDefaultFail == c.FilterDefaultFail, "filter_default_fail")
	if s.ChannelsSet && !memesCanaux(s.Channels, c.Channels) {
		d = append(d, "channels")
	}
	return d
}

func memesCanaux(a, b string) bool {
	norm := func(s string) string {
		var p []string
		for _, x := range strings.Split(s, ",") {
			if x = strings.TrimSpace(x); x != "" {
				p = append(p, x)
			}
		}
		sort.Strings(p)
		return strings.Join(p, ",")
	}
	return norm(a) == norm(b)
}

// Erreur HTTP sans secret.
type ErreurHTTP struct {
	Code    int
	Message string
}

func (e *ErreurHTTP) Error() string {
	if e.Message != "" {
		return fmt.Sprintf("healthchecks : HTTP %d : %s", e.Code, e.Message)
	}
	return fmt.Sprintf("healthchecks : HTTP %d", e.Code)
}

func (c *Client) do(ctx context.Context, methode, chemin string, corps any, dest any) (int, error) {
	var r io.Reader
	if corps != nil {
		b, _ := json.Marshal(corps)
		r = bytes.NewReader(b)
	}
	req, err := http.NewRequestWithContext(ctx, methode, c.Base+chemin, r)
	if err != nil {
		return 0, errors.New("healthchecks : URL invalide")
	}
	req.Header.Set("X-Api-Key", c.Cle)
	req.Header.Set("Accept", "application/json")
	if corps != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	h := c.HTTP
	if h == nil {
		h = http.DefaultClient
	}
	resp, err := h.Do(req)
	if err != nil {
		var ue *url.Error
		if errors.As(err, &ue) {
			err = ue.Err // sans l'URL
		}
		return 0, fmt.Errorf("healthchecks : %w", err)
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if resp.StatusCode >= 300 {
		var e struct {
			Error string `json:"error"`
		}
		json.Unmarshal(b, &e)
		if len(e.Error) > 200 {
			e.Error = e.Error[:200]
		}
		return resp.StatusCode, &ErreurHTTP{Code: resp.StatusCode, Message: e.Error}
	}
	if dest != nil {
		if err := json.Unmarshal(b, dest); err != nil {
			return resp.StatusCode, errors.New("healthchecks : réponse illisible")
		}
	}
	return resp.StatusCode, nil
}

// Lister renvoie les checks du projet de la clé.
func (c *Client) Lister(ctx context.Context) ([]Check, error) {
	var r struct {
		Checks []Check `json:"checks"`
	}
	if _, err := c.do(ctx, "GET", "/api/v3/checks/", nil, &r); err != nil {
		return nil, err
	}
	return r.Checks, nil
}

// Canaux liste les intégrations du projet de la clé d'API.
func (c *Client) Canaux(ctx context.Context) ([]Canal, error) {
	var r struct {
		Channels []Canal `json:"channels"`
	}
	if _, err := c.do(ctx, "GET", "/api/v3/channels/", nil, &r); err != nil {
		return nil, err
	}
	return r.Channels, nil
}

// Lire renvoie le check de ce slug, nil s'il n'existe pas.
func (c *Client) Lire(ctx context.Context, slug string) (*Check, error) {
	var r struct {
		Checks []Check `json:"checks"`
	}
	if _, err := c.do(ctx, "GET", "/api/v3/checks/?slug="+url.QueryEscape(slug), nil, &r); err != nil {
		return nil, err
	}
	for i := range r.Checks {
		if r.Checks[i].Slug == slug {
			return &r.Checks[i], nil
		}
	}
	return nil, nil
}

// corps construit le corps JSON d'un check ; unique non vide = upsert par ces champs.
func (s Spec) corps(unique bool) map[string]any {
	corps := map[string]any{
		"name":                s.Name,
		"slug":                s.Slug,
		"tags":                s.Tags,
		"desc":                s.Desc,
		"grace":               s.GraceSec,
		"methods":             s.Methods,
		"filter_http_body":    s.FilterHTTPBody,
		"success_kw":          s.SuccessKw,
		"failure_kw":          s.FailureKw,
		"filter_default_fail": s.FilterDefaultFail,
	}
	if unique {
		corps["unique"] = []string{"slug"}
	}
	if s.TimeoutSec > 0 {
		corps["timeout"] = s.TimeoutSec
	} else {
		corps["schedule"] = s.Schedule
		corps["tz"] = s.Tz
	}
	if s.ChannelsSet {
		corps["channels"] = s.Channels
	}
	return corps
}

// Upsert crée ou met à jour le check de ce slug (unique: ["slug"]) ; cree vaut vrai pour un code 201.
func (c *Client) Upsert(ctx context.Context, s Spec) (Check, bool, error) {
	var ck Check
	code, err := c.do(ctx, "POST", "/api/v3/checks/", s.corps(true), &ck)
	if err != nil {
		return Check{}, false, err
	}
	return ck, code == 201, nil
}

// LireUUID renvoie le check de cet uuid dans le projet de la clé, nil s'il n'existe pas (404).
func (c *Client) LireUUID(ctx context.Context, uuid string) (*Check, error) {
	var ck Check
	if _, err := c.do(ctx, "GET", "/api/v3/checks/"+url.PathEscape(uuid), nil, &ck); err != nil {
		var h *ErreurHTTP
		if errors.As(err, &h) && h.Code == 404 {
			return nil, nil
		}
		return nil, err
	}
	return &ck, nil
}

// MettreAJour modifie le check de cet uuid (POST /api/v3/checks/<uuid>) : sert à reprendre un check existant (lui donner son slug,
// ses tags) sans changer son uuid, donc son URL de ping et son historique.
func (c *Client) MettreAJour(ctx context.Context, uuid string, s Spec) (Check, error) {
	var ck Check
	_, err := c.do(ctx, "POST", "/api/v3/checks/"+url.PathEscape(uuid), s.corps(false), &ck)
	return ck, err
}

// Pause met le check en pause (aucune alerte) ; un nouveau ping le réactive.
func (c *Client) Pause(ctx context.Context, uuid string) error {
	_, err := c.do(ctx, "POST", "/api/v3/checks/"+url.PathEscape(uuid)+"/pause", map[string]any{}, nil)
	return err
}

// Supprimer retire un check par uuid.
func (c *Client) Supprimer(ctx context.Context, uuid string) error {
	_, err := c.do(ctx, "DELETE", "/api/v3/checks/"+url.PathEscape(uuid), nil, nil)
	return err
}

// Gere : le check porte la marque du deployer.
func (ck Check) Gere() bool {
	for _, t := range strings.Fields(ck.Tags) {
		if t == TagGere {
			return true
		}
	}
	return false
}

// APourTag : le check porte exactement ce tag (les tags sont séparés par des espaces).
func (ck Check) APourTag(tag string) bool {
	for _, t := range strings.Fields(ck.Tags) {
		if t == tag {
			return true
		}
	}
	return false
}
