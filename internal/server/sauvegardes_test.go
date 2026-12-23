package server

import (
	"bytes"
	"encoding/json"
	"io"
	"log/slog"
	"net/http"
	"net/http/httptest"
	"strings"
	"testing"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakedatabasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakehc"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakezerobyte"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/syncsauv"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

const yamlSauvegardes = yamlTest + `
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [infra, media]
  databasus_url: https://databasus.example.test
  healthchecks_url: https://hc.example.test
  healthchecks_ping_url: https://ping.example.test/ping
  zerobyte_url: https://zerobyte.example.test
`

type bancSauv struct {
	srv      *Server
	db       *fakedatabasus.Fake
	hc       *fakehc.Fake
	plan     *sauvegardes.Plan
	vu       []*sauvegardes.Plan // plans passés à la construction des clients (URL imposées par la gateway)
	journaux bytes.Buffer        // journaux de la gateway
	porte    chan struct{}       // si non nil, Databasus bloque la connexion jusqu'à sa fermeture
}

const (
	mdpTech = "MDP-TECH-GATEWAY"
	cleAPI  = "API-GATEWAY-SECRET"
)

func nouveauSauv(t *testing.T) *bancSauv {
	t.Helper()
	f, err := sauvegardes.Charger("../sauvegardes/testdata/jobs.yaml")
	if err != nil {
		t.Fatal(err)
	}
	res := sauvegardes.Analyser(f, sauvegardes.Options{Depot: "../sauvegardes/testdata/depot", Env: func(string) (string, bool) { return "", false }})
	if !res.OK() {
		t.Fatal(res.Erreurs())
	}
	env := map[string]string{"DATABASUS_EMAIL": "tech@example.test", "DATABASUS_PASSWORD": mdpTech,
		"HC_API_KEY_INFRA": cleAPI, "HC_API_KEY_MEDIA": cleAPI + "-media",
		"S3_S3_TEST_ACCESS_KEY": "a", "S3_S3_TEST_SECRET_KEY": "b", "ZEROBYTE_API_KEY": "zb", "RESTIC_S3_TEST_PASSWORD": "r"}
	for _, j := range []string{"KEYCLOAK_PRIMARY", "KEYCLOAK_SECONDARY", "IMMICH", "RIFTBOUND_MONGODB"} {
		env["DBADMIN_"+j+"_USER"], env["DBADMIN_"+j+"_PASSWORD"] = "adm", "pw"
	}
	b := &bancSauv{db: fakedatabasus.New("tech@example.test", mdpTech), hc: fakehc.New(cleAPI, cleAPI+"-media"), plan: res.Plan}
	sdb := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) {
		if b.porte != nil && r.URL.Path == "/api/v1/sessions" {
			<-b.porte
		}
		b.db.ServeHTTP(w, r)
	}))
	shc := httptest.NewServer(b.hc)
	zbf := fakezerobyte.New("zb", "https://ping.example.test")
	zbf.Machines = []map[string]any{{"id": "a1", "name": "project", "status": "online", "trustedRoots": []map[string]any{{"id": "r1", "label": "app-data", "canBackup": true}}}}
	szb := httptest.NewServer(zbf)
	t.Cleanup(sdb.Close)
	t.Cleanup(shc.Close)
	t.Cleanup(szb.Close)
	cfg, err := config.Parse([]byte(yamlSauvegardes))
	if err != nil {
		t.Fatal(err)
	}
	mgr := &syncsauv.Manager{Cfg: cfg.Sauvegardes, Log: slog.New(slog.NewJSONHandler(io.Discard, nil)),
		Env: func(k string) (string, bool) { v, ok := env[k]; return v, ok },
		Deps: func(p *sauvegardes.Plan) syncsauv.Dependances {
			b.vu = append(b.vu, p)
			return syncsauv.Dependances{Databasus: databasus.New(sdb.URL), Zerobyte: zerobyte.New(szb.URL, "zb"), HC: func(c string) *healthchecks.Client { return healthchecks.New(shc.URL, c) }}
		}}
	bon := &oidc.Claims{Repository: "silvainlud/cloud-infra", Ref: "refs/heads/main", Environment: "infra-sauvegardes",
		JobWorkflowRef: "silvainlud/cloud-infra/.github/workflows/sauvegardes.yml@refs/heads/main", Actor: "silvainlud"}
	mauvais := *bon
	mauvais.Environment = "production"
	b.srv, err = New(Options{Cfg: cfg, Auth: stubAuth{"bon": bon, "mauvais": &mauvais}, Coolify: map[string]Coolify{"project": coolifyInutile{}},
		Sauvegardes: mgr, LimiteDepot: 1000, LimiteRessource: 1000, Log: slog.New(slog.NewJSONHandler(&b.journaux, nil)), Now: time.Now})
	if err != nil {
		t.Fatal(err)
	}
	return b
}

func (b *bancSauv) corps(dry *bool, mod func(*sauvegardes.Plan)) string {
	p := *b.plan
	p.Jobs = append([]sauvegardes.JobPlan{}, b.plan.Jobs...)
	if mod != nil {
		mod(&p)
	}
	d := map[string]any{"commit": "abc1234", "plan": p}
	if dry != nil {
		d["dry_run"] = *dry
	}
	j, _ := json.Marshal(d)
	return string(j)
}

func (b *bancSauv) attendre(t *testing.T, id string) map[string]any {
	t.Helper()
	for i := 0; i < 200; i++ {
		w := appel(b.srv, "GET", "/v1/sauvegardes/syncs/"+id, "bon", "")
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

func TestSauvegardesRoutesAbsentesSansConfiguration(t *testing.T) {
	e := nouveau(t)
	if w := appel(e.srv, "POST", "/v1/sauvegardes/syncs", "x", "{}"); w.Code != 404 {
		t.Errorf("code %d, 404 attendu quand le volet est désactivé", w.Code)
	}
}

func TestSauvegardesAuthentification(t *testing.T) {
	b := nouveauSauv(t)
	c := b.corps(nil, nil)
	if w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "", c); w.Code != 401 {
		t.Errorf("sans jeton : %d", w.Code)
	}
	if w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "mauvais", c); w.Code != 403 || strings.Contains(w.Body.String(), "environnement") {
		t.Errorf("claims refusés : %d %s", w.Code, w.Body)
	}
	if w := appel(b.srv, "GET", "/v1/sauvegardes/syncs/x", "mauvais", ""); w.Code != 403 {
		t.Errorf("lecture refusée : %d", w.Code)
	}
}

func TestSauvegardesSimulationParDefautPuisApplication(t *testing.T) {
	b := nouveauSauv(t)
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, nil))
	if w.Code != 202 {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	var r map[string]any
	json.Unmarshal(w.Body.Bytes(), &r)
	if r["dry_run"] != true {
		t.Errorf("simulation attendue par défaut : %v", r)
	}
	fin := b.attendre(t, r["id"].(string))
	if fin["etat"] != "reussi" || len(b.hc.Checks(cleAPI)) != 0 || len(b.db.Bases) != 0 {
		t.Fatalf("la simulation ne crée rien : %v", fin)
	}
	faux := false
	w = appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(&faux, nil))
	if w.Code != 202 {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	json.Unmarshal(w.Body.Bytes(), &r)
	if fin := b.attendre(t, r["id"].(string)); fin["etat"] != "reussi" || len(b.db.Bases) != 4 || len(b.hc.Checks(cleAPI))+len(b.hc.Checks(cleAPI+"-media")) != 7 {
		t.Fatalf("%v (bases %d)", fin, len(b.db.Bases))
	}
	// la réponse ne contient aucun secret
	w = appel(b.srv, "GET", "/v1/sauvegardes/syncs/"+r["id"].(string), "bon", "")
	for _, s := range []string{mdpTech, cleAPI, "mdp-genere"} {
		if strings.Contains(w.Body.String(), s) {
			t.Errorf("secret dans la réponse : %s", s)
		}
	}
	if w := appel(b.srv, "GET", "/v1/sauvegardes/syncs/inconnue", "bon", ""); w.Code != 404 {
		t.Errorf("%d", w.Code)
	}
}

func TestSauvegardesLaGatewayImposeSesURL(t *testing.T) {
	b := nouveauSauv(t)
	piege := func(p *sauvegardes.Plan) {
		p.DatabasusURL, p.HCURL, p.HCPingURL = "https://attaquant.example", "https://attaquant.example", "https://attaquant.example/ping"
	}
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, piege))
	if w.Code != 202 {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	var r map[string]any
	json.Unmarshal(w.Body.Bytes(), &r)
	b.attendre(t, r["id"].(string))
	if len(b.vu) != 1 || b.vu[0].DatabasusURL != "https://databasus.example.test" || b.vu[0].HCURL != "https://hc.example.test" || b.vu[0].HCPingURL != "https://ping.example.test/ping" {
		t.Errorf("les URL du plan doivent être remplacées par celles de la gateway : %+v", b.vu)
	}
}

func TestSauvegardesPlansRefuses(t *testing.T) {
	b := nouveauSauv(t)
	cas := map[string]func(*sauvegardes.Plan){
		"namespace hors liste blanche": func(p *sauvegardes.Plan) {
			p.Jobs[0].Namespace = "riftbound"
			p.Namespaces = append(p.Namespaces, sauvegardes.NamespacePlan{Cle: "riftbound", Nom: "R"})
		},
		"nom de job piégé": func(p *sauvegardes.Plan) { p.Jobs[0].Cle = "x;DBADMIN" },
		"hôte invalide":    func(p *sauvegardes.Plan) { p.Jobs[0].Hote = "h ost\nautre" },
		"hôte de passerelle par nom": func(p *sauvegardes.Plan) {
			for i := range p.Jobs {
				if p.Jobs[i].Chemin == "passerelle" {
					p.Jobs[i].Hote = "git-db"
				}
			}
		},
		"hôte de passerelle hors tailnet": func(p *sauvegardes.Plan) {
			for i := range p.Jobs {
				if p.Jobs[i].Chemin == "passerelle" {
					p.Jobs[i].Hote = "192.168.1.5"
				}
			}
		},
		"port invalide":    func(p *sauvegardes.Plan) { p.Jobs[0].Port = 70000 },
		"cron invalide":    func(p *sauvegardes.Plan) { p.Jobs[0].Cron = "pas un cron" },
		"rétention vide":   func(p *sauvegardes.Plan) { p.Jobs[0].Retention = sauvegardes.Retention{} },
		"type inconnu":     func(p *sauvegardes.Plan) { p.Jobs[0].Type = "mysql" },
		"stockage inconnu": func(p *sauvegardes.Plan) { p.Jobs[0].Stockage = "autre" },
	}
	for nom, mod := range cas {
		w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, mod))
		if w.Code != 400 {
			t.Errorf("%s : %d %s", nom, w.Code, w.Body)
		}
	}
	if w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", `{"commit":"x"}`); w.Code != 400 {
		t.Errorf("plan absent : %d", w.Code)
	}
	if w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", `{pas du json`); w.Code != 400 {
		t.Errorf("JSON invalide : %d", w.Code)
	}
	if len(b.vu) != 0 {
		t.Error("aucun client ne doit être construit pour un plan refusé")
	}
	// variables d'environnement absentes de la gateway : refus explicite (noms seulement)
	b.srv.o.Sauvegardes.Env = func(string) (string, bool) { return "", false }
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, nil))
	if w.Code != 400 || !strings.Contains(w.Body.String(), "DATABASUS_EMAIL") {
		t.Errorf("%d %s", w.Code, w.Body)
	}
}

func TestSauvegardes409PendantUneOperation(t *testing.T) {
	b := nouveauSauv(t)
	b.porte = make(chan struct{})
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, nil))
	if w.Code != 202 {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	var r map[string]any
	json.Unmarshal(w.Body.Bytes(), &r)
	w2 := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, nil))
	if w2.Code != 409 || w2.Header().Get("Retry-After") == "" || !strings.Contains(w2.Body.String(), r["id"].(string)) {
		t.Errorf("409 attendu : %d %s", w2.Code, w2.Body)
	}
	close(b.porte)
	b.attendre(t, r["id"].(string))
	if w3 := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, nil)); w3.Code != 202 {
		t.Errorf("après la fin : %d", w3.Code)
	}
}

// Décalage de versions action/gateway : un plan avec un champ inconnu (plus récent que la gateway) est accepté, le champ est ignoré et
// signalé dans les journaux ; une syntaxe invalide ou un corps trop gros donnent une cause utile, avec la vraie erreur dans les journaux.
func TestSauvegardesDecalageDeVersions(t *testing.T) {
	b := nouveauSauv(t)
	corps := strings.Replace(b.corps(nil, nil), `"jobs":[{`, `"jobs":[{"champ_futur":1,`, 1)
	corps = strings.Replace(corps, `"plan":{`, `"plan":{"nouveau_bloc":{"x":1},`, 1)
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", corps)
	if w.Code != 202 {
		t.Fatalf("champ inconnu : %d %s", w.Code, w.Body)
	}
	l := b.journaux.String()
	for _, m := range []string{"champs inconnus ignorés", "champ_futur", "nouveau_bloc"} {
		if !strings.Contains(l, m) {
			t.Errorf("journaux sans %q : %s", m, l)
		}
	}
	// syntaxe invalide : cause utile pour l'action, détail dans les journaux
	b.journaux.Reset()
	w = appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", `{"commit": "x", "plan": {`)
	if w.Code != 400 || !strings.Contains(b.journaux.String(), "refusé") {
		t.Errorf("syntaxe : %d %s %s", w.Code, w.Body, b.journaux.String())
	}
	// type inattendu : nom du champ, jamais la valeur
	w = appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", `{"commit": 12}`)
	if w.Code != 400 || !strings.Contains(w.Body.String(), "commit") {
		t.Errorf("type : %d %s", w.Code, w.Body)
	}
	// corps trop volumineux
	w = appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", `{"commit":"`+strings.Repeat("a", tailleCorpsSauvegardes)+`"}`)
	if w.Code != 413 || !strings.Contains(w.Body.String(), "trop volumineux") || !strings.Contains(b.journaux.String(), "trop volumineux") {
		t.Errorf("taille : %d %s", w.Code, w.Body)
	}
}

// Le plan complet réellement produit (plan JSON de l'action) est décodé sans perte par la gateway : régression sur les champs ajoutés.
func TestPlanDeLActionDecodeParLaGateway(t *testing.T) {
	b := nouveauSauv(t)
	var d syncsauv.Demande
	if err := decoderStrict([]byte(b.corps(nil, nil)), &d); err != nil {
		t.Fatal(err)
	}
	if inc := champsInconnus([]byte(b.corps(nil, nil)), d); len(inc) != 0 {
		t.Logf("champs à valeur vide (non significatifs) : %v", inc)
	}
	if err := d.Plan.Controler(); err != nil {
		t.Fatal(err)
	}
}

// Non-régression : la limite globale (8 Ko) coupait le plan réel (~8,3 Ko) avant celle du handler (512 Ko), avec un 413 annonçant « 512 Ko ».
func TestSauvegardesCorpsAuDessusDe8Ko(t *testing.T) {
	b := nouveauSauv(t)
	grand := strings.TrimSuffix(b.corps(nil, nil), "}") + `,"remplissage":"` + strings.Repeat("x", 40<<10) + `"}`
	if len(grand) < 40<<10 {
		t.Fatal("corps trop petit pour le test")
	}
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", grand)
	if w.Code != 202 {
		t.Fatalf("un corps de %d octets doit passer (champ inconnu ignoré) : %d %s", len(grand), w.Code, w.Body)
	}
	if len(b.corps(nil, nil)) >= 64<<10 {
		t.Errorf("le plan de test dépasse 64 Ko : %d", len(b.corps(nil, nil)))
	}
}

func TestSauvegardesCorpsTropVolumineux(t *testing.T) {
	b := nouveauSauv(t)
	enorme := strings.TrimSuffix(b.corps(nil, nil), "}") + `,"remplissage":"` + strings.Repeat("x", tailleCorpsSauvegardes) + `"}`
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", enorme)
	if w.Code != 413 || !strings.Contains(w.Body.String(), "524288") {
		t.Fatalf("%d %s", w.Code, w.Body)
	}
	if !strings.Contains(b.journaux.String(), "limite_octets") || !strings.Contains(b.journaux.String(), "taille_annoncee_octets") {
		t.Errorf("journaux sans taille : %s", b.journaux.String())
	}
}

func TestSauvegardesFichiersRefusesSiNamespaceOuURLAbsents(t *testing.T) {
	b := nouveauSauv(t)
	w := appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, func(p *sauvegardes.Plan) {
		p.Fichiers = append([]sauvegardes.FichierPlan{}, p.Fichiers...)
		p.Fichiers[0].Namespace = "clandestin"
	}))
	if w.Code != 400 {
		t.Errorf("namespace non autorisé pour un job files : %d %s", w.Code, w.Body)
	}
	// L'URL de Zerobyte vient de la configuration de la gateway : sans elle, un plan avec des jobs files est refusé.
	b.srv.o.Sauvegardes.Cfg.ZerobyteURL = ""
	w = appel(b.srv, "POST", "/v1/sauvegardes/syncs", "bon", b.corps(nil, nil))
	if w.Code != 400 || !strings.Contains(w.Body.String(), "zerobyte_url") {
		t.Errorf("zerobyte_url absent : %d %s", w.Code, w.Body)
	}
	if len(b.vu) != 0 {
		t.Error("aucun client ne doit être construit pour un plan refusé")
	}
}
