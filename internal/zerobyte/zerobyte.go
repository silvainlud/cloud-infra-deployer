// Package zerobyte est le client de l'API REST de Zerobyte (contrat relevé dans le code de la version v0.47.1 :
// app/server/modules/{volumes,repositories,backups,notifications} et packages/contracts).
// Authentification : en-tête « x-api-key » (clé créée à la main dans l'interface, liée à un utilisateur et une organisation).
// Aucun corps de requête, aucune clé ni aucun secret n'apparaît dans une erreur.
package zerobyte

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

// VersionCiblee est la version de Zerobyte dont le contrat est relevé.
const VersionCiblee = "0.47.1"

// SecretMasque : valeur renvoyée à la place d'un secret dans les réponses de Zerobyte.
const SecretMasque = "__ZEROBYTE_STORED_SECRET__"

type Client struct {
	Base string // https://zerobyte.example (le préfixe /api/v1 est ajouté)
	HTTP *http.Client
	cle  string
}

func New(base, cle string) *Client {
	return &Client{Base: strings.TrimRight(base, "/"), cle: cle, HTTP: &http.Client{Timeout: 60 * time.Second}}
}

// ErreurAPI : réponse d'erreur de Zerobyte (corps JSON {message} ou texte).
type ErreurAPI struct {
	Status  int
	Message string
}

func (e *ErreurAPI) Error() string {
	m := fmt.Sprintf("zerobyte : HTTP %d", e.Status)
	if e.Message != "" {
		m += " : " + e.Message
	}
	return m
}

func tronquer(s string, n int) string {
	if len(s) > n {
		return s[:n]
	}
	return s
}

func (c *Client) do(ctx context.Context, methode, chemin string, corps, dest any) error {
	var r io.Reader
	if corps != nil {
		b, err := json.Marshal(corps)
		if err != nil {
			return err
		}
		r = bytes.NewReader(b)
	}
	req, err := http.NewRequestWithContext(ctx, methode, c.Base+"/api/v1"+chemin, r)
	if err != nil {
		return errors.New("zerobyte : URL invalide")
	}
	req.Header.Set("Accept", "application/json")
	if corps != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	if c.cle != "" {
		req.Header.Set("x-api-key", c.cle)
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
		return fmt.Errorf("zerobyte : %w", err)
	}
	defer resp.Body.Close()
	b, _ := io.ReadAll(io.LimitReader(resp.Body, 16<<20))
	if resp.StatusCode >= 300 {
		var p struct {
			Message string `json:"message"`
			Error   string `json:"error"`
		}
		json.Unmarshal(b, &p)
		m := p.Message
		if m == "" {
			m = p.Error
		}
		if m == "" && len(b) > 0 && b[0] != '<' {
			m = string(b)
		}
		return &ErreurAPI{Status: resp.StatusCode, Message: tronquer(m, 300)}
	}
	if dest != nil && len(b) > 0 {
		if err := json.Unmarshal(b, dest); err != nil {
			return errors.New("zerobyte : réponse illisible")
		}
	}
	return nil
}

// ---- dépôts (repositories) ----

// ConfigDepot : configuration d'un dépôt restic. Les secrets sont masqués (SecretMasque) dans les réponses.
type ConfigDepot struct {
	Backend         string `json:"backend"`
	Endpoint        string `json:"endpoint,omitempty"`
	Bucket          string `json:"bucket,omitempty"`
	Region          string `json:"region,omitempty"`
	AccessKeyID     string `json:"accessKeyId,omitempty"`
	SecretAccessKey string `json:"secretAccessKey,omitempty"`
	CustomPassword  string `json:"customPassword,omitempty"`
	IsExisting      bool   `json:"isExistingRepository,omitempty"`
}

type Depot struct {
	ID              string      `json:"id"`
	ShortID         string      `json:"shortId"`
	Name            string      `json:"name"`
	Type            string      `json:"type"`
	Config          ConfigDepot `json:"config"`
	CompressionMode string      `json:"compressionMode"`
}

// MajCompressionDepot ne modifie QUE le mode de compression d'un dépôt (PATCH /repositories/:shortId {compressionMode} : ni la
// configuration, ni les secrets, ni le nom ne sont envoyés).
func (c *Client) MajCompressionDepot(ctx context.Context, shortID, mode string) error {
	return c.do(ctx, "PATCH", "/repositories/"+url.PathEscape(shortID), map[string]string{"compressionMode": mode}, nil)
}

type CreationDepot struct {
	Name            string      `json:"name"`
	CompressionMode string      `json:"compressionMode,omitempty"`
	Config          ConfigDepot `json:"config"`
}

func (c *Client) Depots(ctx context.Context) ([]Depot, error) {
	var out []Depot
	return out, c.do(ctx, "GET", "/repositories", nil, &out)
}

// CreerDepot renvoie le dépôt créé (la réponse de Zerobyte est {message, repository:{id,shortId,name}}).
func (c *Client) CreerDepot(ctx context.Context, d CreationDepot) (Depot, error) {
	var r struct {
		Repository Depot `json:"repository"`
	}
	err := c.do(ctx, "POST", "/repositories", d, &r)
	return r.Repository, err
}

// ---- volumes ----

type ConfigVolume struct {
	Backend string `json:"backend,omitempty"`
	Path    string `json:"path,omitempty"`
}

type EmplacementVolume struct {
	Machine  string `json:"machine"`
	Location string `json:"location"`
	Path     string `json:"path"`
}

type Volume struct {
	ID             int                `json:"id"`
	ShortID        string             `json:"shortId"`
	Name           string             `json:"name"`
	SourceKind     string             `json:"sourceKind"` // managed | filesystem
	Config         ConfigVolume       `json:"config"`
	SourceLocation *EmplacementVolume `json:"sourceLocation"`
}

// CreationVolume : corps de POST /volumes (union discriminée sur sourceKind).
type CreationVolume struct {
	SourceKind    string        `json:"sourceKind"`
	Name          string        `json:"name"`
	Config        *ConfigVolume `json:"config,omitempty"`        // managed
	AgentID       string        `json:"agentId,omitempty"`       // filesystem
	TrustedRootID string        `json:"trustedRootId,omitempty"` // filesystem
	RelativePath  string        `json:"relativePath,omitempty"`  // filesystem : RELATIF à la racine de confiance, jamais « / » (« Trusted source path must be relative ») ; vide = la racine
}

type RacineMachine struct {
	ID        string `json:"id"`
	Label     string `json:"label"`
	CanBackup bool   `json:"canBackup"`
}

type Machine struct {
	ID           string          `json:"id"`
	Name         string          `json:"name"`
	Status       string          `json:"status"`
	TrustedRoots []RacineMachine `json:"trustedRoots"`
}

func (c *Client) Volumes(ctx context.Context) ([]Volume, error) {
	var out []Volume
	return out, c.do(ctx, "GET", "/volumes", nil, &out)
}

func (c *Client) Machines(ctx context.Context) ([]Machine, error) {
	var out []Machine
	return out, c.do(ctx, "GET", "/volumes/source-machines", nil, &out)
}

func (c *Client) CreerVolume(ctx context.Context, v CreationVolume) (Volume, error) {
	var out Volume
	return out, c.do(ctx, "POST", "/volumes", v, &out)
}

func (c *Client) SupprimerVolume(ctx context.Context, shortID string) error {
	return c.do(ctx, "DELETE", "/volumes/"+url.PathEscape(shortID), nil, nil)
}

// ---- destinations de notification ----

// ConfigDestination : destination « generic » (webhook). Seul ce type est géré par le deployer.
type ConfigDestination struct {
	Type        string `json:"type"`
	URL         string `json:"url"`
	Method      string `json:"method"`
	ContentType string `json:"contentType,omitempty"`
	UseJSON     bool   `json:"useJson,omitempty"`
	TitleKey    string `json:"titleKey,omitempty"`
	MessageKey  string `json:"messageKey,omitempty"`
}

type Destination struct {
	ID      int               `json:"id"`
	Name    string            `json:"name"`
	Enabled bool              `json:"enabled"`
	Type    string            `json:"type"`
	Config  ConfigDestination `json:"config"`
}

func (c *Client) Destinations(ctx context.Context) ([]Destination, error) {
	var out []Destination
	return out, c.do(ctx, "GET", "/notifications/destinations", nil, &out)
}

func (c *Client) CreerDestination(ctx context.Context, nom string, cfg ConfigDestination) (Destination, error) {
	var out Destination
	return out, c.do(ctx, "POST", "/notifications/destinations", map[string]any{"name": nom, "config": cfg}, &out)
}

func (c *Client) MajDestination(ctx context.Context, id int, nom string, cfg ConfigDestination) (Destination, error) {
	var out Destination
	return out, c.do(ctx, "PATCH", fmt.Sprintf("/notifications/destinations/%d", id), map[string]any{"name": nom, "enabled": true, "config": cfg}, &out)
}

func (c *Client) SupprimerDestination(ctx context.Context, id int) error {
	return c.do(ctx, "DELETE", fmt.Sprintf("/notifications/destinations/%d", id), nil, nil)
}

// ---- plannings (backup schedules) ----

// Retention : seuls les niveaux > 0 sont envoyés (une politique vide deviendrait « jamais d'oubli »).
type Retention struct {
	KeepLast    int `json:"keepLast,omitempty"`
	KeepHourly  int `json:"keepHourly,omitempty"`
	KeepDaily   int `json:"keepDaily,omitempty"`
	KeepWeekly  int `json:"keepWeekly,omitempty"`
	KeepMonthly int `json:"keepMonthly,omitempty"`
	KeepYearly  int `json:"keepYearly,omitempty"`
}

func (r Retention) Vide() bool { return r == Retention{} }

type RefNom struct {
	ShortID string `json:"shortId"`
	Name    string `json:"name"`
}

type Planning struct {
	ID              int        `json:"id"`
	ShortID         string     `json:"shortId"`
	Name            string     `json:"name"`
	VolumeID        int        `json:"volumeId"`
	RepositoryID    string     `json:"repositoryId"`
	Enabled         bool       `json:"enabled"`
	CronExpression  string     `json:"cronExpression"`
	Retention       *Retention `json:"retentionPolicy"`
	ExcludePatterns []string   `json:"excludePatterns"`
	IncludePaths    []string   `json:"includePaths"`
	MaxRetries      int        `json:"maxRetries"`
	// RetryDelay : délai entre essais en minutes (la liste le convertit depuis des millisecondes).
	RetryDelay int `json:"retryDelay"`
	// RetentionBrute : politique de rétention telle que lue (conserve keepLast, keepWithinDuration… pour un renommage sans perte).
	RetentionBrute json.RawMessage `json:"-"`
	Volume         *RefNom         `json:"volume"`
	Repository     *RefNom         `json:"repository"`
	Notifications  []Affecte       `json:"notifications"`
}

// UnmarshalJSON conserve aussi la rétention brute.
func (p *Planning) UnmarshalJSON(b []byte) error {
	type alias Planning
	var a alias
	if err := json.Unmarshal(b, &a); err != nil {
		return err
	}
	var r struct {
		Retention json.RawMessage `json:"retentionPolicy"`
	}
	if err := json.Unmarshal(b, &r); err != nil {
		return err
	}
	*p = Planning(a)
	if s := strings.TrimSpace(string(r.Retention)); s != "" && s != "null" {
		p.RetentionBrute = r.Retention
	}
	return nil
}

// ActiverPlanning active ou désactive un planning (PATCH /backups/:shortId/enabled : aucun autre champ n'est touché).
func (c *Client) ActiverPlanning(ctx context.Context, shortID string, actif bool) error {
	return c.do(ctx, "PATCH", "/backups/"+url.PathEscape(shortID)+"/enabled", map[string]bool{"enabled": actif}, nil)
}

// RenommerPlanning change le nom d'un planning existant. Zerobyte n'a pas de route dédiée : PATCH /backups/:shortId exige repositoryId et
// cronExpression, et remplace la rétention, maxRetries et retryDelay par ceux du corps (valeurs par défaut s'ils manquent) : on renvoie donc
// les valeurs lues, la rétention telle quelle ; les autres champs absents du corps restent inchangés.
func (c *Client) RenommerPlanning(ctx context.Context, p Planning, nom string) error {
	corps := struct {
		Name           string          `json:"name"`
		RepositoryID   string          `json:"repositoryId"`
		Enabled        bool            `json:"enabled"`
		CronExpression string          `json:"cronExpression"`
		Retention      json.RawMessage `json:"retentionPolicy,omitempty"`
		MaxRetries     int             `json:"maxRetries"`
		RetryDelay     int             `json:"retryDelay"`
	}{nom, p.RepositoryID, p.Enabled, p.CronExpression, p.RetentionBrute, p.MaxRetries, max(p.RetryDelay, 1)}
	return c.do(ctx, "PATCH", "/backups/"+url.PathEscape(p.ShortID), corps, nil)
}

// Affecte : destination rattachée à un planning (dans la liste des plannings).
type Affecte struct {
	DestinationID int    `json:"destinationId"`
	Name          string `json:"name"`
}

// CorpsPlanning : corps de POST /backups et de PATCH /backups/:shortId (volumeId n'est pas modifiable ; repositoryId et cronExpression sont obligatoires).
type CorpsPlanning struct {
	Name            string     `json:"name"`
	VolumeID        any        `json:"volumeId,omitempty"` // création seulement
	RepositoryID    string     `json:"repositoryId"`
	Enabled         bool       `json:"enabled"`
	CronExpression  string     `json:"cronExpression"`
	Retention       *Retention `json:"retentionPolicy,omitempty"`
	ExcludePatterns []string   `json:"excludePatterns,omitempty"`
	IncludePaths    []string   `json:"includePaths,omitempty"`
	MaxRetries      *int       `json:"maxRetries,omitempty"`
}

func (c *Client) Plannings(ctx context.Context) ([]Planning, error) {
	var out []Planning
	return out, c.do(ctx, "GET", "/backups", nil, &out)
}

func (c *Client) CreerPlanning(ctx context.Context, p CorpsPlanning) (Planning, error) {
	var out Planning
	return out, c.do(ctx, "POST", "/backups", p, &out)
}

func (c *Client) MajPlanning(ctx context.Context, shortID string, p CorpsPlanning) (Planning, error) {
	p.VolumeID = nil
	var out Planning
	return out, c.do(ctx, "PATCH", "/backups/"+url.PathEscape(shortID), p, &out)
}

func (c *Client) SupprimerPlanning(ctx context.Context, shortID string) error {
	return c.do(ctx, "DELETE", "/backups/"+url.PathEscape(shortID), nil, nil)
}

// Affectation : rattachement d'une destination à un planning.
type Affectation struct {
	DestinationID  int  `json:"destinationId"`
	NotifierDebut  bool `json:"notifyOnStart"`
	NotifierSucces bool `json:"notifyOnSuccess"`
	NotifierAlerte bool `json:"notifyOnWarning"`
	NotifierEchec  bool `json:"notifyOnFailure"`
}

// Affectations lit les rattachements actuels d'un planning.
func (c *Client) Affectations(ctx context.Context, shortID string) ([]Affectation, error) {
	var out []Affectation
	return out, c.do(ctx, "GET", "/backups/"+url.PathEscape(shortID)+"/notifications", nil, &out)
}

// DefinirAffectations REMPLACE la liste complète des rattachements du planning.
func (c *Client) DefinirAffectations(ctx context.Context, shortID string, a []Affectation) error {
	if a == nil {
		a = []Affectation{}
	}
	return c.do(ctx, "PUT", "/backups/"+url.PathEscape(shortID)+"/notifications", map[string]any{"assignments": a}, nil)
}
