package syncsauv

import (
	"context"
	"encoding/json"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakedatabasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakehc"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
)

const (
	motDePasseTech = "MDP-TECHNIQUE-SECRET"
	cleAPIInfra    = "HCAPI-INFRA-SECRET"
	cleAPIMedia    = "HCAPI-MEDIA-SECRET"
	clePingInfra   = "PING-INFRA-SECRET"
	clePingMedia   = "PING-MEDIA-SECRET"
	s3Acces        = "S3-ACCES-SECRET"
	s3Secret       = "S3-SECRET-SECRET"
	mdpAdmin       = "ADMIN-DB-SECRET"
)

type banc struct {
	t    *testing.T
	db   *fakedatabasus.Fake
	hc   *fakehc.Fake
	dep  Dependances
	env  map[string]string
	plan *sauvegardes.Plan
}

func nouveauBanc(t *testing.T) *banc {
	t.Helper()
	f, err := sauvegardes.Charger("../sauvegardes/testdata/jobs.yaml")
	if err != nil {
		t.Fatal(err)
	}
	env := map[string]string{
		"DATABASUS_EMAIL": "tech@example.test", "DATABASUS_PASSWORD": motDePasseTech,
		"HC_API_KEY_INFRA": cleAPIInfra, "HC_PING_KEY_INFRA": clePingInfra, "HC_API_KEY_MEDIA": cleAPIMedia, "HC_PING_KEY_MEDIA": clePingMedia,
		"S3_S3_TEST_ACCESS_KEY": s3Acces, "S3_S3_TEST_SECRET_KEY": s3Secret,
	}
	for _, j := range []string{"KEYCLOAK_PRIMARY", "KEYCLOAK_SECONDARY", "IMMICH", "RIFTBOUND_MONGODB"} {
		env["DBADMIN_"+j+"_USER"], env["DBADMIN_"+j+"_PASSWORD"] = "admin-"+strings.ToLower(j), mdpAdmin
	}
	res := sauvegardes.Analyser(f, sauvegardes.Options{Depot: "../sauvegardes/testdata/depot", Env: func(k string) (string, bool) { v, ok := env[k]; return v, ok }})
	if !res.OK() {
		t.Fatalf("plan invalide : %v", res.Erreurs())
	}
	b := &banc{t: t, env: env, plan: res.Plan}
	b.db = fakedatabasus.New("tech@example.test", motDePasseTech)
	b.hc = fakehc.New(cleAPIInfra, cleAPIMedia)
	sdb, shc := httptest.NewServer(b.db), httptest.NewServer(b.hc)
	t.Cleanup(sdb.Close)
	t.Cleanup(shc.Close)
	b.dep = Dependances{Databasus: databasus.New(sdb.URL), HC: func(cle string) *healthchecks.Client { return healthchecks.New(shc.URL, cle) }}
	b.plan.HCPingURL = "https://ping.example.test/ping"
	return b
}

func (b *banc) lancer(dry bool, supprimer bool) (*Rapport, error) {
	b.db.Appels = nil
	b.t.Helper()
	return Synchroniser(context.Background(), b.plan, b.dep, Options{DryRun: dry, SupprimerOrphelins: supprimer, Env: func(k string) (string, bool) { v, ok := b.env[k]; return v, ok }})
}

func (b *banc) ecritures() []string {
	var o []string
	for _, a := range b.db.Appels {
		if (strings.HasPrefix(a, "POST") || strings.HasPrefix(a, "PUT") || strings.HasPrefix(a, "DELETE")) && !strings.HasPrefix(a, "POST /sessions") {
			o = append(o, a)
		}
	}
	return o
}

func actions(r *Rapport, typ string) map[string]int {
	m := map[string]int{}
	for _, e := range r.Elements {
		if e.Type == typ {
			m[e.Action]++
		}
	}
	return m
}

func TestSimulationNeModifieRien(t *testing.T) {
	b := nouveauBanc(t)
	r, err := b.lancer(true, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if !r.DryRun || actions(r, "base")[SimuleCre] != 4 || actions(r, "check")[SimuleCre] != 4 || actions(r, "espace")[SimuleCre] != 2 {
		t.Errorf("rapport de simulation : %v %v", r.Compte(), r.Elements)
	}
	if e := b.ecritures(); len(e) != 0 {
		t.Errorf("la simulation ne doit rien écrire dans Databasus : %v", e)
	}
	if len(b.hc.Checks(cleAPIInfra))+len(b.hc.Checks(cleAPIMedia)) != 0 {
		t.Error("la simulation ne doit rien créer dans Healthchecks")
	}
	for _, a := range b.hc.Appels {
		if strings.HasPrefix(a, "POST") || strings.HasPrefix(a, "DELETE") {
			t.Errorf("écriture Healthchecks en simulation : %s", a)
		}
	}
}

func TestApplicationPuisIdempotence(t *testing.T) {
	b := nouveauBanc(t)
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	for _, typ := range []string{"base", "check", "notifier", "planning"} {
		if actions(r, typ)[Cree] != 4 {
			t.Errorf("%s : %v", typ, actions(r, typ))
		}
	}
	if actions(r, "espace")[Cree] != 2 || actions(r, "stockage")[Cree] != 2 {
		t.Errorf("espaces/stockages : %v %v", actions(r, "espace"), actions(r, "stockage"))
	}
	// Healthchecks : un projet par namespace, filtre sur le corps, planning en UTC
	infra := b.hc.Checks(cleAPIInfra)
	if len(infra) != 2 || len(b.hc.Checks(cleAPIMedia)) != 2 {
		t.Fatalf("checks : %d %d", len(infra), len(b.hc.Checks(cleAPIMedia)))
	}
	var kp fakehc.Check
	for _, c := range infra {
		if c.Slug == "db-keycloak-primary" {
			kp = c
		}
	}
	if kp.Schedule != "0 2 * * *" || kp.Tz != "UTC" || kp.Grace != 7200 || !kp.FilterHTTPBody || kp.SuccessKw != "Backup completed" || kp.FailureKw != "Backup failed" || kp.Methods != "POST" || !strings.Contains(kp.Tags, "cloud-infra-deployer") {
		t.Errorf("check : %+v", kp)
	}
	// Databasus : espaces par nom, stockage par namespace, notifier vers le ping du slug, base avec compte limité, GFS
	if len(b.db.Espaces) != 2 || b.db.Espaces[0]["name"] != "Silvain.EU | Cloud Provider" {
		t.Errorf("espaces : %v", b.db.Espaces)
	}
	var st fakedatabasus.Objet
	for _, s := range b.db.Stockages {
		if s["workspaceId"] == b.db.Espaces[0]["id"] {
			st = s
		}
	}
	set := st["settings"].(map[string]any)
	if set["s3Prefix"] != "infra" || set["s3Bucket"] != "databasus" || set["isVirtualHostedStyle"] != true {
		t.Errorf("stockage : %v", set)
	}
	if b.db.Secrets[st["id"].(string)]["s3SecretKey"] != s3Secret {
		t.Error("la clé S3 doit parvenir à Databasus")
	}
	var n fakedatabasus.Objet
	for _, x := range b.db.Notifiers {
		if x["name"] == "ping-db-keycloak-primary" {
			n = x
		}
	}
	if u := n["settings"].(map[string]any)["webhookUrl"]; u != "https://ping.example.test/ping/"+clePingInfra+"/db-keycloak-primary" {
		t.Errorf("webhook : %v", u)
	}
	var base fakedatabasus.Objet
	for _, x := range b.db.Bases {
		if x["name"] == "keycloak-primary" {
			base = x
		}
	}
	bs := base["settings"].(map[string]any)
	if bs["host"] != "keycloak-database" || bs["database"] != "keycloak" || !strings.HasPrefix(bs["username"].(string), "databasus-ro-") || b.db.ComptesCrees != 4 {
		t.Errorf("base : %v (comptes créés : %d)", bs, b.db.ComptesCrees)
	}
	if len(base["notifierIds"].([]any)) != 1 {
		t.Errorf("notifiers : %v", base["notifierIds"])
	}
	cfg := b.db.Configs[base["id"].(string)]
	rt := cfg["settings"].(map[string]any)["retention"].(map[string]any)
	if rt["policy"] != "GFS" || rt["gfsHours"] != 24.0 || rt["gfsDays"] != 10.0 || rt["gfsWeeks"] != 8.0 || rt["gfsMonths"] != 5.0 || rt["gfsYears"] != 3.0 {
		t.Errorf("rétention : %v", rt)
	}
	if cfg["settings"].(map[string]any)["schedule"].(map[string]any)["cronExpression"] != "0 2 * * *" || cfg["isBackupsEnabled"] != true {
		t.Errorf("planning : %v", cfg)
	}
	// MongoDB via la passerelle : hôte Tailscale et port attribué
	for _, x := range b.db.Bases {
		if x["name"] == "riftbound-mongodb" {
			s := x["settings"].(map[string]any)
			if s["type"] != "MONGODB" || s["host"] != "git-db" || s["port"] != 5441.0 || s["database"] != "riftbound" || s["authDatabase"] != "admin" {
				t.Errorf("mongodb : %v", s)
			}
		}
	}
	// aucun secret dans le rapport
	rapport, _ := json.Marshal(r)
	for _, secret := range []string{motDePasseTech, cleAPIInfra, cleAPIMedia, clePingInfra, clePingMedia, s3Acces, s3Secret, mdpAdmin, "mdp-genere"} {
		if strings.Contains(string(rapport), secret) {
			t.Errorf("le rapport contient un secret : %s", secret)
		}
	}

	// seconde exécution : rien ne change, aucune écriture
	r2, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r2.Elements)
	}
	if e := b.ecritures(); len(e) != 0 {
		t.Errorf("rejeu : aucune écriture attendue, obtenu %v", e)
	}
	for _, el := range r2.Elements {
		if el.Action != Inchange {
			t.Errorf("rejeu : %+v", el)
		}
	}
}

func TestModificationsCiblees(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	comptes := b.db.ComptesCrees
	// rétention et grâce modifiées pour un job : seuls son planning et son check changent
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Cle == "immich" {
			b.plan.Jobs[i].Retention.Annuelles = 5
			b.plan.Jobs[i].GraceSec = 3600
		}
	}
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	maj := 0
	for _, e := range r.Elements {
		if e.Action == MisAJour {
			maj++
			if !((e.Type == "planning" && e.Detail == "rétention") || (e.Type == "check" && e.Detail == "grace")) || e.Cle != "immich" && e.Cle != "db-immich" {
				t.Errorf("mise à jour inattendue : %+v", e)
			}
		} else if e.Action != Inchange {
			t.Errorf("inattendu : %+v", e)
		}
	}
	if maj != 2 || b.db.ComptesCrees != comptes {
		t.Errorf("%d mises à jour, comptes %d→%d", maj, comptes, b.db.ComptesCrees)
	}
	// changement d'alias réseau : la base est mise à jour avec un nouveau compte limité (le secret doit être renvoyé)
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Cle == "immich" {
			b.plan.Jobs[i].Hote = "immich-database-v2"
		}
	}
	r, err = b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v %+v", err, r.Elements)
	}
	if b.db.ComptesCrees != comptes+1 {
		t.Errorf("un nouveau compte limité était nécessaire : %d", b.db.ComptesCrees)
	}
	if got := actions(r, "base")[MisAJour]; got != 1 {
		t.Errorf("%v", r.Elements)
	}
}

func TestOrphelinsEtSuppression(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	hc := b.dep.HC(cleAPIInfra)
	hc.Upsert(context.Background(), healthchecks.Spec{Name: "ancien", Slug: "db-ancien", Tags: healthchecks.TagGere, Schedule: "0 1 * * *", Tz: "UTC", GraceSec: 600})
	hc.Upsert(context.Background(), healthchecks.Spec{Name: "manuel", Slug: "perso", Tags: "autre", Schedule: "0 1 * * *", Tz: "UTC", GraceSec: 600})
	// une base inconnue de jobs.yaml dans l'espace Databasus
	ws := b.db.Espaces[0]["id"].(string)
	b.db.Bases = append(b.db.Bases, fakedatabasus.Objet{"id": "x", "workspaceId": ws, "name": "inconnue", "settings": map[string]any{"type": "POSTGRES_LOGICAL", "host": "h", "port": 1.0}, "notifierIds": []any{}})
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	if actions(r, "check")[Orphelin] != 1 || actions(r, "base")[Orphelin] != 1 || len(b.hc.Checks(cleAPIInfra)) != 4 {
		t.Errorf("orphelins signalés sans suppression : %v", r.Elements)
	}
	// suppression demandée mais simulation : rien
	if _, err := b.lancer(true, true); err != nil || len(b.hc.Checks(cleAPIInfra)) != 4 {
		t.Errorf("simulation : %v", err)
	}
	r, err = b.lancer(false, true)
	if err != nil {
		t.Fatal(err)
	}
	if actions(r, "check")[Supprime] != 1 {
		t.Errorf("%v", r.Elements)
	}
	slugs := []string{}
	for _, c := range b.hc.Checks(cleAPIInfra) {
		slugs = append(slugs, c.Slug)
	}
	if strings.Join(slugs, ",") != "db-keycloak-primary,db-keycloak-secondary,perso" {
		t.Errorf("le check non marqué doit survivre : %v", slugs)
	}
	for _, e := range b.ecritures() {
		if strings.HasPrefix(e, "DELETE") {
			t.Errorf("le deployer ne supprime jamais rien dans Databasus : %s", e)
		}
	}
}

func TestEchecIsoleEtAutresPoursuivent(t *testing.T) {
	b := nouveauBanc(t)
	b.db.BaseInjoignable["immich-database"] = true
	r, err := b.lancer(false, false)
	if err == nil || r.Echecs == 0 {
		t.Fatalf("un échec doit être rapporté : %v", err)
	}
	if actions(r, "base")[Echec] != 1 || actions(r, "base")[Cree] != 3 {
		t.Errorf("les autres bases doivent être créées : %v", actions(r, "base"))
	}
	for _, e := range r.Elements {
		if e.Action == Echec && (strings.Contains(e.Detail, mdpAdmin) || strings.Contains(e.Detail, motDePasseTech)) {
			t.Errorf("secret dans l'échec : %+v", e)
		}
	}
}

func TestVariablesAbsentes(t *testing.T) {
	b := nouveauBanc(t)
	delete(b.env, "HC_PING_KEY_MEDIA")
	delete(b.env, "DBADMIN_IMMICH_PASSWORD")
	r, err := b.lancer(false, false)
	if err == nil || !strings.Contains(err.Error(), "HC_PING_KEY_MEDIA") || !strings.Contains(err.Error(), "DBADMIN_IMMICH_PASSWORD") {
		t.Fatalf("%v", err)
	}
	if len(r.Elements) != 0 || len(b.db.Appels) != 0 {
		t.Error("aucun appel avant d'avoir vérifié les variables")
	}
}

func TestBaseSansNom(t *testing.T) {
	b := nouveauBanc(t)
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Cle == "riftbound-mongodb" {
			b.plan.Jobs[i].Base = ""
		}
	}
	r, err := b.lancer(true, false)
	if err == nil || r == nil || r.Echecs == 0 || !strings.Contains(r.Texte(), "base: obligatoire") {
		t.Fatalf("%v", err)
	}
}

func TestCompteDejaLimite(t *testing.T) {
	b := nouveauBanc(t)
	b.db.NonAdvisable = true
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	if b.db.ComptesCrees != 0 {
		t.Error("un compte déjà limité ne doit pas être recréé")
	}
}

func TestCanalAbsentPasDeCheckSansAlerte(t *testing.T) {
	b := nouveauBanc(t)
	b.hc.Canaux[cleAPIMedia] = nil // projet « media » sans aucune intégration
	r, err := b.lancer(false, false)
	if err == nil || r.Echecs == 0 {
		t.Fatalf("l'absence d'intégration doit échouer : %v", err)
	}
	if len(b.hc.Checks(cleAPIMedia)) != 0 {
		t.Errorf("aucun check ne doit être créé sans canal d'alerte : %v", b.hc.Checks(cleAPIMedia))
	}
	if !strings.Contains(r.Texte(), "Integrations → Add Integration → email") {
		t.Errorf("message à améliorer : %s", r.Texte())
	}
	if len(b.hc.Checks(cleAPIInfra)) == 0 {
		t.Error("les autres namespaces continuent")
	}
}

func TestCanauxParNomEtType(t *testing.T) {
	b := nouveauBanc(t)
	b.hc.Canaux[cleAPIInfra] = append(b.hc.Canaux[cleAPIInfra], fakehc.Canal{ID: "22222222-0000-4000-8000-000000000001", Name: "Astreinte", Kind: "email"})
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Namespace == "infra" {
			b.plan.Jobs[i].Canaux = []sauvegardes.CanalAlerte{{Nom: "Astreinte", Type: "email"}}
		}
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	for _, c := range b.hc.Checks(cleAPIInfra) {
		if c.Channels != "22222222-0000-4000-8000-000000000001" {
			t.Errorf("canal par nom et type : %q", c.Channels)
		}
	}
	// mauvais type, nom inconnu, nom en double : échec avec la marche à suivre, sans check créé
	cas := []struct {
		nom, voulu, attendu string
		canal               sauvegardes.CanalAlerte
	}{
		{"mauvais type", "", "son type est \"email\"", sauvegardes.CanalAlerte{Nom: "Email", Type: "slack"}},
		{"nom inconnu", "", "intégrations de type email présentes : « Email »", sauvegardes.CanalAlerte{Nom: "Inconnu", Type: "email"}},
	}
	for _, c := range cas {
		b2 := nouveauBanc(t)
		for i := range b2.plan.Jobs {
			if b2.plan.Jobs[i].Namespace == "media" {
				b2.plan.Jobs[i].Canaux = []sauvegardes.CanalAlerte{c.canal}
			}
		}
		r, err := b2.lancer(false, false)
		if err == nil || !strings.Contains(r.Texte(), c.attendu) || !strings.Contains(r.Texte(), "Integrations → Add Integration") {
			t.Errorf("%s : %v\n%s", c.nom, err, r.Texte())
		}
		if len(b2.hc.Checks(cleAPIMedia)) != 0 {
			t.Errorf("%s : aucun check sans alerte", c.nom)
		}
	}
	b3 := nouveauBanc(t)
	b3.hc.Canaux[cleAPIMedia] = append(b3.hc.Canaux[cleAPIMedia], fakehc.Canal{ID: "44444444-0000-4000-8000-000000000001", Name: "Email", Kind: "email"})
	if r, err := b3.lancer(false, false); err == nil || !strings.Contains(r.Texte(), "ambiguë") {
		t.Errorf("nom en double : %v", err)
	}
}

func TestChangementDeCanalMetAJour(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	b.hc.Canaux[cleAPIMedia] = append(b.hc.Canaux[cleAPIMedia], fakehc.Canal{ID: "33333333-0000-4000-8000-000000000001", Name: "Autre", Kind: "email"})
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Namespace == "media" {
			b.plan.Jobs[i].Canaux = []sauvegardes.CanalAlerte{{Nom: "Autre", Type: "email"}}
		}
	}
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	if actions(r, "check")[MisAJour] == 0 {
		t.Errorf("le canal modifié doit être rapporté : %v", r.Elements)
	}
}

func TestWorkspaceSurnomme(t *testing.T) {
	b := nouveauBanc(t)
	for i := range b.plan.Namespaces {
		if b.plan.Namespaces[i].Cle == "media" {
			b.plan.Namespaces[i].Workspace = "Photos"
		}
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	vu := false
	for _, e := range b.db.Espaces {
		vu = vu || e["name"] == "Photos"
	}
	if !vu {
		t.Errorf("espaces : %+v", b.db.Espaces)
	}
}

func TestProjetHealthchecksAffiche(t *testing.T) {
	b := nouveauBanc(t)
	const id = "c4062d76-81a9-461c-bd28-ae874abc9438"
	b.plan.HCSiteURL = "https://hc.example.test"
	for i := range b.plan.Namespaces {
		if b.plan.Namespaces[i].Cle == "media" {
			b.plan.Namespaces[i].ProjetHCID = id
		}
	}
	r, err := b.lancer(true, false)
	if err != nil {
		t.Fatal(err)
	}
	lien := "https://hc.example.test/projects/" + id + "/checks/"
	if len(r.Projets) != 1 || r.Projets[0].Lien != lien || !strings.Contains(r.Texte(), lien) || !strings.Contains(r.Markdown(), "("+lien+")") {
		t.Errorf("%+v", r.Projets)
	}
}
