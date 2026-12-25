package server

import (
	"context"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/traefik"
)

const yamlTraefik = `
version: 1
projet_coolify: "proj12345678"
environnement: production
image: ghcr.io/silvainlud/traefik-writer:v1.0.0
cibles:
  project: { serveur: "srvproject01" }
depots: [silvainlud/cloud-infra]
refs: [refs/heads/main]
environnements: [infra-traefik]
workflows: [".github/workflows/sync-traefik.yml@refs/heads/main"]
proxy:
  workflows: [".github/workflows/sync-proxy.yml@refs/heads/main"]
  environnements: [infra-proxy]
  ordre: [project]
  cibles:
    project: { ports: ["8080:8080"] }
`

// Coolify muet : la création bloque jusqu'à la fermeture du canal (pour tester le 409).
type coolifyBloque struct{ debloque chan struct{} }

func (c *coolifyBloque) CreerService(ctx context.Context, s coolify.CreationService) (string, error) {
	select {
	case <-c.debloque:
	case <-ctx.Done():
	}
	return "", errors.New("arrêté")
}
func (c *coolifyBloque) EtatService(context.Context, string) (string, error) { return "", nil }
func (c *coolifyBloque) LogsService(context.Context, string, string, int) (string, error) {
	return "", nil
}
func (c *coolifyBloque) LireProxy(context.Context, string) (coolify.EtatProxy, error) {
	return coolify.EtatProxy{Statut: "running", Configuration: "name: coolify-proxy\n"}, nil
}
func (c *coolifyBloque) EcrireConfigurationProxy(context.Context, string, string) error { return nil }
func (c *coolifyBloque) RedemarrerProxy(context.Context, string) error                  { return nil }
func (c *coolifyBloque) SupprimerService(context.Context, string) error                 { return nil }
func (c *coolifyBloque) ListerServices(context.Context) ([]coolify.ServiceInfo, error) {
	return nil, nil
}

func serveurTraefik(t *testing.T) (*Server, *coolifyBloque) {
	t.Helper()
	cfgT, err := traefik.Decoder([]byte(yamlTraefik))
	if err != nil {
		t.Fatal(err)
	}
	cb := &coolifyBloque{debloque: make(chan struct{})}
	t.Cleanup(func() { close(cb.debloque) })
	m := traefik.NewManager(cfgT, cb, t.TempDir(), slog.New(slog.NewJSONHandler(io.Discard, nil)))
	cfg, err := config.Parse([]byte(yamlTest))
	if err != nil {
		t.Fatal(err)
	}
	bon := &oidc.Claims{Repository: "silvainlud/cloud-infra", Ref: "refs/heads/main", Environment: "infra-traefik",
		JobWorkflowRef: "silvainlud/cloud-infra/.github/workflows/sync-traefik.yml@refs/heads/main", Actor: "silvainlud"}
	mauvais := *bon
	mauvais.Environment = "production"
	s, err := New(Options{Cfg: cfg, Auth: stubAuth{"bon": bon, "mauvais": &mauvais}, Coolify: map[string]Coolify{"project": coolifyInutile{}}, Traefik: m,
		Log: slog.New(slog.NewJSONHandler(io.Discard, nil)), Now: time.Now})
	if err != nil {
		t.Fatal(err)
	}
	return s, cb
}

func appel(s *Server, methode, chemin, jeton, corps string) *httptest.ResponseRecorder {
	r := httptest.NewRequest(methode, chemin, strings.NewReader(corps))
	if jeton != "" {
		r.Header.Set("Authorization", "Bearer "+jeton)
	}
	w := httptest.NewRecorder()
	s.ServeHTTP(w, r)
	return w
}

const lotJSON = `{"commit":"abc1234","cibles":{"project":{"fichiers":{"a.yml":"aHR0cDoge30K"}}}}` // « http: {} »

func TestTraefikRoutesAbsentesSansConfiguration(t *testing.T) {
	e := nouveau(t)
	if w := appel(e.srv, "POST", "/v1/traefik/syncs", "x", lotJSON); w.Code != 404 {
		t.Errorf("code %d, 404 attendu quand la fonction est désactivée", w.Code)
	}
}

func TestTraefikAuthentificationEtClaims(t *testing.T) {
	s, _ := serveurTraefik(t)
	if w := appel(s, "POST", "/v1/traefik/syncs", "", lotJSON); w.Code != 401 {
		t.Errorf("sans jeton : %d", w.Code)
	}
	if w := appel(s, "POST", "/v1/traefik/syncs", "inconnu", lotJSON); w.Code != 401 {
		t.Errorf("jeton inconnu : %d", w.Code)
	}
	if w := appel(s, "POST", "/v1/traefik/syncs", "mauvais", lotJSON); w.Code != 403 || strings.Contains(w.Body.String(), "environnement") {
		t.Errorf("claims refusés : %d %s", w.Code, w.Body)
	}
}

func TestTraefik409PendantUneOperation(t *testing.T) {
	s, _ := serveurTraefik(t)
	w := appel(s, "POST", "/v1/traefik/syncs", "bon", lotJSON)
	if w.Code != 202 {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	var r map[string]string
	json.Unmarshal(w.Body.Bytes(), &r)
	autre := `{"commit":"def5678","cibles":{"project":{"fichiers":{"a.yml":"aHR0cDoge30K"}}}}`
	w2 := appel(s, "POST", "/v1/traefik/syncs", "bon", autre)
	if w2.Code != 409 || w2.Header().Get("Retry-After") == "" || !strings.Contains(w2.Body.String(), r["id"]) {
		t.Fatalf("409 attendu : %d %s", w2.Code, w2.Body)
	}
	if w3 := appel(s, "POST", "/v1/traefik/restaurations", "bon", `{"cible":"project","entree":"20261222T100000Z-abc"}`); w3.Code != 409 {
		t.Errorf("restauration pendant une synchronisation : %d", w3.Code)
	}
	// rejeu identique : 200 avec la même opération
	if w4 := appel(s, "POST", "/v1/traefik/syncs", "bon", lotJSON); w4.Code != 200 || !strings.Contains(w4.Body.String(), r["id"]) {
		t.Errorf("rejeu : %d %s", w4.Code, w4.Body)
	}
	if w5 := appel(s, "GET", "/v1/traefik/etat", "bon", ""); w5.Code != 200 || !strings.Contains(w5.Body.String(), `"verrou":true`) {
		t.Errorf("état : %d %s", w5.Code, w5.Body)
	}
	if w6 := appel(s, "GET", "/v1/traefik/syncs/"+r["id"], "bon", ""); w6.Code != 200 {
		t.Errorf("lecture : %d", w6.Code)
	}
}

func TestTraefikRequeteInvalide(t *testing.T) {
	s, _ := serveurTraefik(t)
	for nom, corps := range map[string]string{
		"nom piégé":       `{"commit":"c","fichiers":{"../x.yml":"YTogMQo="}}`,
		"champ inconnu":   `{"commit":"c","chemin":"/etc","fichiers":{"a.yml":"YTogMQo="}}`,
		"cible inconnue":  `{"commit":"c","cibles":["x"],"fichiers":{"a.yml":"YTogMQo="}}`,
		"base64 invalide": `{"commit":"c","fichiers":{"a.yml":"%%%"}}`,
	} {
		if w := appel(s, "POST", "/v1/traefik/syncs", "bon", corps); w.Code != 400 {
			t.Errorf("%s : %d", nom, w.Code)
		}
	}
	if w := appel(s, "GET", "/v1/traefik/syncs/syn_inconnu", "bon", ""); w.Code != 404 {
		t.Errorf("opération inconnue : %d", w.Code)
	}
}

var _ = http.StatusOK

type coolifyInutile struct{}

func (coolifyInutile) GetEnv(context.Context, string, string) (string, bool, error) {
	return "", false, nil
}
func (coolifyInutile) SetEnv(context.Context, string, string, string, bool) error { return nil }
func (coolifyInutile) Deploy(context.Context, string) (string, error)             { return "", nil }
func (coolifyInutile) Deploiement(context.Context, string) (coolify.EtatDeploiement, error) {
	return coolify.EtatDeploiement{}, nil
}
func (coolifyInutile) Sante(context.Context, string) (string, error) { return "", nil }

func TestTraefikProxyClaimsPropres(t *testing.T) {
	s, _ := serveurTraefik(t)
	corps := `{"commit":"c","configurations":{"project":"name: x"}}`
	// les claims du volet fichiers n'ouvrent pas le volet proxy
	if w := appel(s, "POST", "/v1/traefik/proxy", "bon", corps); w.Code != 403 {
		t.Errorf("claims fichiers sur la route proxy : %d", w.Code)
	}
	// compose invalide avec les bons claims : 400 (validé avant toute écriture)
	s.o.Auth = stubAuth{"proxy": {Repository: "silvainlud/cloud-infra", Ref: "refs/heads/main", Environment: "infra-proxy",
		JobWorkflowRef: "silvainlud/cloud-infra/.github/workflows/sync-proxy.yml@refs/heads/main"}}
	if w := appel(s, "POST", "/v1/traefik/proxy", "proxy", corps); w.Code != 400 {
		t.Errorf("compose invalide : %d %s", w.Code, w.Body)
	}
	if w := appel(s, "POST", "/v1/traefik/syncs", "proxy", lotJSON); w.Code != 403 {
		t.Errorf("claims proxy sur la route fichiers : %d", w.Code)
	}
}
