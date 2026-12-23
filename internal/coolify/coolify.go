// Package coolify : client minimal de l'API Coolify, limité à ce que le proxy utilise
// (lire/écrire UNE variable, déclencher un déploiement, lire son état et la santé).
package coolify

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"net/http"
	"net/url"
	"regexp"
	"strings"
	"time"
)

// CheminEnvsDefaut est la route des variables d'une application ; à confirmer sur la version de Coolify installée
// (point ouvert) et surchargeable par GATEWAY_COOLIFY_ENVS_PATH.
const CheminEnvsDefaut = "/api/v1/applications/{uuid}/envs"

// Hote : hôte de l'URL Coolify (jamais le jeton), pour les journaux.
func (c *Client) Hote() string {
	if u, err := url.Parse(c.Base); err == nil && u.Host != "" {
		return u.Host
	}
	return "(URL illisible)"
}

// ErrIndisponible couvre erreurs réseau et réponses 5xx.
var ErrIndisponible = errors.New("coolify indisponible")

type Client struct {
	Base      string // https://coolify.example.org, sans slash final
	Token     string
	CheminEnv string
	HTTP      *http.Client
}

// NormaliserBase tolère un slash final et un suffixe /api ou /api/v1 déjà présent (les routes l'ajoutent elles-mêmes).
func NormaliserBase(base string) string {
	b := strings.TrimRight(strings.TrimSpace(base), "/")
	for _, suf := range []string{"/api/v1", "/api"} {
		if strings.HasSuffix(b, suf) {
			return strings.TrimRight(strings.TrimSuffix(b, suf), "/")
		}
	}
	return b
}

func New(base, token string) *Client {
	return &Client{Base: NormaliserBase(base), Token: token, CheminEnv: CheminEnvsDefaut,
		HTTP: &http.Client{Timeout: 20 * time.Second}}
}

// ErreurHTTP : réponse 3xx/4xx de Coolify (route inexistante, jeton refusé, valeur rejetée…).
type ErreurHTTP struct {
	Code    int
	Op      string
	Methode string
	Chemin  string // sans query ni jeton
	Message string // champ « message » du corps JSON de Coolify (200 caractères au plus), vide si le corps n'est pas du JSON
}

func (e *ErreurHTTP) Error() string {
	s := fmt.Sprintf("coolify: %s: %s %s: HTTP %d", e.Op, e.Methode, e.Chemin, e.Code)
	if e.Message != "" {
		s += " : " + e.Message
	}
	return s
}

// messageCoolify extrait le champ « message » d'un corps d'erreur JSON (ex. {"message":"Project not found."}), tronqué ;
// vide si le corps n'est pas du JSON. Seul ce champ est repris : jamais d'en-tête, de jeton ni le reste du corps.
func messageCoolify(corps []byte) string {
	var r struct {
		Message string `json:"message"`
	}
	if json.Unmarshal(corps, &r) != nil {
		return ""
	}
	m := strings.Join(strings.Fields(r.Message), " ")
	if rs := []rune(m); len(rs) > 200 {
		m = string(rs[:200]) + "…"
	}
	return m
}

// Resume : texte sans secret, destiné à l'appelant (méthode, chemin, indice).
func (e *ErreurHTTP) Resume() string {
	return fmt.Sprintf("Coolify a répondu HTTP %d (%s : %s %s)%s", e.Code, e.Op, e.Methode, e.Chemin, e.Indice())
}

// Indice propose une cause probable selon le code.
func (e *ErreurHTTP) Indice() string {
	switch e.Code {
	case 404:
		return ". Indice : uuid d'application inconnu ou route DEPLOY_COOLIFY_ENVS_PATH inadaptée à cette version de Coolify"
	case 401, 403:
		return ". Indice : jeton Coolify refusé ou droits insuffisants (lecture, écriture, déploiement)"
	case 422:
		return ". Indice : Coolify a refusé la valeur ou le nom de variable"
	}
	return ""
}

// Le jeton n'est jamais inclus dans les erreurs.
func (c *Client) do(ctx context.Context, op, method, path string, body any, out any) error {
	chemin, _, _ := strings.Cut(path, "?")
	var rd io.Reader
	if body != nil {
		b, _ := json.Marshal(body)
		rd = bytes.NewReader(b)
	}
	req, err := http.NewRequestWithContext(ctx, method, c.Base+path, rd)
	if err != nil {
		return err
	}
	req.Header.Set("Authorization", "Bearer "+c.Token)
	req.Header.Set("Accept", "application/json")
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	resp, err := c.HTTP.Do(req)
	if err != nil {
		return fmt.Errorf("%w: %s: %s %s: réseau", ErrIndisponible, op, method, chemin)
	}
	defer resp.Body.Close()
	data, _ := io.ReadAll(io.LimitReader(resp.Body, 4<<20))
	if resp.StatusCode >= 500 {
		return fmt.Errorf("%w: %s: %s %s: HTTP %d", ErrIndisponible, op, method, chemin, resp.StatusCode)
	}
	if resp.StatusCode >= 300 {
		return &ErreurHTTP{Code: resp.StatusCode, Op: op, Methode: method, Chemin: chemin, Message: messageCoolify(data)}
	}
	if out != nil {
		if err := json.Unmarshal(data, out); err != nil {
			return fmt.Errorf("coolify: %s: réponse illisible", op)
		}
	}
	return nil
}

func (c *Client) envPath(uuid string) string {
	return strings.ReplaceAll(c.CheminEnv, "{uuid}", url.PathEscape(uuid))
}

type envVar struct {
	UUID  string `json:"uuid"`
	Key   string `json:"key"`
	Value string `json:"value"`
	// RealValue : valeur résolue par Coolify (variables partagées {{team.X}} remplacées) ; vide selon les versions.
	RealValue   string `json:"real_value"`
	IsPreview   bool   `json:"is_preview"`
	IsLiteral   bool   `json:"is_literal"`
	IsMultiline bool   `json:"is_multiline"`
}

// GetEnv lit la valeur d'une variable (hors preview).
func (c *Client) GetEnv(ctx context.Context, uuid, nom string) (string, bool, error) {
	var l []envVar
	if err := c.do(ctx, "lecture variable", http.MethodGet, c.envPath(uuid), nil, &l); err != nil {
		return "", false, err
	}
	for _, e := range l {
		if e.Key == nom && !e.IsPreview {
			return e.Value, true, nil
		}
	}
	return "", false, nil
}

// Variable : valeur d'une variable Coolify et provenance (jamais journalisée).
type Variable struct {
	Valeur string
	Source string // « real_value » (valeur résolue : variables partagées et références remplacées) ou « value »
	// Entouree : des guillemets englobants ont été retirés (variable multiligne ou littérale).
	Entouree bool
	// Reference : la valeur enregistrée dans Coolify est une référence ({{environment.X}}, {{project.X}}, {{team.X}} ou ${X}). Résolue si Source vaut
	// « real_value » ; sinon la valeur lue est la référence elle-même (l'API publique ne permet pas de lire les variables partagées).
	Reference bool
}

var reReference = regexp.MustCompile(`\{\{[^}]*\}\}|\$\{[^}]*\}`)

// LireVariable lit la valeur d'une variable d'une application ou d'un service Docker Compose (typ : application | service).
// Sans la permission read:sensitive du jeton, Coolify peut renvoyer une valeur masquée : le contrôle est fait par l'appelant.
func (c *Client) LireVariable(ctx context.Context, typ, uuid, nom string) (string, bool, error) {
	v, ok, err := c.LireVariableDetail(ctx, typ, uuid, nom)
	return v.Valeur, ok, err
}

// LireVariableDetail : comme LireVariable avec la provenance. `real_value` (valeur résolue) est préférée à `value` quand elle est
// renvoyée ; les entrées de prévisualisation sont ignorées ; des guillemets englobants ne sont retirés que pour une variable
// marquée multiligne ou littérale.
func (c *Client) LireVariableDetail(ctx context.Context, typ, uuid, nom string) (Variable, bool, error) {
	chemin := c.envPath(uuid)
	if typ == "database" {
		return Variable{}, false, errors.New("lecture des variables d'une base de données Coolify non prise en charge (type database)")
	}
	if typ == "service" {
		chemin = "/api/v1/services/" + url.PathEscape(uuid) + "/envs"
	}
	var l []envVar
	if err := c.do(ctx, "lecture variable", http.MethodGet, chemin, nil, &l); err != nil {
		return Variable{}, false, err
	}
	for _, e := range l {
		if e.Key != nom || e.IsPreview {
			continue
		}
		v := Variable{Valeur: e.Value, Source: "value", Reference: reReference.MatchString(e.Value)}
		if e.RealValue != "" {
			v.Valeur, v.Source = e.RealValue, "real_value"
		}
		if (e.IsMultiline || e.IsLiteral) && len(v.Valeur) >= 2 {
			if p, d := v.Valeur[0], v.Valeur[len(v.Valeur)-1]; p == d && (p == '"' || p == '\'') {
				v.Valeur, v.Entouree = v.Valeur[1:len(v.Valeur)-1], true
			}
		}
		return v, true, nil
	}
	return Variable{}, false, nil
}

// SetEnv écrit la variable : PATCH si elle existe, POST sinon.
func (c *Client) SetEnv(ctx context.Context, uuid, nom, valeur string, existe bool) error {
	body := map[string]any{"key": nom, "value": valeur, "is_preview": false}
	method := http.MethodPost
	if existe {
		method = http.MethodPatch
	}
	return c.do(ctx, "écriture variable", method, c.envPath(uuid), body, nil)
}

// Deploy déclenche le déploiement et renvoie l'uuid du déploiement. L'API documentée actuelle est
// POST /api/v1/deploy?uuid=… ; les versions plus anciennes n'acceptent que GET : repli sur GET si POST est refusé (404/405).
func (c *Client) Deploy(ctx context.Context, uuid string) (string, error) {
	chemin := "/api/v1/deploy?uuid=" + url.QueryEscape(uuid) + "&force=false"
	var r struct {
		Deployments []struct {
			DeploymentUUID string `json:"deployment_uuid"`
			ResourceUUID   string `json:"resource_uuid"`
		} `json:"deployments"`
	}
	err := c.do(ctx, "déclenchement", http.MethodPost, chemin, nil, &r)
	var h *ErreurHTTP
	if errors.As(err, &h) && (h.Code == http.StatusNotFound || h.Code == http.StatusMethodNotAllowed) {
		err = c.do(ctx, "déclenchement", http.MethodGet, chemin, nil, &r)
	}
	if err != nil {
		return "", err
	}
	for _, d := range r.Deployments {
		if d.DeploymentUUID != "" && (d.ResourceUUID == "" || d.ResourceUUID == uuid) {
			return d.DeploymentUUID, nil
		}
	}
	return "", errors.New("coolify: déploiement non créé")
}

type EtatDeploiement struct {
	Statut string `json:"status"` // queued, in_progress, finished, failed, cancelled-by-user
	Commit string `json:"commit"`
}

func (c *Client) Deploiement(ctx context.Context, deployUUID string) (EtatDeploiement, error) {
	var e EtatDeploiement
	err := c.do(ctx, "état du déploiement", http.MethodGet, "/api/v1/deployments/"+url.PathEscape(deployUUID), nil, &e)
	return e, err
}

// Sante renvoie l'état de l'application (ex. running:healthy).
func (c *Client) Sante(ctx context.Context, uuid string) (string, error) {
	var r struct {
		Status string `json:"status"`
	}
	err := c.do(ctx, "santé", http.MethodGet, "/api/v1/applications/"+url.PathEscape(uuid), nil, &r)
	return r.Status, err
}

// LirePartagee lit une variable partagée Coolify. Portées de l'API publique : team (GET /team/envs), project
// (GET /projects/{uuid}/envs) et environment (GET /projects/{uuid}/environments/{nom ou uuid}/envs). Le schéma de réponse n'étant pas
// documenté, on lit une liste d'objets {key, value, real_value} ; `real_value` est préférée si elle est renseignée.
func (c *Client) LirePartagee(ctx context.Context, portee, projet, environnement, nom string) (string, bool, error) {
	var chemin string
	switch portee {
	case "team":
		chemin = "/api/v1/team/envs"
	case "project":
		if projet == "" {
			return "", false, errors.New("portée project : uuid du projet inconnu (champ projet de la ressource dans sauvegardes.ressources)")
		}
		chemin = "/api/v1/projects/" + url.PathEscape(projet) + "/envs"
	case "environment":
		if projet == "" || environnement == "" {
			return "", false, errors.New("portée environment : uuid du projet et environnement inconnus (champs projet et environnement de la ressource dans sauvegardes.ressources)")
		}
		chemin = "/api/v1/projects/" + url.PathEscape(projet) + "/environments/" + url.PathEscape(environnement) + "/envs"
	default:
		return "", false, fmt.Errorf("portée %q inconnue", portee)
	}
	var l []envVar
	if err := c.do(ctx, "lecture variable partagée", http.MethodGet, chemin, nil, &l); err != nil {
		return "", false, err
	}
	for _, e := range l {
		if e.Key == nom {
			if e.RealValue != "" {
				return e.RealValue, true, nil
			}
			return e.Value, true, nil
		}
	}
	return "", false, nil
}
