package server

import (
	"bytes"
	"encoding/json"
	"io"
	"log/slog"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakehc"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/synccrons"
)

const yamlCrons = yamlTest + `
  riftbound-batch:
    serveur: project
    uuid: "dddddddddddddddddddddddd"
    depots: [silvainlud/riftbound-tracker-batch]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
    crons:
      namespace: media
      maximum: 3
      workflows: [".github/workflows/deploy.yml@refs/heads/main"]
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [infra, media]
  databasus_url: https://databasus.example.test
  healthchecks_url: https://hc.example.test
  healthchecks_ping_url: https://ping.example.test/ping/
`

type bancCrons struct {
	srv      *Server
	hc       *fakehc.Fake
	journaux *bytes.Buffer
}

const cleMedia = "CLE-MEDIA-SECRETE"

func nouveauCrons(t *testing.T) *bancCrons {
	t.Helper()
	cfg, err := config.Parse([]byte(yamlCrons))
	if err != nil {
		t.Fatal(err)
	}
	b := &bancCrons{hc: fakehc.New(cleMedia), journaux: &bytes.Buffer{}}
	shc := httptest.NewServer(b.hc)
	t.Cleanup(shc.Close)
	mgr := &synccrons.Manager{Cfg: cfg, Log: slog.New(slog.NewJSONHandler(b.journaux, nil)),
		Env: func(k string) (string, bool) {
			if k == "HC_API_KEY_MEDIA" {
				return cleMedia, true
			}
			return "", false
		},
		HC: func(_, c string) *healthchecks.Client { return healthchecks.New(shc.URL, c) }}
	bon := &oidc.Claims{Repository: "silvainlud/riftbound-tracker-batch", Ref: "refs/heads/main", Environment: "production", Actor: "silvainlud",
		JobWorkflowRef: "silvainlud/riftbound-tracker-batch/.github/workflows/deploy.yml@refs/heads/main"}
	autreWorkflow := *bon
	autreWorkflow.JobWorkflowRef = "silvainlud/riftbound-tracker-batch/.github/workflows/build.yml@refs/heads/main"
	autreDepot := *bon
	autreDepot.Repository = "silvainlud/riftbound-api"
	autreDepot.JobWorkflowRef = "silvainlud/riftbound-api/.github/workflows/deploy.yml@refs/heads/main"
	b.srv, err = New(Options{Cfg: cfg, Crons: mgr, LimiteDepot: 1000, LimiteRessource: 1000, Now: time.Now,
		Auth:    stubAuth{"bon": bon, "autre-workflow": &autreWorkflow, "autre-depot": &autreDepot},
		Coolify: map[string]Coolify{"project": coolifyInutile{}}, Log: slog.New(slog.NewJSONHandler(b.journaux, nil))})
	if err != nil {
		t.Fatal(err)
	}
	return b
}

const yamlCronsBatch = `
version: 1
ressource: riftbound-batch
crons:
  prices:
    nom: Prix
    cron: "0 6 * * *"
  news:
    nom: Actualités
    periode: 1h
`

func (b *bancCrons) plan(t *testing.T, y string) *crons.Plan {
	f, err := crons.Parse([]byte(y))
	if err != nil {
		t.Fatal(err)
	}
	r := crons.Valider(f, crons.Options{})
	if !r.OK() {
		t.Fatal(r.Diagnostics)
	}
	return r.Plan
}

func corpsCrons(p *crons.Plan, extra map[string]any) string {
	d := map[string]any{"commit": "abc1234", "plan": p}
	for k, v := range extra {
		d[k] = v
	}
	j, _ := json.Marshal(d)
	return string(j)
}

func (b *bancCrons) attendre(t *testing.T, id string) map[string]any {
	t.Helper()
	for i := 0; i < 300; i++ {
		w := appel(b.srv, "GET", "/v1/crons/syncs/"+id, "bon", "")
		var r map[string]any
		json.Unmarshal(w.Body.Bytes(), &r)
		if w.Code == 200 && r["etat"] != "en_cours" {
			return r
		}
		time.Sleep(10 * time.Millisecond)
	}
	t.Fatal("opération non terminée")
	return nil
}

func TestCronsRoutesAbsentesSansConfiguration(t *testing.T) {
	e := nouveau(t)
	if w := appel(e.srv, "POST", "/v1/crons/syncs", "x", "{}"); w.Code != 404 {
		t.Errorf("code %d", w.Code)
	}
}

func TestCronsAutorisation(t *testing.T) {
	b := nouveauCrons(t)
	c := corpsCrons(b.plan(t, yamlCronsBatch), nil)
	if w := appel(b.srv, "POST", "/v1/crons/syncs", "", c); w.Code != 401 {
		t.Errorf("sans jeton : %d", w.Code)
	}
	for _, tok := range []string{"autre-workflow", "autre-depot"} {
		w := appel(b.srv, "POST", "/v1/crons/syncs", tok, c)
		if w.Code != 403 || strings.Contains(w.Body.String(), "workflow") || strings.Contains(w.Body.String(), "dépôt") {
			t.Errorf("%s : %d %s", tok, w.Code, w.Body)
		}
	}
	// ressource sans bloc crons : refus uniforme
	autre := strings.Replace(yamlCronsBatch, "riftbound-batch", "riftbound-api", 1)
	if w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(b.plan(t, autre), nil)); w.Code != 403 {
		t.Errorf("autre ressource : %d", w.Code)
	}
	if w := appel(b.srv, "GET", "/v1/crons/syncs/x", "autre-depot", ""); w.Code != 404 && w.Code != 403 {
		t.Errorf("lecture : %d", w.Code)
	}
	if len(b.hc.Checks(cleMedia)) != 0 {
		t.Error("aucun check ne doit avoir été créé")
	}
}

func TestCronsSimulationParDefautPuisApplication(t *testing.T) {
	b := nouveauCrons(t)
	p := b.plan(t, yamlCronsBatch)
	w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(p, nil))
	if w.Code != 202 {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	var r map[string]any
	json.Unmarshal(w.Body.Bytes(), &r)
	if r["dry_run"] != true {
		t.Errorf("simulation attendue par défaut : %v", r)
	}
	if fin := b.attendre(t, r["id"].(string)); fin["etat"] != "reussi" || len(b.hc.Checks(cleMedia)) != 0 {
		t.Fatalf("la simulation ne crée rien : %v", fin)
	}
	w = appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(p, map[string]any{"dry_run": false}))
	if w.Code != 202 || strings.Contains(w.Body.String(), "ping.example") {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	json.Unmarshal(w.Body.Bytes(), &r)
	id := r["id"].(string)
	fin := b.attendre(t, id)
	if fin["etat"] != "reussi" || len(b.hc.Checks(cleMedia)) != 2 {
		t.Fatalf("%v", fin)
	}
	// les URL de ping sont rendues à l'appelant authentifié, domaine de ping de la gateway, sans « // »
	w = appel(b.srv, "GET", "/v1/crons/syncs/"+id, "bon", "")
	if !strings.Contains(w.Body.String(), `"url_ping":"https://ping.example.test/ping/00000000-0000-4000-8000-`) {
		t.Errorf("url_ping attendue : %s", w.Body)
	}
	if strings.Contains(w.Body.String(), "ping//") || strings.Contains(w.Body.String(), cleMedia) {
		t.Errorf("réponse : %s", w.Body)
	}
	// ni l'autre dépôt ni un workflow non listé ne les relisent
	for _, tok := range []string{"autre-depot", "autre-workflow"} {
		if w := appel(b.srv, "GET", "/v1/crons/syncs/"+id, tok, ""); w.Code == 200 || strings.Contains(w.Body.String(), "url_ping") {
			t.Errorf("%s : %d %s", tok, w.Code, w.Body)
		}
	}
	// aucune URL, aucun UUID, aucune clé dans les journaux (audit compris)
	for _, secret := range []string{"ping.example.test", "00000000-0000-4000-8000", cleMedia, "url_ping"} {
		if strings.Contains(b.journaux.String(), secret) {
			t.Errorf("« %s » dans les journaux :\n%s", secret, b.journaux)
		}
	}
	if !strings.Contains(b.journaux.String(), `"evt":"audit"`) || !strings.Contains(b.journaux.String(), "plan_sha256") {
		t.Error("l'audit doit consigner l'appel avec l'empreinte du plan")
	}
	// purge par défaut : un cron retiré du fichier disparaît (2 → 1 : ≤ moitié)
	un := b.plan(t, strings.Replace(yamlCronsBatch, "  news:\n    nom: Actualités\n    periode: 1h\n", "", 1))
	w = appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(un, map[string]any{"dry_run": false}))
	json.Unmarshal(w.Body.Bytes(), &r)
	if fin := b.attendre(t, r["id"].(string)); fin["etat"] != "reussi" || len(b.hc.Checks(cleMedia)) != 1 {
		t.Fatalf("purge : %v (%d checks)", fin, len(b.hc.Checks(cleMedia)))
	}
}

func TestCronsRefusDuPlan(t *testing.T) {
	b := nouveauCrons(t)
	p := b.plan(t, yamlCronsBatch)
	// plan falsifié (slug d'une autre ressource) avec empreinte recalculée
	f := *p
	f.Crons = append([]crons.PlanCron(nil), p.Crons...)
	f.Crons[0].Slug = "db-keycloak"
	f.SHA256 = f.Calculer()
	if w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(&f, nil)); w.Code != 400 || !strings.Contains(w.Body.String(), "slug") {
		t.Errorf("slug : %d %s", w.Code, w.Body)
	}
	// empreinte incorrecte
	g := *p
	g.SHA256 = strings.Repeat("0", 64)
	if w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(&g, nil)); w.Code != 400 {
		t.Errorf("sha256 : %d", w.Code)
	}
	// maximum de la ressource (3)
	y := yamlCronsBatch
	for _, k := range []string{"a1", "a2"} {
		y += "  " + k + ":\n    nom: " + k + "\n    periode: 1h\n"
	}
	if w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(b.plan(t, y), nil)); w.Code != 400 || !strings.Contains(w.Body.String(), "maximum") {
		t.Errorf("maximum : %d %s", w.Code, w.Body)
	}
	// corps invalides
	for nom, c := range map[string]string{"vide": "", "pas du JSON": "{", "sans plan": `{"commit":"x"}`, "plan sans ressource": `{"plan":{"version":1}}`, "trop gros": `{"x":"` + strings.Repeat("a", 70<<10) + `"}`} {
		if w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", c); w.Code != 400 && w.Code != 413 {
			t.Errorf("%s : %d", nom, w.Code)
		}
	}
	// champ inconnu (version d'action différente) : toléré, le plan est revalidé
	var d map[string]any
	json.Unmarshal([]byte(corpsCrons(p, nil)), &d)
	d["nouveau_champ"] = 1
	j, _ := json.Marshal(d)
	if w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", string(j)); w.Code != 202 {
		t.Errorf("champ inconnu toléré : %d %s", w.Code, w.Body)
	}
	if len(b.hc.Checks(cleMedia)) != 0 {
		t.Error("rien ne doit être créé en simulation ou en refus")
	}
}

func TestCronsUneSynchronisationParAlias(t *testing.T) {
	b := nouveauCrons(t)
	porte := make(chan struct{})
	b.srv.o.Crons.HC = func(_, c string) *healthchecks.Client {
		<-porte
		return healthchecks.New("http://127.0.0.1:1", c)
	}
	p := b.plan(t, yamlCronsBatch)
	if w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(p, nil)); w.Code != 202 {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	w := appel(b.srv, "POST", "/v1/crons/syncs", "bon", corpsCrons(p, nil))
	if w.Code != 409 || w.Header().Get("Retry-After") == "" {
		t.Errorf("409 attendu : %d %s", w.Code, w.Body)
	}
	close(porte)
	_ = io.Discard
}
