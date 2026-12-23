package server

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakecoolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
)

const (
	app      = "aaaaaaaaaaaaaaaaaaaaaaaa"
	appSans  = "cccccccccccccccccccccccc"
	tokCool  = "SECRET-COOLIFY-TOKEN"
	tokOIDC  = "jeton-riftbound"
	tokTiers = "jeton-tiers"
)

const yamlTest = `
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  riftbound-api:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[A-Za-z0-9._-]{1,32}$', rollback: true }
    delai_deploiement: 600
    delai_sante: 120
  sans-rollback:
    serveur: project
    uuid: "cccccccccccccccccccccccc"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable: { nom: TAG, valeur: '^[0-9.]+$' }
`

type stubAuth map[string]*oidc.Claims

func (a stubAuth) Verify(_ context.Context, t string) (*oidc.Claims, error) {
	if c, ok := a[t]; ok {
		return c, nil
	}
	switch t {
	case "jwks-down":
		return nil, fmt.Errorf("%w : https://token.actions.githubusercontent.com/.well-known/jwks : dial tcp: lookup: no such host", oidc.ErrJWKS)
	case "mauvais-owner":
		return nil, fmt.Errorf("%w: repository_owner_id non autorisé (obtenu \"555\", repository=org/x ; acceptés : 37145433)", oidc.ErrJeton)
	}
	return nil, errors.New("rejeté")
}

func claims(repo string) *oidc.Claims {
	return &oidc.Claims{Repository: repo, Ref: "refs/heads/main", Environment: "production", Actor: "silvainlud",
		RepositoryOwnerID: "1", JobWorkflowRef: repo + "/.github/workflows/d.yml@refs/heads/main"}
}

type env struct {
	t    *testing.T
	fake *fakecoolify.Fake
	srv  *Server
	now  time.Time
	logs *bytes.Buffer
	etat string
}

func nouveau(t *testing.T, mod ...func(*Options)) *env {
	t.Helper()
	e := &env{t: t, fake: fakecoolify.New(tokCool), now: time.Unix(1_800_000_000, 0), logs: &bytes.Buffer{},
		etat: filepath.Join(t.TempDir(), "etat.json")}
	t.Cleanup(e.fake.Close)
	e.fake.Envs[app] = []fakecoolify.Env{{Key: "IMAGE_TAG", Value: "1.0.0"}}
	e.fake.FixerSante(app, "running:healthy")
	e.demarrer(mod...)
	return e
}

func (e *env) demarrer(mod ...func(*Options)) {
	cfg, _ := config.Parse([]byte(yamlTest))
	o := Options{Cfg: cfg,
		Auth:    stubAuth{tokOIDC: claims("silvainlud/riftbound-api"), tokTiers: claims("evil/repo")},
		Coolify: map[string]Coolify{"project": coolify.New(e.fake.URL, tokCool)},
		Now:     func() time.Time { return e.now }, Etat: e.etat, Log: slog.New(slog.NewJSONHandler(e.logs, nil))}
	for _, m := range mod {
		m(&o)
	}
	s, err := New(o)
	if err != nil {
		e.t.Fatal(err)
	}
	e.srv = s
}

func (e *env) do(method, path, token, body string) (int, map[string]any, http.Header) {
	e.t.Helper()
	req := httptest.NewRequest(method, path, strings.NewReader(body))
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	w := httptest.NewRecorder()
	e.srv.ServeHTTP(w, req)
	var m map[string]any
	json.Unmarshal(w.Body.Bytes(), &m)
	return w.Code, m, w.Header()
}

func corps(valeur, cle string) string {
	return `{"ressource":"riftbound-api","valeur":"` + valeur + `","cle_idempotence":"` + cle + `"}`
}

func (e *env) deployer(valeur, cle string) (int, map[string]any) {
	c, m, _ := e.do("POST", "/v1/deployments", tokOIDC, corps(valeur, cle))
	return c, m
}

func (e *env) val() string { v, _ := e.fake.Valeur(app, "IMAGE_TAG"); return v }

func TestDeploiementNominal(t *testing.T) {
	e := nouveau(t)
	c, m := e.deployer("1.4.2", "run1-1")
	if c != 202 || m["statut"] != "en_attente" || m["ancienne_valeur"] != "1.0.0" || m["deploiement_coolify"] != "dep0001" {
		t.Fatalf("%d %v", c, m)
	}
	if e.val() != "1.4.2" || e.fake.NbDeploiements() != 1 {
		t.Fatalf("variable=%s déploiements=%d", e.val(), e.fake.NbDeploiements())
	}
	id := m["id"].(string)
	etapes := []struct{ coolify, sante, attendu string }{
		{"queued", "", "en_attente"},
		{"in_progress", "", "en_cours"},
		{"finished", "starting", "en_cours"},
		{"finished", "running:healthy", "termine"},
	}
	for _, s := range etapes {
		e.fake.Fixer("dep0001", s.coolify)
		if s.sante != "" {
			e.fake.FixerSante(app, s.sante)
		}
		c, g, _ := e.do("GET", "/v1/deployments/"+id, tokOIDC, "")
		if c != 200 || g["statut"] != s.attendu {
			t.Fatalf("%v: %d %v", s, c, g)
		}
		if s.attendu == "termine" && (g["commit"] != "abc1234" || g["sante"] != "running:healthy" || g["ressource"] != "riftbound-api") {
			t.Fatalf("%v", g)
		}
		e.now = e.now.Add(10 * time.Second)
	}
}

func TestRefusAutorisation(t *testing.T) {
	e := nouveau(t)
	for nom, req := range map[string]struct{ tok, body string }{
		"dépôt tiers":   {tokTiers, corps("1.0.1", "k1")},
		"alias inconnu": {tokOIDC, `{"ressource":"inconnu","valeur":"1","cle_idempotence":"k2"}`},
	} {
		c, m, _ := e.do("POST", "/v1/deployments", req.tok, req.body)
		if c != 403 || m["code"] != "non_autorise" {
			t.Errorf("%s: %d %v", nom, c, m)
		}
	}
	if e.fake.NbDeploiements() != 0 || e.val() != "1.0.0" {
		t.Fatal("Coolify ne doit pas être touché")
	}
	// environnement non prévu
	e.srv.o.Auth = stubAuth{"x": &oidc.Claims{Repository: "silvainlud/riftbound-api", Ref: "refs/heads/main", Environment: "staging",
		JobWorkflowRef: "silvainlud/riftbound-api/.github/workflows/d.yml@refs/heads/main"}}
	if c, _, _ := e.do("POST", "/v1/deployments", "x", corps("1.0.1", "k3")); c != 403 {
		t.Fatalf("environnement: %d", c)
	}
}

func TestJetonAbsentOuInvalide(t *testing.T) {
	e := nouveau(t)
	for _, tok := range []string{"", "n-importe-quoi"} {
		if c, m, _ := e.do("POST", "/v1/deployments", tok, corps("1.0.1", "k")); c != 401 || m["code"] != "jeton_invalide" {
			t.Errorf("%q: %d %v", tok, c, m)
		}
	}
	if c, _, _ := e.do("GET", "/v1/deployments/x", "", ""); c != 401 {
		t.Fatal("GET sans jeton")
	}
	if c, _, _ := e.do("GET", "/healthz", "", ""); c != 200 {
		t.Fatal("healthz public")
	}
}

func TestRequetesInvalides(t *testing.T) {
	e := nouveau(t)
	for nom, b := range map[string]string{
		"vide":            ``,
		"champ inconnu":   `{"ressource":"riftbound-api","valeur":"1","cle_idempotence":"k","variable":"AUTRE"}`,
		"nom de variable": `{"ressource":"riftbound-api","valeur":"1","cle_idempotence":"k","nom":"X"}`,
		"valeur absente":  `{"ressource":"riftbound-api","cle_idempotence":"k"}`,
		"clé absente":     `{"ressource":"riftbound-api","valeur":"1"}`,
		"clé invalide":    `{"ressource":"riftbound-api","valeur":"1","cle_idempotence":"a b"}`,
		"données en trop": corps("1", "k") + `{}`,
		"trop gros":       `{"ressource":"riftbound-api","valeur":"` + strings.Repeat("a", 9000) + `","cle_idempotence":"k"}`,
	} {
		if c, m, _ := e.do("POST", "/v1/deployments", tokOIDC, b); c != 400 || m["code"] != "requete_invalide" {
			t.Errorf("%s: %d %v", nom, c, m)
		}
	}
}

func TestValeurRefusee(t *testing.T) {
	e := nouveau(t)
	for i, v := range []string{`1.0\n$(id)`, `a b`, `x;rm`, strings.Repeat("a", 33), ``, `../x`} {
		if c, m := e.deployer(v, "k"+strconv.Itoa(i)); c != 422 || m["code"] != "valeur_refusee" {
			t.Errorf("%q: %d %v", v, c, m)
		}
	}
	// retour ligne réel dans la valeur (JSON échappé)
	if c, _, _ := e.do("POST", "/v1/deployments", tokOIDC, `{"ressource":"riftbound-api","valeur":"1.0\n","cle_idempotence":"nl"}`); c != 422 {
		t.Errorf("retour ligne final accepté: %d", c)
	}
	if e.val() != "1.0.0" || e.fake.NbDeploiements() != 0 {
		t.Fatal("rien ne doit changer")
	}
}

func TestIdempotence(t *testing.T) {
	e := nouveau(t)
	c1, m1 := e.deployer("1.4.2", "run9-1")
	c2, m2 := e.deployer("1.4.2", "run9-1")
	if c1 != 202 || c2 != 200 || m1["id"] != m2["id"] || e.fake.NbDeploiements() != 1 {
		t.Fatalf("%d %d %v %v déploiements=%d", c1, c2, m1, m2, e.fake.NbDeploiements())
	}
	if c, m := e.deployer("1.4.3", "run9-1"); c != 409 || m["code"] != "conflit" {
		t.Fatalf("corps différent: %d %v", c, m)
	}
	// persistance : un redémarrage conserve la mémoire d'idempotence
	e.demarrer()
	if c, m := e.deployer("1.4.2", "run9-1"); c != 200 || m["id"] != m1["id"] || e.fake.NbDeploiements() != 1 {
		t.Fatalf("après redémarrage: %d %v", c, m)
	}
	// au-delà de 24 h la clé est oubliée
	e.now = e.now.Add(25 * time.Hour)
	e.fake.Fixer("dep0001", "finished")
	if c, _ := e.deployer("1.4.2", "run9-1"); c != 202 {
		t.Fatalf("clé expirée: %d", c)
	}
}

func TestVerrouParRessource(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("1.1.0", "a")
	if c, r := e.deployer("1.2.0", "b"); c != 409 || r["code"] != "conflit" {
		t.Fatalf("deuxième déploiement simultané: %d %v", c, r)
	}
	if e.val() != "1.1.0" {
		t.Fatal("la variable ne doit pas être écrasée par l'appel refusé")
	}
	// terminé : le verrou est libéré
	e.fake.Fixer("dep0001", "finished")
	e.do("GET", "/v1/deployments/"+m["id"].(string), tokOIDC, "")
	if c, _ := e.deployer("1.2.0", "b"); c != 202 {
		t.Fatalf("après fin: %d", c)
	}
	// un plantage ne verrouille pas indéfiniment
	e.now = e.now.Add(time.Hour)
	if c, _ := e.deployer("1.3.0", "c"); c != 202 {
		t.Fatalf("verrou périmé: %d", c)
	}
}

func TestLimiteDeDebit(t *testing.T) {
	e := nouveau(t, func(o *Options) { o.LimiteRessource = 2 })
	for i, cle := range []string{"a", "b"} {
		if c, _ := e.deployer("1.0."+cle[:0]+"1", cle+"-"+strings.Repeat("x", i)); c == 429 {
			t.Fatalf("limite atteinte trop tôt")
		}
	}
	c, m, h := e.do("POST", "/v1/deployments", tokOIDC, corps("1.0.9", "z"))
	if c != 429 || m["code"] != "trop_de_requetes" || h.Get("Retry-After") == "" {
		t.Fatalf("%d %v %v", c, m, h)
	}
	e.now = e.now.Add(61 * time.Second)
	if c, _ := e.deployer("1.0.9", "z"); c == 429 {
		t.Fatal("la fenêtre doit se renouveler")
	}
}

func TestCoolifyIndisponible(t *testing.T) {
	e := nouveau(t)
	e.fake.SetPanne(true)
	c, m := e.deployer("1.5.0", "p1")
	if c != 502 || m["code"] != "coolify_indisponible" {
		t.Fatalf("%d %v", c, m)
	}
	if strings.Contains(e.logs.String(), tokCool) {
		t.Fatal("jeton Coolify dans les journaux")
	}
	e.fake.SetPanne(false)
	if c, _ := e.deployer("1.5.0", "p2"); c != 202 {
		t.Fatalf("la panne ne doit pas laisser de verrou: %d", c)
	}
}

func TestEchecEtDelai(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("2.0.0", "f1")
	id := m["id"].(string)
	e.fake.Fixer("dep0001", "failed")
	if _, g, _ := e.do("GET", "/v1/deployments/"+id, tokOIDC, ""); g["statut"] != "echec" || g["erreur"] == "" {
		t.Fatalf("%v", g)
	}
	// annulé
	_, m = e.deployer("2.0.1", "f2")
	e.fake.Fixer("dep0002", "cancelled-by-user")
	if _, g, _ := e.do("GET", "/v1/deployments/"+m["id"].(string), tokOIDC, ""); g["statut"] != "annule" {
		t.Fatalf("%v", g)
	}
	// délai de déploiement (600 s)
	_, m = e.deployer("2.0.2", "f3")
	e.fake.Fixer("dep0003", "in_progress")
	e.now = e.now.Add(601 * time.Second)
	if c, g, _ := e.do("GET", "/v1/deployments/"+m["id"].(string), tokOIDC, ""); c != 200 || g["statut"] != "delai_depasse" {
		t.Fatalf("%d %v", c, g)
	}
	// délai de santé (120 s après la fin Coolify)
	_, m = e.deployer("2.0.3", "f4")
	e.fake.Fixer("dep0004", "finished")
	e.fake.FixerSante(app, "running:unhealthy")
	idm := m["id"].(string)
	if _, g, _ := e.do("GET", "/v1/deployments/"+idm, tokOIDC, ""); g["statut"] != "en_cours" {
		t.Fatalf("%v", g)
	}
	e.now = e.now.Add(121 * time.Second)
	if _, g, _ := e.do("GET", "/v1/deployments/"+idm, tokOIDC, ""); g["statut"] != "delai_depasse" {
		t.Fatalf("%v", g)
	}
}

func TestLectureCloisonnee(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("1.7.0", "r")
	id := m["id"].(string)
	if c, r, _ := e.do("GET", "/v1/deployments/"+id, tokTiers, ""); c != 404 || r["code"] != "introuvable" {
		t.Fatalf("autre dépôt: %d %v", c, r)
	}
	if c, _, _ := e.do("GET", "/v1/deployments/inconnu", tokOIDC, ""); c != 404 {
		t.Fatalf("inconnu: %d", c)
	}
}

func TestRollback(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("3.0.0", "rb1")
	id := m["id"].(string)
	// encore en cours : refusé
	if c, r, _ := e.do("POST", "/v1/deployments/"+id+"/rollback", tokOIDC, ""); c != 409 {
		t.Fatalf("rollback pendant le déploiement: %d %v", c, r)
	}
	e.fake.Fixer("dep0001", "failed")
	c, r, _ := e.do("POST", "/v1/deployments/"+id+"/rollback", tokOIDC, "")
	if c != 202 || r["id"] == id || r["id"] == nil {
		t.Fatalf("%d %v", c, r)
	}
	if e.val() != "1.0.0" || e.fake.NbDeploiements() != 2 {
		t.Fatalf("variable=%s déploiements=%d", e.val(), e.fake.NbDeploiements())
	}
	// un seul rollback par déploiement : idempotent
	c2, r2, _ := e.do("POST", "/v1/deployments/"+id+"/rollback", tokOIDC, "")
	if c2 != 200 || r2["id"] != r["id"] || e.fake.NbDeploiements() != 2 {
		t.Fatalf("%d %v", c2, r2)
	}
	// suivi du rollback puis du déploiement d'origine
	e.fake.Fixer("dep0002", "finished")
	if _, g, _ := e.do("GET", "/v1/deployments/"+r["id"].(string), tokOIDC, ""); g["statut"] != "termine" {
		t.Fatalf("%v", g)
	}
	if _, g, _ := e.do("GET", "/v1/deployments/"+id, tokOIDC, ""); g["statut"] != "restaure" {
		t.Fatalf("%v", g)
	}
	// pas de rollback d'un rollback
	if c, _, _ := e.do("POST", "/v1/deployments/"+r["id"].(string)+"/rollback", tokOIDC, ""); c != 409 {
		t.Fatalf("rollback de rollback: %d", c)
	}
}

func TestRollbackRefuse(t *testing.T) {
	// variable absente avant le déploiement : pas d'ancienne valeur
	e := nouveau(t)
	e.fake.Envs[app] = nil
	_, m := e.deployer("1.0.0", "n1")
	if _, has := m["ancienne_valeur"]; has {
		t.Fatalf("ancienne valeur inattendue: %v", m)
	}
	e.fake.Fixer("dep0001", "failed")
	if c, r, _ := e.do("POST", "/v1/deployments/"+m["id"].(string)+"/rollback", tokOIDC, ""); c != 409 {
		t.Fatalf("%d %v", c, r)
	}
	if v := e.val(); v != "1.0.0" {
		t.Fatalf("la variable créée doit exister: %q", v)
	}
	// variable sans rollback déclaré
	e2 := nouveau(t)
	e2.fake.Envs[appSans] = []fakecoolify.Env{{Key: "TAG", Value: "1.0"}}
	c, m2, _ := e2.do("POST", "/v1/deployments", tokOIDC, `{"ressource":"sans-rollback","valeur":"2.0","cle_idempotence":"s1"}`)
	if c != 202 {
		t.Fatalf("%d %v", c, m2)
	}
	if _, has := m2["ancienne_valeur"]; has {
		t.Fatal("ancienne valeur ne doit pas être mémorisée sans rollback")
	}
	e2.fake.Fixer("dep0001", "failed")
	if c, _, _ := e2.do("POST", "/v1/deployments/"+m2["id"].(string)+"/rollback", tokOIDC, ""); c != 409 {
		t.Fatalf("rollback interdit: %d", c)
	}
	if c, _, _ := e2.do("POST", "/v1/deployments", tokOIDC, `{"ressource":"sans-rollback","valeur":"3.0","cle_idempotence":"s2","rollback":true}`); c != 422 {
		t.Fatalf("rollback demandé sans autorisation: %d", c)
	}
}

func TestJournalSansSecret(t *testing.T) {
	e := nouveau(t)
	e.deployer("1.8.0", "j1")
	e.do("POST", "/v1/deployments", tokTiers, corps("1.8.0", "j2"))
	l := e.logs.String()
	for _, interdit := range []string{tokCool, tokOIDC, tokTiers, "Bearer"} {
		if strings.Contains(l, interdit) {
			t.Fatalf("%q présent dans le journal", interdit)
		}
	}
	if !strings.Contains(l, `"alias":"riftbound-api"`) || !strings.Contains(l, `"decision":"accepte"`) {
		t.Fatalf("journal d'audit incomplet: %s", l)
	}
}

func TestDemarrageRefuseSansClientCoolify(t *testing.T) {
	cfg, _ := config.Parse([]byte(yamlTest))
	if _, err := New(Options{Cfg: cfg, Auth: stubAuth{}}); err == nil {
		t.Fatal("un serveur déclaré sans client doit empêcher le démarrage")
	}
}

// Régression (premier run réel) : un lancement échoué côté Coolify ne doit pas laisser une clé d'idempotence
// rejouant une réponse VIDE (200 sans corps) lors du nouvel essai de l'action.
func TestEchecCoolifyNeBloquePasLaCle(t *testing.T) {
	e := nouveau(t)
	bon := e.srv.o.Coolify["project"].(*coolify.Client)
	mauvais := coolify.New(e.fake.URL, tokCool)
	mauvais.CheminEnv = "/api/v1/inexistant/{uuid}/envs" // route erronée : Coolify répond 404
	e.srv.o.Coolify["project"] = mauvais

	c, m := e.deployer("1.9.0", "run5-1-riftbound-api")
	msg, _ := m["message"].(string)
	if c != 502 || m["code"] != "coolify_indisponible" || !strings.Contains(msg, "HTTP 404") {
		t.Fatalf("le code HTTP de Coolify doit être indiqué: %d %v", c, m)
	}
	// nouvel essai avec la MÊME clé, une fois la route corrigée
	e.srv.o.Coolify["project"] = bon
	c, m = e.deployer("1.9.0", "run5-1-riftbound-api")
	if c != 202 || m["id"] == nil || m["id"] == "" {
		t.Fatalf("le rejeu ne doit pas renvoyer un corps vide: %d %v", c, m)
	}
}

func TestRejeuSansReponseRefuse(t *testing.T) {
	e := nouveau(t)
	// appel concurrent en cours d'initialisation : enregistrement sans réponse
	cle := hash("silvainlud/riftbound-api", "k-vide")
	e.srv.st.ajouter(&Record{ID: "dep_x", Alias: "riftbound-api", Depot: "silvainlud/riftbound-api", Statut: StatutAttente,
		Debut: e.now, CleHash: cle, CorpsHash: hash("riftbound-api", "1.9.1", "false")})
	if c, m := e.deployer("1.9.1", "k-vide"); c != 409 || m["code"] != "conflit" {
		t.Fatalf("%d %v", c, m)
	}
}

func (e *env) lireEtat(id string) map[string]any {
	e.t.Helper()
	_, g, _ := e.do("GET", "/v1/deployments/"+id, tokOIDC, "")
	return g
}

// Critère de succès : déploiement Coolify « finished » ET application running (healthy, ou unknown après la grâce).
func TestSanteStartingPuisHealthy(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("4.0.0", "s1")
	id := m["id"].(string)
	e.fake.Fixer("dep0001", "in_progress")
	if g := e.lireEtat(id); g["statut"] != "en_cours" || g["etat_coolify"] != "in_progress" {
		t.Fatalf("%v", g)
	}
	e.fake.Fixer("dep0001", "finished")
	for _, s := range []string{"running:starting", "running:unhealthy", "running:unhealthy"} {
		e.fake.FixerSante(app, s)
		e.now = e.now.Add(5 * time.Second)
		if g := e.lireEtat(id); g["statut"] != "en_cours" || g["sante"] != s || g["etat_coolify"] != "finished" {
			t.Fatalf("%s: %v", s, g)
		}
	}
	e.fake.FixerSante(app, "running:healthy")
	if g := e.lireEtat(id); g["statut"] != "termine" {
		t.Fatalf("%v", g)
	}
}

// running:starting persistant (conteneur avec healthcheck lent, ou Coolify qui tarde à passer healthy) : une fois le déploiement
// Coolify « finished » et l'application « running », le succès est déclaré après la période de grâce ; c'est le healthcheck
// HTTP de l'action qui confirme la santé réelle. Un running:unhealthy explicite n'est jamais accepté.
func TestSanteStartingAcceptePresGrace(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("4.4.0", "s6")
	id := m["id"].(string)
	e.fake.Fixer("dep0001", "finished")
	e.fake.FixerSante(app, "running:starting")
	if g := e.lireEtat(id); g["statut"] != "en_cours" {
		t.Fatalf("%v", g)
	}
	e.now = e.now.Add(31 * time.Second)
	if g := e.lireEtat(id); g["statut"] != "termine" || g["sante"] != "running:starting" {
		t.Fatalf("%v", g)
	}
	_, m = e.deployer("4.4.1", "s7")
	e.fake.Fixer("dep0002", "finished")
	e.fake.FixerSante(app, "running:unhealthy")
	e.lireEtat(m["id"].(string))
	e.now = e.now.Add(60 * time.Second)
	if g := e.lireEtat(m["id"].(string)); g["statut"] != "en_cours" {
		t.Fatalf("unhealthy ne doit pas être accepté: %v", g)
	}
}

func TestSanteUnknownAcceptePresGrace(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("4.1.0", "s2")
	id := m["id"].(string)
	e.fake.Fixer("dep0001", "finished")
	e.fake.FixerSante(app, "running:unknown")
	if g := e.lireEtat(id); g["statut"] != "en_cours" {
		t.Fatalf("pas de succès avant la grâce: %v", g)
	}
	e.now = e.now.Add(31 * time.Second)
	if g := e.lireEtat(id); g["statut"] != "termine" {
		t.Fatalf("sans healthcheck : running:unknown doit être accepté après la grâce: %v", g)
	}
}

func TestSanteExpirationMessageExplicite(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("4.2.0", "s3")
	id := m["id"].(string)
	e.fake.Fixer("dep0001", "finished")
	e.fake.FixerSante(app, "running:unhealthy")
	e.lireEtat(id)
	e.now = e.now.Add(121 * time.Second) // delai_sante = 120 s
	g := e.lireEtat(id)
	msg, _ := g["erreur"].(string)
	if g["statut"] != "delai_depasse" || !strings.Contains(msg, "délai de santé dépassé") || !strings.Contains(msg, "voir les logs") || strings.Contains(msg, "running:unhealthy") {
		t.Fatalf("réponse réduite attendue : %v", g)
	}
	// le détail (délai, dernier état Coolify) est dans les journaux de la gateway, avec ⏱️ et l'identifiant d'opération
	if l := e.logs.String(); !strings.Contains(l, "⏱️") || !strings.Contains(l, "running:unhealthy") || !strings.Contains(l, id) {
		t.Fatalf("journaux : %s", l)
	}
	// état exited : même traitement (on attend, puis expiration explicite)
	_, m = e.deployer("4.2.1", "s4")
	e.fake.Fixer("dep0002", "finished")
	e.fake.FixerSante(app, "exited")
	e.lireEtat(m["id"].(string))
	e.now = e.now.Add(121 * time.Second)
	if g := e.lireEtat(m["id"].(string)); g["statut"] != "delai_depasse" || !strings.Contains(e.logs.String(), "exited") {
		t.Fatalf("%v", g)
	}
}

func TestExpirationDelaiDeploiementCiteLesEtats(t *testing.T) {
	e := nouveau(t)
	_, m := e.deployer("4.3.0", "s5")
	e.fake.Fixer("dep0001", "in_progress")
	e.now = e.now.Add(601 * time.Second)
	g := e.lireEtat(m["id"].(string))
	msg, _ := g["erreur"].(string)
	if g["statut"] != "delai_depasse" || strings.Contains(msg, "in_progress") || !strings.Contains(msg, "voir les logs") || !strings.Contains(e.logs.String(), "in_progress") {
		t.Fatalf("%v", g)
	}
}

// Le client reçoit toujours la même réponse ; la raison exacte n'est que dans l'audit.
func TestRaisonsDansLAuditSeulement(t *testing.T) {
	e := nouveau(t)
	c, m, _ := e.do("POST", "/v1/deployments", "mauvais-owner", corps("1.0.1", "a1"))
	if c != 401 || m["code"] != "jeton_invalide" || m["message"] != "jeton absent ou invalide" {
		t.Fatalf("%d %v", c, m)
	}
	c, m, _ = e.do("POST", "/v1/deployments", "", corps("1.0.1", "a2"))
	if c != 401 || m["message"] != "jeton absent ou invalide" {
		t.Fatalf("%d %v", c, m)
	}
	e.do("POST", "/v1/deployments", tokTiers, corps("1.0.1", "a3")) // dépôt non listé
	c, m, _ = e.do("POST", "/v1/deployments", tokOIDC, `{"ressource":"inconnu","valeur":"1","cle_idempotence":"a4"}`)
	if c != 403 || m["message"] != "non autorisé" {
		t.Fatalf("%d %v", c, m)
	}
	l := e.logs.String()
	for _, attendu := range []string{
		"repository_owner_id non autorisé (obtenu",
		"jeton absent : en-tête Authorization manquant",
		"dépôt non listé pour cette ressource : evil/repo",
		"alias inconnu : inconnu",
	} {
		if !strings.Contains(l, attendu) {
			t.Errorf("audit sans « %s »", attendu)
		}
	}
	for _, secret := range []string{"mauvais-owner", tokTiers, tokOIDC, "Bearer"} {
		if strings.Contains(l, secret) {
			t.Errorf("secret %q dans le journal", secret)
		}
	}
}

func TestJWKSInjoignableDonne503(t *testing.T) {
	e := nouveau(t)
	c, m, _ := e.do("POST", "/v1/deployments", "jwks-down", corps("1.0.1", "j1"))
	if c != 503 || m["code"] != "service_indisponible" || e.fake.NbDeploiements() != 0 {
		t.Fatalf("%d %v", c, m)
	}
	l := e.logs.String()
	if !strings.Contains(l, "JWKS indisponible") || !strings.Contains(l, "no such host") || !strings.Contains(l, `"code":503`) || strings.Contains(l, "jwks-down") {
		t.Fatalf("audit JWKS: %s", l)
	}
}
