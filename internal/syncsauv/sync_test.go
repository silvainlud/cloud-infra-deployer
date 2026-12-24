package syncsauv

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"io"
	"log/slog"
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
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

const (
	motDePasseTech = "MDP-TECHNIQUE-SECRET"
	cleAPIInfra    = "HCAPI-INFRA-SECRET"
	cleAPIMedia    = "HCAPI-MEDIA-SECRET"
	s3Acces        = "S3-ACCES-SECRET"
	s3Secret       = "S3-SECRET-SECRET"
	mdpAdmin       = "ADMIN-DB-SECRET"
	cleZerobyte    = "ZB-CLE-SECRET"
	mdpRestic      = "RESTIC-MDP-SECRET"
)

type banc struct {
	t    *testing.T
	db   *fakedatabasus.Fake
	hc   *fakehc.Fake
	zb   *fakezerobyte.Fake
	dep  Dependances
	env  map[string]string
	plan *sauvegardes.Plan
}

// nouveauBanc : plan réduit aux jobs `database` (les tests historiques de Databasus et Healthchecks).
func nouveauBanc(t *testing.T) *banc {
	t.Helper()
	b := nouveauBancComplet(t)
	b.plan.Fichiers, b.plan.Volumes = nil, nil
	return b
}

// nouveauBancComplet : plan complet (bases et fichiers) avec un faux Zerobyte.
func nouveauBancComplet(t *testing.T) *banc {
	t.Helper()
	f, err := sauvegardes.Charger("../sauvegardes/testdata/jobs.yaml")
	if err != nil {
		t.Fatal(err)
	}
	env := map[string]string{
		"DATABASUS_EMAIL": "tech@example.test", "DATABASUS_PASSWORD": motDePasseTech,
		"HC_API_KEY_INFRA": cleAPIInfra, "HC_API_KEY_MEDIA": cleAPIMedia,
		"S3_S3_TEST_ACCESS_KEY": s3Acces, "S3_S3_TEST_SECRET_KEY": s3Secret,
		"ZEROBYTE_API_KEY": cleZerobyte, "RESTIC_S3_TEST_PASSWORD": mdpRestic, "ZEROBYTE_CREER_PLANNINGS": "true",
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
	b.zb = fakezerobyte.New(cleZerobyte, "https://ping.example.test")
	b.zb.Machines = []map[string]any{{"id": "agent-1", "name": "project", "status": "online",
		"trustedRoots": []map[string]any{{"id": "root-1", "label": "app-data", "canBackup": true}}}}
	sdb, shc, szb := httptest.NewServer(b.db), httptest.NewServer(b.hc), httptest.NewServer(b.zb)
	t.Cleanup(sdb.Close)
	t.Cleanup(shc.Close)
	t.Cleanup(szb.Close)
	b.dep = Dependances{Databasus: databasus.New(sdb.URL), Zerobyte: zerobyte.New(szb.URL, cleZerobyte),
		HC: func(cle string) *healthchecks.Client { return healthchecks.New(shc.URL, cle) }}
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
	// le webhook appelle <domaine de ping>/<uuid du check> : aucune clé de ping
	uuid := ""
	for _, c := range b.hc.Checks(cleAPIInfra) {
		if c.Slug == "db-keycloak-primary" {
			uuid = c.UUID
		}
	}
	if u := n["settings"].(map[string]any)["webhookUrl"]; uuid == "" || u != "https://ping.example.test/ping/"+uuid {
		t.Errorf("webhook : %v (uuid du check %q)", u, uuid)
	}
	var base fakedatabasus.Objet
	for _, x := range b.db.Bases {
		if x["name"] == "Keycloak : primaire" {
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
		if x["name"] == "Riftbound : MongoDB" {
			s := x["settings"].(map[string]any)
			if s["type"] != "MONGODB" || s["host"] != "100.64.0.42" || s["port"] != 5441.0 || s["database"] != "riftbound" || s["authDatabase"] != "admin" {
				t.Errorf("mongodb : %v", s)
			}
		}
	}
	// aucun secret dans le rapport
	rapport, _ := json.Marshal(r)
	for _, secret := range []string{motDePasseTech, cleAPIInfra, cleAPIMedia, s3Acces, s3Secret, mdpAdmin, "mdp-genere"} {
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
	delete(b.env, "HC_API_KEY_MEDIA")
	r, err := b.lancer(false, false)
	if err == nil || !strings.Contains(err.Error(), "HC_API_KEY_MEDIA") {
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

// fauxCoolify : variables de la ressource Coolify d'une stack, avec compteur de lectures.
type fauxCoolify struct {
	vars   map[string]string // nom de variable → valeur
	res    string
	lectes []string
	err    error
}

func (f *fauxCoolify) Lire(_ context.Context, ress []sauvegardes.RessourceLien, candidats []string) (Valeur, error) {
	f.lectes = append(f.lectes, ress[0].Stack)
	if f.err != nil {
		return Valeur{}, f.err
	}
	for _, c := range candidats {
		if v, ok := f.vars[c]; ok {
			return Valeur{Valeur: v, Variable: c, Ressource: f.res}, nil
		}
	}
	return Valeur{}, ErrAbsente
}

// sansRepli retire les variables DBADMIN_* de la gateway : les identifiants viennent de Coolify.
func sansRepli(b *banc, vars map[string]string) *fauxCoolify {
	for k := range b.env {
		if strings.HasPrefix(k, "DBADMIN_") {
			delete(b.env, k)
		}
	}
	fc := &fauxCoolify{vars: vars, res: "ressource-test"}
	b.dep.Variables = fc
	return fc
}

func TestIdentifiantsLusDansCoolify(t *testing.T) {
	b := nouveauBanc(t)
	fc := sansRepli(b, map[string]string{
		"POSTGRES_USER": "u-coolify", "POSTGRES_PASSWORD": "MDP-COOLIFY-SECRET",
		"MONGO_INITDB_ROOT_USERNAME": "root-coolify", "MONGO_INITDB_ROOT_PASSWORD": "MDP-COOLIFY-SECRET",
	})
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%s", err, r.Texte())
	}
	if len(fc.lectes) == 0 || len(r.Identifiants) != 4 {
		t.Errorf("lectures %v, origines %+v", fc.lectes, r.Identifiants)
	}
	if !strings.Contains(r.Texte(), "utilisateur ← POSTGRES_USER (ressource ressource-test)") {
		t.Errorf("l'origine (nom de variable) doit être rapportée : %s", r.Texte())
	}
	for _, sec := range []string{"MDP-COOLIFY-SECRET", "u-coolify", "root-coolify"} {
		if strings.Contains(r.Texte(), sec) || strings.Contains(r.Markdown(), sec) {
			t.Errorf("valeur lue dans Coolify présente dans le rapport : %s", sec)
		}
	}
}

func TestIdentifiantsCoolifyErreurs(t *testing.T) {
	cas := []struct {
		nom     string
		prep    func(*fauxCoolify)
		attendu string
	}{
		{"masquée", func(f *fauxCoolify) {
			f.err = errors.New("valeur vide ou masquée : le jeton Coolify du serveur x doit avoir la permission read:sensitive")
		}, "read:sensitive"},
		{"absente", func(f *fauxCoolify) { f.vars = map[string]string{} }, "mot de passe de la base"},
	}
	for _, c := range cas {
		b := nouveauBanc(t)
		fc := sansRepli(b, map[string]string{"POSTGRES_USER": "u", "POSTGRES_PASSWORD": "p", "MONGO_INITDB_ROOT_USERNAME": "u", "MONGO_INITDB_ROOT_PASSWORD": "p"})
		c.prep(fc)
		r, err := b.lancer(false, false)
		if err == nil || !strings.Contains(r.Texte(), c.attendu) {
			t.Errorf("%s : %v\n%s", c.nom, err, r.Texte())
		}
	}
	// ni repli ni lecteur : erreur claire
	b := nouveauBanc(t)
	sansRepli(b, nil)
	b.dep.Variables = nil
	if r, err := b.lancer(false, false); err == nil || !strings.Contains(r.Texte(), "identifiants de la base absents") {
		t.Errorf("aucune source : %v", err)
	}
}

func TestEnvironnementPrioritaireSurCoolify(t *testing.T) {
	b := nouveauBanc(t)
	fc := &fauxCoolify{vars: map[string]string{"POSTGRES_USER": "autre"}, res: "r"}
	b.dep.Variables = fc // les DBADMIN_* du banc restent définis : ils priment
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	if len(fc.lectes) != 0 {
		t.Errorf("l'environnement prime, Coolify ne doit pas être lu : %v", fc.lectes)
	}
}

func TestUtilisateurDeclareEnRepli(t *testing.T) {
	b := nouveauBanc(t)
	fc := sansRepli(b, map[string]string{"POSTGRES_PASSWORD": "p", "MONGO_INITDB_ROOT_PASSWORD": "p"})
	for i := range b.plan.Jobs {
		b.plan.Jobs[i].Identifiants.UtilisateurDeclare = "admin-depot"
	}
	r, err := b.lancer(false, false)
	if err != nil || !strings.Contains(r.Texte(), "utilisateur ← déclaré dans le dépôt") {
		t.Fatalf("%v\n%s", err, r.Texte())
	}
	_ = fc
}

func TestLectureCacheParStack(t *testing.T) {
	b := nouveauBanc(t)
	fc := sansRepli(b, map[string]string{"MONGO_INITDB_ROOT_USERNAME": "u", "MONGO_INITDB_ROOT_PASSWORD": "p", "POSTGRES_USER": "u", "POSTGRES_PASSWORD": "p"})
	var copie sauvegardes.JobPlan
	for _, j := range b.plan.Jobs {
		if j.Cle == "riftbound-mongodb" {
			copie = j
		}
	}
	copie.Cle, copie.Slug, copie.Base = "riftbound-mongodb-batch", "db-riftbound-batch", "riftbound-batch"
	b.plan.Jobs = append(b.plan.Jobs, copie)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	n := 0
	for _, s := range fc.lectes {
		if s == "project/riftbound/mongodb" {
			n++
		}
	}
	if n != 2 { // utilisateur + mot de passe, une fois pour les deux jobs de la stack
		t.Errorf("lectures pour la stack riftbound/mongodb : %d (%v)", n, fc.lectes)
	}
}

func TestSecretsManquantsSansDBADMIN(t *testing.T) {
	b := nouveauBanc(t)
	sansRepli(b, nil)
	m := SecretsManquants(b.plan, func(k string) (string, bool) { v, ok := b.env[k]; return v, ok })
	for _, n := range m {
		if strings.HasPrefix(n, "DBADMIN_") {
			t.Errorf("DBADMIN_* n'est qu'un repli facultatif : %v", m)
		}
	}
}

type clientCoolifyFaux struct {
	vars  map[string]string
	appel []string
}

func (c *clientCoolifyFaux) LireVariable(_ context.Context, typ, uuid, nom string) (string, bool, error) {
	c.appel = append(c.appel, typ+"/"+uuid+"/"+nom)
	v, ok := c.vars[nom]
	return v, ok, nil
}

func TestListeBlancheRessourcesCoolify(t *testing.T) {
	cl := &clientCoolifyFaux{vars: map[string]string{"POSTGRES_PASSWORD": "mdp-secret", "KC_DB_USERNAME": "admin", "MASQUE": "********"}}
	cfg := &config.Sauvegardes{Ressources: map[string]config.RessourceCoolify{
		"kc-db":  {Serveur: "data2", Equipe: "INFRA", UUID: "uuid-db-1111", Type: "service", Variables: []string{"POSTGRES_PASSWORD"}},
		"kc-app": {Serveur: "data2", Equipe: "INFRA", UUID: "uuid-app-2222", Type: "service", Variables: []string{"KC_DB_USERNAME"}},
	}}
	l := &lecteurAlias{cfg: cfg, clients: map[string]LecteurCoolify{"INFRA": cl}}
	db := sauvegardes.RessourceLien{Stack: "data2/keycloak/database", Serveur: "data2", Type: "service", UUID: "uuid-db-1111"}
	app := sauvegardes.RessourceLien{Stack: "data2/keycloak/keycloak", Serveur: "data2", Type: "service", UUID: "uuid-app-2222"}
	ctx := context.Background()

	// l'utilisateur est trouvé dans la ressource sœur ; la variable hors liste blanche n'est jamais lue
	v, err := l.Lire(ctx, []sauvegardes.RessourceLien{db, app}, []string{"POSTGRES_USER", "KC_DB_USERNAME"})
	if err != nil || v.Variable != "KC_DB_USERNAME" || v.Ressource != "kc-app" || v.Valeur != "admin" {
		t.Fatalf("%+v %v", v, err)
	}
	for _, a := range cl.appel {
		if strings.HasSuffix(a, "/POSTGRES_USER") {
			t.Errorf("variable hors liste blanche lue : %s", a)
		}
	}
	// uuid inconnu, mauvais type ou mauvais serveur : refus avant tout appel
	cl.appel = nil
	for _, mauvais := range []sauvegardes.RessourceLien{
		{Stack: "x/y", Serveur: "data2", Type: "service", UUID: "autre-uuid-3333"},
		{Stack: "x/y", Serveur: "data2", Type: "application", UUID: "uuid-db-1111"},
		{Stack: "x/y", Serveur: "project", Type: "service", UUID: "uuid-db-1111"},
	} {
		if _, err := l.Lire(ctx, []sauvegardes.RessourceLien{mauvais}, []string{"POSTGRES_PASSWORD"}); err == nil || !strings.Contains(err.Error(), "absente de sauvegardes.ressources") {
			t.Errorf("%+v : %v", mauvais, err)
		}
	}
	if len(cl.appel) != 0 {
		t.Errorf("aucun appel Coolify avant le contrôle : %v", cl.appel)
	}
	// valeur masquée (jeton sans read:sensitive)
	cfg.Ressources["kc-db"] = config.RessourceCoolify{Serveur: "data2", Equipe: "INFRA", UUID: "uuid-db-1111", Type: "service", Variables: []string{"MASQUE"}}
	if _, err := l.Lire(ctx, []sauvegardes.RessourceLien{db}, []string{"MASQUE"}); err == nil || !strings.Contains(err.Error(), "read:sensitive") || strings.Contains(err.Error(), "********") {
		t.Errorf("masquée : %v", err)
	}
	// variable partagée non résolue : ce n'est pas le vrai mot de passe, refusé avant tout appel Databasus ; équipe citée (pas le serveur)
	cl.vars["PARTAGEE"] = "{{team.MONGO_PASSWORD}}"
	cfg.Ressources["kc-db"] = config.RessourceCoolify{Serveur: "data2", Equipe: "INFRA", UUID: "uuid-db-1111", Type: "service", Variables: []string{"PARTAGEE"}}
	if _, err := l.Lire(ctx, []sauvegardes.RessourceLien{db}, []string{"PARTAGEE"}); err == nil || !strings.Contains(err.Error(), "variable partagée") || !strings.Contains(err.Error(), "INFRA") {
		t.Errorf("variable partagée : %v", err)
	}
	if _, err := l.Lire(ctx, []sauvegardes.RessourceLien{db}, []string{"MASQUE"}); err == nil {
		t.Log("variable MASQUE hors liste blanche refusée")
	}
	// absente
	if _, err := l.Lire(ctx, []sauvegardes.RessourceLien{app}, []string{"POSTGRES_PASSWORD"}); !errors.Is(err, ErrAbsente) {
		t.Errorf("absente : %v", err)
	}
}

func webhookDe(b *banc, nom string) string {
	for _, x := range b.db.Notifiers {
		if x["name"] == nom {
			return x["settings"].(map[string]any)["webhookUrl"].(string)
		}
	}
	return ""
}

// Un check recréé change d'uuid : le webhook est mis à jour à la synchronisation suivante.
func TestWebhookSuitLUUIDDuCheck(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	avant := webhookDe(b, "ping-db-keycloak-primary")
	// simulation sur un état complet : aucune différence, pas d'écriture
	if r, err := b.lancer(true, false); err != nil || r.Compte()[SimuleMaj] != 0 || r.Compte()[SimuleCre] != 0 {
		t.Fatalf("%v %v", err, r.Compte())
	}
	b.hc.Projets[cleAPIInfra] = nil // check supprimé à la main
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	apres := webhookDe(b, "ping-db-keycloak-primary")
	if apres == "" || apres == avant || !strings.HasPrefix(apres, "https://ping.example.test/ping/") {
		t.Errorf("webhook non mis à jour : %q → %q", avant, apres)
	}
}

func canauxDesChecks(b *banc) map[string]string {
	m := map[string]string{}
	for _, cle := range []string{cleAPIInfra, cleAPIMedia} {
		for _, c := range b.hc.Checks(cle) {
			m[c.Slug] = c.Channels
		}
	}
	return m
}

// Clé « canaux » absente : canaux d'un check existant inchangés ; liste vide explicite : canaux retirés ; avertissement sans canal.
func TestCanauxAbsentsOuVides(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	avant := canauxDesChecks(b)
	for slug, c := range avant {
		if c == "" {
			t.Fatalf("%s : le banc doit rattacher un canal (%v)", slug, avant)
		}
	}
	for i := range b.plan.Jobs {
		b.plan.Jobs[i].Canaux, b.plan.Jobs[i].CanauxDefinis = nil, false
	}
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%s", err, r.Texte())
	}
	if apres := canauxDesChecks(b); fmt.Sprint(apres) != fmt.Sprint(avant) {
		t.Errorf("clé absente : canaux modifiés %v → %v", avant, apres)
	}
	if !strings.Contains(r.Texte(), "sans canal d'alerte : les échecs ne seront pas notifiés") {
		t.Errorf("avertissement absent : %s", r.Texte())
	}
	// liste vide explicite : retirés
	for i := range b.plan.Jobs {
		b.plan.Jobs[i].CanauxDefinis = true
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	for slug, c := range canauxDesChecks(b) {
		if c != "" {
			t.Errorf("%s : canaux non retirés (%q)", slug, c)
		}
	}
}

func TestNouveauCheckSansCanal(t *testing.T) {
	b := nouveauBanc(t)
	for i := range b.plan.Jobs {
		b.plan.Jobs[i].Canaux, b.plan.Jobs[i].CanauxDefinis = nil, false
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	if len(canauxDesChecks(b)) == 0 {
		t.Error("aucun check créé")
	}
}

// Healthchecks reçoit le cron d'origine avec tz du fuseau (natif, suit l'heure d'été) ; Databasus reçoit le cron converti en UTC.
func TestPlanningParisUTCEtHealthchecks(t *testing.T) {
	b := nouveauBanc(t)
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Cle == "keycloak-primary" {
			b.plan.Jobs[i].CronLocal, b.plan.Jobs[i].Cron, b.plan.Jobs[i].Fuseau = "0 2 * * *", "0 1 * * *", "Europe/Paris"
		}
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	trouve := false
	for _, c := range b.hc.Checks(cleAPIInfra) {
		if c.Slug == "db-keycloak-primary" {
			trouve = true
			if c.Schedule != "0 2 * * *" || c.Tz != "Europe/Paris" {
				t.Errorf("check : %q %q", c.Schedule, c.Tz)
			}
		}
	}
	if !trouve {
		t.Fatal("check absent")
	}
	for _, base := range b.db.Bases {
		if base["name"] == "Keycloak : primaire" {
			cfg := b.db.Configs[base["id"].(string)]
			if c := cfg["settings"].(map[string]any)["schedule"].(map[string]any)["cronExpression"]; c != "0 1 * * *" {
				t.Errorf("cron Databasus (UTC) : %v", c)
			}
			if cfg["encryption"] != "ENCRYPTED" {
				t.Errorf("chiffrement : %v", cfg["encryption"])
			}
		}
	}
}

// Un délai global dépassé est écrit dans les journaux de la gateway (⏱️, opération, phase) ; le rapport ne reçoit qu'un résumé court.
func TestDelaiJournaliseEtReponseReduite(t *testing.T) {
	b := nouveauBanc(t)
	var logs bytes.Buffer
	ctx, cancel := context.WithTimeout(context.Background(), time.Nanosecond)
	defer cancel()
	time.Sleep(2 * time.Millisecond)
	_, err := Synchroniser(ctx, b.plan, b.dep, Options{DryRun: true, Op: "op42", Log: slog.New(slog.NewJSONHandler(&logs, nil)),
		Env: func(k string) (string, bool) { v, ok := b.env[k]; return v, ok }})
	if err == nil {
		t.Fatal("erreur attendue")
	}
	l := logs.String()
	for _, w := range []string{"⏱️", "op42", "delai_depasse", "connexion à Databasus"} {
		if !strings.Contains(l, w) {
			t.Errorf("journaux sans %q : %s", w, l)
		}
	}
	if r := diag.Reduit(err, "op42"); !strings.Contains(r, "voir les logs de la gateway (opération op42)") || strings.Contains(r, "127.0.0.1") {
		t.Errorf("réponse : %q", r)
	}
}

// Trois projets Healthchecks (une clé d'API par namespace) : chaque job atterrit dans le projet de son namespace, jamais ailleurs.
func TestChecksRepartisParProjet(t *testing.T) {
	b := nouveauBanc(t)
	const cleTiers = "cle-api-tiers-0000000000000000"
	b.env["HC_API_KEY_TIERS"] = cleTiers
	b.plan.Namespaces = append(b.plan.Namespaces, sauvegardes.NamespacePlan{Cle: "tiers", Nom: "Tiers", ProjetHCID: "aaaaaaaa-0000-4000-8000-000000000003"})
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Cle == "riftbound-mongodb" {
			b.plan.Jobs[i].Namespace = "tiers"
		}
	}
	b.hc = fakehc.New(cleAPIInfra, cleAPIMedia, cleTiers)
	shc := httptest.NewServer(b.hc)
	t.Cleanup(shc.Close)
	b.dep.HC = func(cle string) *healthchecks.Client { return healthchecks.New(shc.URL, cle) }
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	attendu := map[string]string{} // slug → clé du projet
	cles := map[string]string{"infra": cleAPIInfra, "media": cleAPIMedia, "tiers": cleTiers}
	for _, j := range b.plan.Jobs {
		attendu[j.Slug] = cles[j.Namespace]
	}
	for slug, cle := range attendu {
		for k, c := range cles {
			_ = k
			trouve := false
			for _, ck := range b.hc.Checks(c) {
				if ck.Slug == slug {
					trouve = true
				}
			}
			if trouve != (c == cle) {
				t.Errorf("check %s : présent=%v dans le projet de clé %s, attendu dans %s seulement", slug, trouve, k, cle)
			}
		}
	}
	// le rapport donne namespace et projet attendu de chaque check, et les jobs de chaque projet
	for _, e := range r.Elements {
		if e.Type == "check" && e.Cle == "db-riftbound" && (e.Namespace != "tiers" || e.ProjetID != "aaaaaaaa-0000-4000-8000-000000000003") {
			t.Errorf("élément : %+v", e)
		}
	}
	vu := false
	for _, p := range r.Projets {
		if p.Namespace == "tiers" {
			vu = len(p.Jobs) == 1 && p.Jobs[0] == "riftbound-mongodb"
		}
	}
	if !vu {
		t.Errorf("projets : %+v", r.Projets)
	}
	// une clé de namespace ne touche jamais un check d'un autre namespace : un check « mal rangé » (slug d'un job du namespace tiers
	// créé à la main dans le projet infra) est signalé, jamais modifié ni supprimé
	b.hc.Projets[cleAPIInfra] = append(b.hc.Projets[cleAPIInfra], &fakehc.Check{UUID: "x", Slug: "db-riftbound", Name: "x", Tags: healthchecks.TagGere})
	r, err = b.lancer(false, true)
	if err != nil {
		t.Fatal(err)
	}
	signale := false
	for _, a := range r.Avertir {
		if strings.Contains(a, "mal rangé") {
			signale = true
		}
	}
	if !signale {
		t.Errorf("avertissement « mal rangé » absent : %v", r.Avertir)
	}
	for _, e := range r.Elements {
		if e.Type == "check" && e.Cle == "db-riftbound" && e.Namespace == "infra" && e.Action == Supprime {
			t.Errorf("check mal rangé supprimé automatiquement")
		}
	}
}

func TestMemeCleApiPourDeuxNamespacesRefusee(t *testing.T) {
	b := nouveauBanc(t)
	b.env["HC_API_KEY_MEDIA"] = b.env["HC_API_KEY_INFRA"]
	_, err := b.lancer(false, false)
	if err == nil || !strings.Contains(err.Error(), "même clé") || strings.Contains(err.Error(), cleAPIInfra) {
		t.Fatalf("%v", err)
	}
	if len(b.ecritures()) != 0 {
		t.Error("écriture malgré la clé dupliquée")
	}
}

// clientParType : répond 404 « Application not found » pour les types absents de sa table.
type clientParType struct {
	existe map[string]bool // type → l'uuid existe sous ce type
	appel  []string
}

func (c *clientParType) Hote() string { return "coolify.exemple.test" }
func (c *clientParType) LireVariable(_ context.Context, typ, uuid, nom string) (string, bool, error) {
	c.appel = append(c.appel, typ)
	if !c.existe[typ] {
		return "", false, &coolify.ErreurHTTP{Code: 404, Op: "lecture variable", Methode: "GET", Chemin: "/api/v1/" + typ + "s/" + uuid + "/envs", Message: "Application not found."}
	}
	return "mdp-reel", true, nil
}

func TestRessourceCoolifyInstanceEtRepli404(t *testing.T) {
	var logs bytes.Buffer
	lg := slog.New(slog.NewJSONHandler(&logs, nil))
	r := config.RessourceCoolify{Serveur: "project", Equipe: "INFRA", UUID: "uuid-kc-1234", Type: "application", Variables: []string{"KEYCLOAK_DB_PASSWORD"}}
	cfg := &config.Sauvegardes{Ressources: map[string]config.RessourceCoolify{"kc": r}}
	lien := sauvegardes.RessourceLien{Stack: "project/keycloak/database", Serveur: "project", Type: "application", UUID: "uuid-kc-1234"}
	ctx := context.Background()

	// l'instance désignée par « coolify » est utilisée, pas celle du serveur
	infra, projet := &clientParType{existe: map[string]bool{"application": true}}, &clientParType{}
	l := &lecteurAlias{cfg: cfg, log: lg, op: "op1", clients: map[string]LecteurCoolify{"INFRA": infra, "PROJECT": projet}}
	v, err := l.Lire(ctx, []sauvegardes.RessourceLien{lien}, []string{"KEYCLOAK_DB_PASSWORD"})
	if err != nil || v.Valeur != "mdp-reel" || len(projet.appel) != 0 {
		t.Fatalf("%+v %v projet=%v", v, err, projet.appel)
	}
	// 404 en application, la ressource existe en service : repli et avertissement dans les journaux
	infra.existe = map[string]bool{"service": true}
	if v, err = l.Lire(ctx, []sauvegardes.RessourceLien{lien}, []string{"KEYCLOAK_DB_PASSWORD"}); err != nil || v.Valeur != "mdp-reel" || !strings.Contains(logs.String(), "type_reel") {
		t.Fatalf("repli : %+v %v %s", v, err, logs.String())
	}
	// 404 partout : erreur journalisée avec instance et hôte, réponse réduite mais actionnable, jamais de jeton
	logs.Reset()
	infra.existe = nil
	_, err = l.Lire(ctx, []sauvegardes.RessourceLien{lien}, []string{"KEYCLOAK_DB_PASSWORD"})
	if err == nil {
		t.Fatal("erreur attendue")
	}
	for _, w := range []string{"❌", "INFRA", "coolify.exemple.test", "uuid inconnu de cette équipe Coolify", "op1", "Application not found."} {
		if !strings.Contains(logs.String(), w) {
			t.Errorf("journaux sans %q : %s", w, logs.String())
		}
	}
	if red := diag.Reduit(err, "op1"); !strings.Contains(red, "équipe INFRA") || strings.Contains(red, "/api/v1") || strings.Contains(red, "Application not found") {
		t.Errorf("réponse : %q", red)
	}
}

// Style path (défaut) : le corps envoyé à Databasus a isVirtualHostedStyle=false, et un stockage existant en virtual-hosted est corrigé,
// de façon idempotente.
func TestStockageStylePathCorrigeUnExistant(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil { // le plan de test déclare path_style: false → virtual-hosted
		t.Fatal(err)
	}
	virtuel := func() []any {
		var v []any
		for _, s := range b.db.Stockages {
			v = append(v, s["settings"].(map[string]any)["isVirtualHostedStyle"])
		}
		return v
	}
	for _, v := range virtuel() {
		if v != true {
			t.Fatalf("départ : virtual-hosted attendu : %v", virtuel())
		}
	}
	for i := range b.plan.Stockages {
		b.plan.Stockages[i].PathStyle = true
	}
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	maj := 0
	for _, e := range r.Elements {
		if e.Type == "stockage" && e.Action == MisAJour && strings.Contains(e.Detail, "virtual-hosted") {
			maj++
		}
	}
	if maj == 0 {
		t.Errorf("le stockage existant aurait dû être corrigé : %+v", r.Elements)
	}
	for _, v := range virtuel() {
		if v != false {
			t.Errorf("isVirtualHostedStyle doit valoir false : %v", virtuel())
		}
	}
	r, err = b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range r.Elements {
		if e.Type == "stockage" && e.Action != Inchange {
			t.Errorf("deuxième passe non idempotente : %+v", e)
		}
	}
}

// MongoDB : l'utilisateur racine (MONGO_INITDB_ROOT_*) s'authentifie dans « admin » ; auth_database permet de le changer ; un échec
// d'authentification est diagnostiqué dans les journaux (sans secret) et expliqué dans le message court.
func TestMongoAuthDatabase(t *testing.T) {
	authDe := func(b *banc) string {
		for _, x := range b.db.Bases {
			if x["type"] == "MONGODB" || x["name"] == "Riftbound : MongoDB" {
				if s, ok := x["settings"].(map[string]any); ok {
					if a, ok := s["authDatabase"].(string); ok {
						return a
					}
				}
				if a, ok := x["mongodb"].(map[string]any); ok {
					if v, ok := a["authDatabase"].(string); ok {
						return v
					}
				}
			}
		}
		return "(introuvable)"
	}
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	if a := authDe(b); a != "admin" {
		t.Errorf("authSource par défaut : %q", a)
	}
	// valeur explicite du plan : transmise telle quelle
	b = nouveauBanc(t)
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Type == "mongodb" {
			b.plan.Jobs[i].AuthDatabase = "riftbound"
		}
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	if a := authDe(b); a != "riftbound" {
		t.Errorf("auth_database explicite : %q", a)
	}
}

func TestAnnoterAuthMongo(t *testing.T) {
	var journal bytes.Buffer
	s := &synchro{o: Options{Log: slog.New(slog.NewJSONHandler(&journal, nil)), Op: "op1"}}
	j := sauvegardes.JobPlan{Cle: "riftbound-mongodb", Type: "mongodb", Hote: "100.64.0.5", Port: 5442}
	err := s.annoterAuth(j, "root-secret-user", errors.New(`databasus : HTTP 400 : (AuthenticationFailed) Authentication failed.`))
	msg := diag.Reduit(err, "op1")
	if !strings.Contains(msg, "base d'authentification") || !strings.Contains(msg, "admin") {
		t.Errorf("message court : %s", msg)
	}
	if strings.Contains(journal.String(), "root-secret-user") || !strings.Contains(journal.String(), "auth_source") || !strings.Contains(journal.String(), "r… (16 caractères)") {
		t.Errorf("journal : %s", journal.String())
	}
	// autre erreur ou autre moteur : inchangée
	autre := errors.New("databasus : HTTP 500")
	if s.annoterAuth(j, "u", autre) != autre || s.annoterAuth(sauvegardes.JobPlan{Type: "postgres"}, "u", errors.New("AuthenticationFailed")) == nil {
		t.Error("annotation à tort")
	}
}

func TestCompteExistantEtReplique(t *testing.T) {
	// utiliser_existant : aucun compte limité créé, la base est enregistrée avec les identifiants lus
	b := nouveauBanc(t)
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Cle == "immich" {
			b.plan.Jobs[i].CompteLectureSeule = "utiliser_existant"
		}
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	// les autres jobs (creer) créent un compte, immich non : un compte de moins que de bases
	if b.db.ComptesCrees != len(b.db.Bases)-1 {
		t.Errorf("comptes créés %d pour %d bases (immich ne doit pas en créer)", b.db.ComptesCrees, len(b.db.Bases))
	}
	// erreur 25006 : message guidé
	s := &synchro{o: Options{Log: slog.New(slog.NewJSONHandler(io.Discard, nil)), Op: "op2"}}
	err := s.annoterAuth(sauvegardes.JobPlan{Cle: "keycloak-secondary", Type: "postgres"}, "u",
		errors.New("databasus : HTTP 400 database_connection_failed : failed to create user: ERROR: cannot execute CREATE ROLE in a read-only transaction (SQLSTATE 25006)"))
	if m := diag.Reduit(err, "op2"); !strings.Contains(m, "compte_lecture_seule: utiliser_existant") || !strings.Contains(m, "réplique") {
		t.Errorf("message : %s", m)
	}
}

// Canal identifié par son id (intégration e-mail créée à la main) : id prioritaire, vérifié dans CE projet, rattaché sans jamais « * ».
func TestCanalParID(t *testing.T) {
	const id = "5dff4735-f074-4b4d-857e-acf758def289"
	pose := func(b *banc, canal sauvegardes.CanalAlerte) {
		for i := range b.plan.Jobs {
			if b.plan.Jobs[i].Namespace == "infra" {
				b.plan.Jobs[i].Canaux = []sauvegardes.CanalAlerte{canal}
				b.plan.Jobs[i].CanauxDefinis = true
			}
		}
	}
	b := nouveauBanc(t)
	b.hc.Canaux[cleAPIInfra] = append(b.hc.Canaux[cleAPIInfra], fakehc.Canal{ID: id, Name: "Courriel perso", Kind: "email"})
	pose(b, sauvegardes.CanalAlerte{ID: id, Type: "email"}) // sans nom
	// simulation : « rattacherait le canal »
	r, err := b.lancer(true, false)
	if err != nil || !strings.Contains(r.Texte(), "rattacherait le canal (5dff4735…)") {
		t.Fatalf("simulation : %v\n%s", err, r.Texte())
	}
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	for _, c := range b.hc.Checks(cleAPIInfra) {
		if c.Channels != id || strings.Contains(c.Channels, "*") {
			t.Errorf("canal rattaché : %q", c.Channels)
		}
	}
	// idempotence : rien à modifier, aucun texte ne révèle d'adresse
	r, err = b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	for _, e := range r.Elements {
		if e.Type == "check" && e.Namespace == "infra" && e.Action != Inchange {
			t.Errorf("deuxième passe : %+v", e)
		}
	}
	// id absent du projet, type différent
	for nom, c := range map[string]sauvegardes.CanalAlerte{
		"id absent":      {ID: "99999999-0000-4000-8000-000000000009", Type: "email"},
		"type différent": {ID: id, Type: "slack"},
	} {
		b2 := nouveauBanc(t)
		b2.hc.Canaux[cleAPIInfra] = append(b2.hc.Canaux[cleAPIInfra], fakehc.Canal{ID: id, Name: "x", Kind: "email"})
		pose(b2, c)
		r, err := b2.lancer(false, false)
		attendu := "introuvable dans le projet"
		if nom == "type différent" {
			attendu = "type \"email\""
		}
		if err == nil || !strings.Contains(r.Texte(), attendu) {
			t.Errorf("%s : %v\n%s", nom, err, r.Texte())
		}
		if len(b2.hc.Checks(cleAPIInfra)) != 0 {
			t.Errorf("%s : aucun check sans alerte", nom)
		}
	}
}

func TestCaracteresSpeciauxEtVariablePartagee(t *testing.T) {
	if caracteresSpeciaux("Abc123") || !caracteresSpeciaux("Abc1/2+x") || !caracteresSpeciaux("a b") {
		t.Error("détection des caractères spéciaux")
	}
	if !variablePartagee("{{team.X}}") || !variablePartagee(" {{ project.MDP }} ") || variablePartagee("mdp{simple}") {
		t.Error("détection des variables partagées")
	}
}

// « Connexion directe » MongoDB : désactivée par défaut (comme la configuration saisie à la main qui fonctionne), activable par job.
func TestMongoConnexionDirecteParDefaut(t *testing.T) {
	j := sauvegardes.JobPlan{Cle: "m", Type: "mongodb", Hote: "100.64.0.5", Port: 5442}
	if r := reglagesBase(j, "riftbound", "admin", "x"); r.IsDirectConnection || r.AuthDatabase != "admin" {
		t.Errorf("défaut : %+v", r)
	}
	j.ConnexionDirecte = true
	if r := reglagesBase(j, "riftbound", "admin", "x"); !r.IsDirectConnection {
		t.Errorf("connexion_directe: true ignoré : %+v", r)
	}
}

// Les checks des crons applicatifs (tag cloud-infra-crons) ne sont jamais des orphelins des sauvegardes, même s'ils portent aussi
// leur marque, et un job de sauvegarde ne les écrase jamais.
func TestSauvegardesIgnoreLesChecksDesCrons(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	hc := b.dep.HC(cleAPIInfra)
	ctx := context.Background()
	hc.Upsert(ctx, healthchecks.Spec{Name: "cron", Slug: "batch-prices", Tags: "cloud-infra-crons cron-source:batch", Schedule: "0 6 * * *", Tz: "UTC", GraceSec: 600})
	hc.Upsert(ctx, healthchecks.Spec{Name: "double marque", Slug: "batch-double", Tags: healthchecks.TagGere + " cloud-infra-crons", Schedule: "0 6 * * *", Tz: "UTC", GraceSec: 600})
	n := len(b.hc.Checks(cleAPIInfra))
	r, err := b.lancer(false, true)
	if err != nil {
		t.Fatal(err)
	}
	if len(b.hc.Checks(cleAPIInfra)) != n || actions(r, "check")[Orphelin] != 0 || actions(r, "check")[Supprime] != 0 {
		t.Errorf("les checks des crons doivent survivre à la purge des sauvegardes : %v", r.Elements)
	}
	// collision de slug : le job de sauvegarde refuse d'écraser un check de cron
	for i := range b.plan.Jobs {
		if b.plan.Jobs[i].Namespace == "infra" {
			b.plan.Jobs[i].Slug = "batch-prices"
			break
		}
	}
	r, err = b.lancer(false, false)
	if err == nil || actions(r, "check")[Echec] == 0 {
		t.Errorf("collision attendue en échec : %v %v", err, r.Elements)
	}
	if ck, _ := hc.Lire(ctx, "batch-prices"); ck == nil || ck.Name != "cron" {
		t.Errorf("le check du cron ne doit pas être modifié : %+v", ck)
	}
}
