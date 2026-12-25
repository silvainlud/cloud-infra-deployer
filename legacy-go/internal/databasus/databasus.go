// Package databasus est le client de l'API de Databasus (contrat figé sur le tag v3.67.1 : openapi.yaml du dépôt
// databasus/databasus, extrait dans internal/fakedatabasus/openapi-v3.67.1-extrait.yaml et appliqué par ce faux serveur).
// Authentification : POST /sessions (compte technique) puis « Authorization: Bearer <jeton> ». Aucun corps de requête
// ni secret n'apparaît dans une erreur.
package databasus

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"strings"
	"time"
)

// VersionCiblee est la version de Databasus dont le contrat est figé.
const VersionCiblee = "3.67.1"

type Client struct {
	Base  string // https://databasus.example (le préfixe /api/v1 est ajouté)
	HTTP  *http.Client
	token string
}

func New(base string) *Client {
	return &Client{Base: strings.TrimRight(base, "/"), HTTP: &http.Client{Timeout: 60 * time.Second}}
}

// ErreurAPI : réponse « Problem » (RFC 9457) de Databasus.
type ErreurAPI struct {
	Status int
	Code   string
	Detail string
	Champs []string
}

func (e *ErreurAPI) Error() string {
	m := fmt.Sprintf("databasus : HTTP %d", e.Status)
	if e.Code != "" {
		m += " " + e.Code
	}
	if e.Detail != "" {
		m += " : " + e.Detail
	}
	if len(e.Champs) > 0 {
		m += " (" + strings.Join(e.Champs, " ; ") + ")"
	}
	return m
}

func tronquer(s string, n int) string {
	if len(s) > n {
		return s[:n]
	}
	return s
}

func (c *Client) do(ctx context.Context, methode, chemin string, requete url.Values, corps, dest any) error {
	u := c.Base + "/api/v1" + chemin
	if len(requete) > 0 {
		u += "?" + requete.Encode()
	}
	var r io.Reader
	if corps != nil {
		b, err := json.Marshal(corps)
		if err != nil {
			return err
		}
		r = bytes.NewReader(b)
	}
	req, err := http.NewRequestWithContext(ctx, methode, u, r)
	if err != nil {
		return errors.New("databasus : URL invalide")
	}
	req.Header.Set("Accept", "application/json")
	if corps != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	if c.token != "" {
		req.Header.Set("Authorization", "Bearer "+c.token)
	}
	h := c.HTTP
	if h == nil {
		h = http.DefaultClient
	}
	resp, err := h.Do(req)
	if err != nil {
		var ue *url.Error
		if errors.As(err, &ue) {
			err = ue.Err
		}
		return fmt.Errorf("databasus : %w", err)
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 8<<20))
	if resp.StatusCode >= 300 {
		var p struct {
			Code   string `json:"code"`
			Detail string `json:"detail"`
			Errors []struct {
				Field  string `json:"field"`
				Detail string `json:"detail"`
			} `json:"errors"`
		}
		json.Unmarshal(b, &p)
		e := &ErreurAPI{Status: resp.StatusCode, Code: p.Code, Detail: tronquer(p.Detail, 300)}
		for _, f := range p.Errors {
			e.Champs = append(e.Champs, tronquer(f.Field+" : "+f.Detail, 200))
		}
		return e
	}
	if dest != nil && len(b) > 0 {
		if err := json.Unmarshal(b, dest); err != nil {
			return errors.New("databasus : réponse illisible")
		}
	}
	return nil
}

// ---- session et système ----

// Connexion ouvre une session (compte technique sans second facteur) et mémorise le jeton.
func (c *Client) Connexion(ctx context.Context, email, mdp string) error {
	var r struct {
		Outcome string `json:"outcome"`
		Token   string `json:"token"`
	}
	if err := c.do(ctx, "POST", "/sessions", nil, map[string]string{"email": email, "password": mdp}, &r); err != nil {
		return err
	}
	if r.Outcome != "COMPLETED" || r.Token == "" {
		return errors.New("databasus : connexion incomplète (code par e-mail exigé ? utilisez un compte technique sans second facteur)")
	}
	c.token = r.Token
	return nil
}

func (c *Client) Version(ctx context.Context) (string, error) {
	var r struct {
		Version string `json:"version"`
	}
	err := c.do(ctx, "GET", "/system/version", nil, nil, &r)
	return r.Version, err
}

// ---- pagination ----

type page[T any] struct {
	Items      []T    `json:"items"`
	NextCursor string `json:"nextCursor"`
}

func lister[T any](ctx context.Context, c *Client, chemin string, q url.Values) ([]T, error) {
	var out []T
	after := ""
	for i := 0; i < 1000; i++ {
		v := url.Values{}
		for k, x := range q {
			v[k] = x
		}
		v.Set("limit", "100")
		if after != "" {
			v.Set("after", after)
		}
		var p page[T]
		if err := c.do(ctx, "GET", chemin, v, nil, &p); err != nil {
			return nil, err
		}
		out = append(out, p.Items...)
		if p.NextCursor == "" {
			return out, nil
		}
		after = p.NextCursor
	}
	return nil, errors.New("databasus : pagination sans fin")
}

// ---- espaces de travail ----

type Espace struct {
	ID   string `json:"id"`
	Name string `json:"name"`
}

func (c *Client) ListerEspaces(ctx context.Context) ([]Espace, error) {
	return lister[Espace](ctx, c, "/workspaces", nil)
}

func (c *Client) CreerEspace(ctx context.Context, nom string) (Espace, error) {
	var e Espace
	err := c.do(ctx, "POST", "/workspaces", nil, map[string]string{"name": nom}, &e)
	return e, err
}

// ---- stockages S3 ----

type StockageS3 struct {
	Type                 string `json:"type"` // S3
	S3Bucket             string `json:"s3Bucket"`
	S3Region             string `json:"s3Region,omitempty"`
	S3AccessKey          string `json:"s3AccessKey,omitempty"`
	S3SecretKey          string `json:"s3SecretKey,omitempty"`
	S3Endpoint           string `json:"s3Endpoint,omitempty"`
	S3Prefix             string `json:"s3Prefix,omitempty"`
	IsVirtualHostedStyle bool   `json:"isVirtualHostedStyle"`
	IsSkipTLSVerify      bool   `json:"isSkipTlsVerify"`
}

// Stockage tel que listé (sans secrets) ; Settings.Type vaut S3 pour les stockages que gère le deployer.
type Stockage struct {
	ID       string     `json:"id"`
	Name     string     `json:"name"`
	Settings StockageS3 `json:"settings"`
}

func (c *Client) ListerStockages(ctx context.Context, espace string) ([]Stockage, error) {
	return lister[Stockage](ctx, c, "/storages", url.Values{"workspaceId": {espace}})
}

func (c *Client) CreerStockage(ctx context.Context, espace, nom string, s StockageS3) (Stockage, error) {
	var r Stockage
	err := c.do(ctx, "POST", "/storages", nil, map[string]any{"workspaceId": espace, "name": nom, "settings": s}, &r)
	return r, err
}

func (c *Client) MajStockage(ctx context.Context, id, nom string, s StockageS3) (Stockage, error) {
	var r Stockage
	err := c.do(ctx, "PUT", "/storages/"+url.PathEscape(id), nil, map[string]any{"name": nom, "settings": s}, &r)
	return r, err
}

// ---- notifiers (webhook) ----

type EnteteWebhook struct {
	Name  string `json:"name"`
	Value string `json:"value,omitempty"`
}

type Webhook struct {
	Type               string          `json:"type"` // WEBHOOK
	WebhookURL         string          `json:"webhookUrl"`
	WebhookMethod      string          `json:"webhookMethod"`
	BodyTemplate       string          `json:"bodyTemplate,omitempty"`
	Headers            []EnteteWebhook `json:"headers"`
	AcceptedCategories []string        `json:"acceptedCategories"`
}

type Notifier struct {
	ID       string  `json:"id"`
	Name     string  `json:"name"`
	Settings Webhook `json:"settings"`
}

func (c *Client) ListerNotifiers(ctx context.Context, espace string) ([]Notifier, error) {
	return lister[Notifier](ctx, c, "/notifiers", url.Values{"workspaceId": {espace}})
}

func (c *Client) CreerNotifier(ctx context.Context, espace, nom string, w Webhook) (Notifier, error) {
	var r Notifier
	err := c.do(ctx, "POST", "/notifiers", nil, map[string]any{"workspaceId": espace, "name": nom, "settings": w}, &r)
	return r, err
}

func (c *Client) MajNotifier(ctx context.Context, id, nom string, w Webhook) (Notifier, error) {
	var r Notifier
	err := c.do(ctx, "PUT", "/notifiers/"+url.PathEscape(id), nil, map[string]any{"name": nom, "settings": w}, &r)
	return r, err
}

// ---- bases ----

type SSHDesactive struct {
	IsEnabled bool `json:"isEnabled"`
}

// ReglagesBase : sous-ensemble commun des deux moteurs (les champs inutiles à un moteur sont omis).
type ReglagesBase struct {
	Type     string `json:"type"` // POSTGRES_LOGICAL | MONGODB
	Host     string `json:"host"`
	Port     int    `json:"port,omitempty"`
	Username string `json:"username"`
	Password string `json:"password,omitempty"`
	Database string `json:"database,omitempty"`
	// PostgreSQL
	SSLMode           string   `json:"sslMode,omitempty"`
	IncludeSchemas    []string `json:"includeSchemas,omitempty"`
	ExcludeTables     []string `json:"excludeTables,omitempty"`
	ExcludeTableData  []string `json:"excludeTableData,omitempty"`
	IsSkipUserMapping bool     `json:"isSkipUserMappings,omitempty"`
	// MongoDB
	AuthDatabase       string       `json:"authDatabase,omitempty"`
	IsHTTPS            bool         `json:"isHttps,omitempty"`
	IsSRV              bool         `json:"isSrv,omitempty"`
	IsDirectConnection bool         `json:"isDirectConnection,omitempty"`
	ExcludeCollections []string     `json:"excludeCollections,omitempty"`
	CPUCount           int          `json:"cpuCount"`
	SSHTunnel          SSHDesactive `json:"sshTunnel"`
}

// MarshalJSON garantit les tableaux vides (champs requis) pour chaque moteur.
func (r ReglagesBase) MarshalJSON() ([]byte, error) {
	type alias ReglagesBase
	m := map[string]any{}
	b, _ := json.Marshal(alias(r))
	json.Unmarshal(b, &m)
	switch r.Type {
	case "POSTGRES_LOGICAL":
		for _, k := range []string{"includeSchemas", "excludeTables", "excludeTableData"} {
			if _, ok := m[k]; !ok {
				m[k] = []string{}
			}
		}
		if _, ok := m["isSkipUserMappings"]; !ok {
			m["isSkipUserMappings"] = false
		}
	case "MONGODB":
		if _, ok := m["excludeCollections"]; !ok {
			m["excludeCollections"] = []string{}
		}
		for _, k := range []string{"isHttps", "isSrv", "isDirectConnection"} {
			if _, ok := m[k]; !ok {
				m[k] = false
			}
		}
	}
	return json.Marshal(m)
}

type Base struct {
	ID          string       `json:"id"`
	Name        string       `json:"name"`
	WorkspaceID string       `json:"workspaceId"`
	Settings    ReglagesBase `json:"settings"`
	NotifierIDs []string     `json:"notifierIds"`
}

func (c *Client) ListerBases(ctx context.Context, espace string) ([]Base, error) {
	return lister[Base](ctx, c, "/databases", url.Values{"workspaceId": {espace}})
}

type CompteLimite struct {
	Username string `json:"username"`
	Password string `json:"password"`
}

type VerifCompte struct {
	IsAdvisable bool     `json:"isAdvisable"`
	Privileges  []string `json:"privileges"`
}

func (c *Client) VerifierCompteLimite(ctx context.Context, espace string, r ReglagesBase) (VerifCompte, error) {
	var v VerifCompte
	err := c.do(ctx, "POST", "/limited-user-checks", nil, map[string]any{"workspaceId": espace, "settings": r}, &v)
	return v, err
}

// CreerCompteLimite crée sur le serveur de la base un compte en lecture seule (nom et mot de passe générés, renvoyés une fois).
func (c *Client) CreerCompteLimite(ctx context.Context, espace string, r ReglagesBase) (CompteLimite, error) {
	var v CompteLimite
	err := c.do(ctx, "POST", "/limited-users", nil, map[string]any{"workspaceId": espace, "settings": r}, &v)
	return v, err
}

func (c *Client) CreerBase(ctx context.Context, espace, nom string, r ReglagesBase, notifiers []string) (Base, error) {
	if notifiers == nil {
		notifiers = []string{}
	}
	var b Base
	err := c.do(ctx, "POST", "/databases", nil, map[string]any{"workspaceId": espace, "name": nom, "settings": r, "notifierIds": notifiers}, &b)
	return b, err
}

func (c *Client) MajBase(ctx context.Context, id, nom string, r ReglagesBase, notifiers []string) (Base, error) {
	if notifiers == nil {
		notifiers = []string{}
	}
	var b Base
	err := c.do(ctx, "PUT", "/databases/"+url.PathEscape(id), nil, map[string]any{"name": nom, "settings": r, "notifierIds": notifiers}, &b)
	return b, err
}

// ---- configuration de sauvegarde (logique) ----

type Planning struct {
	Type           string `json:"type"` // CRON
	CronExpression string `json:"cronExpression,omitempty"`
}

type RetentionGFS struct {
	Policy    string `json:"policy"` // GFS
	Period    string `json:"period"`
	Count     int    `json:"count"`
	GFSHours  int    `json:"gfsHours"`
	GFSDays   int    `json:"gfsDays"`
	GFSWeeks  int    `json:"gfsWeeks"`
	GFSMonths int    `json:"gfsMonths"`
	GFSYears  int    `json:"gfsYears"`
}

type ReglagesSauvegarde struct {
	Type                 string       `json:"type"` // LOGICAL
	Schedule             Planning     `json:"schedule"`
	Retention            RetentionGFS `json:"retention"`
	IsRetryIfFailed      bool         `json:"isRetryIfFailed"`
	MaxFailedTriesCount  int          `json:"maxFailedTriesCount"`
	NotificationTriggers []string     `json:"notificationTriggers"`
}

type ConfigSauvegarde struct {
	DatabaseID       string             `json:"databaseId,omitempty"`
	IsBackupsEnabled bool               `json:"isBackupsEnabled"`
	StorageID        *string            `json:"storageId"`
	Encryption       string             `json:"encryption"`
	Settings         ReglagesSauvegarde `json:"settings"`
}

func (c *Client) LireConfigSauvegarde(ctx context.Context, idBase string) (ConfigSauvegarde, error) {
	var r ConfigSauvegarde
	err := c.do(ctx, "GET", "/backup-configs/"+url.PathEscape(idBase), nil, nil, &r)
	return r, err
}

func (c *Client) EnregistrerConfigSauvegarde(ctx context.Context, idBase string, cfg ConfigSauvegarde) (ConfigSauvegarde, error) {
	cfg.DatabaseID = ""
	var r ConfigSauvegarde
	err := c.do(ctx, "PUT", "/backup-configs/"+url.PathEscape(idBase), nil, cfg, &r)
	return r, err
}
