package main

import (
	"bytes"
	"context"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakecoolify"
)

func ressourceTest(t *testing.T) config.Ressource {
	cfg, err := config.Parse([]byte(`
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  riftbound-api:
    serveur: project
    uuid: "appuuid12345"
    depots: [a/b]
    environnements: [production]
    variable: { nom: TAG, valeur: '^[0-9.]+$' }
`))
	if err != nil {
		t.Fatal(err)
	}
	return cfg.Ressources["riftbound-api"]
}

func TestDiagnostic(t *testing.T) {
	f := fakecoolify.New("secret-tok")
	defer f.Close()
	f.Envs["appuuid12345"] = []fakecoolify.Env{{Key: "TAG", Value: "1.0"}}
	f.FixerSante("appuuid12345", "running:healthy")
	res := ressourceTest(t)
	run := func(c *coolify.Client) (bool, string) {
		var b bytes.Buffer
		ok := diagnostiquer(context.Background(), &b, "riftbound-api", res, c)
		return ok, b.String()
	}

	ok, out := run(coolify.New(f.URL, "secret-tok"))
	if !ok || !strings.Contains(out, "variable TAG présente") || !strings.Contains(out, "lecture OK") {
		t.Fatalf("nominal: %v\n%s", ok, out)
	}
	// URL avec /api et slash final tolérés
	if ok, out = run(coolify.New(f.URL+"/api/", "secret-tok")); !ok {
		t.Fatalf("/api toléré: %s", out)
	}
	// route des variables inadaptée : l'application existe, la route échoue
	c := coolify.New(f.URL, "secret-tok")
	c.CheminEnv = "/api/v1/autre/{uuid}/envs"
	ok, out = run(c)
	if ok || !strings.Contains(out, "HTTP 404") || !strings.Contains(out, "DEPLOY_COOLIFY_ENVS_PATH") || !strings.Contains(out, "/api/v1/autre/appuuid12345/envs") {
		t.Fatalf("route: %v\n%s", ok, out)
	}
	// jeton refusé
	ok, out = run(coolify.New(f.URL, "mauvais"))
	if ok || !strings.Contains(out, "HTTP 401") || !strings.Contains(out, "jeton Coolify refusé") {
		t.Fatalf("jeton: %v\n%s", ok, out)
	}
	for _, o := range []string{out, "secret-tok", "mauvais"} {
		if o != out && strings.Contains(out, o) {
			t.Fatalf("jeton affiché: %s", out)
		}
	}
	// Coolify en panne
	f.SetPanne(true)
	if ok, out = run(coolify.New(f.URL, "secret-tok")); ok || !strings.Contains(out, "COOLIFY_<NOM>_URL") {
		t.Fatalf("panne: %s", out)
	}
	if strings.Contains(out, "secret-tok") {
		t.Fatal("jeton affiché")
	}
}

func TestDiagnosticUsage(t *testing.T) {
	if err := cmdDiagnostic(nil); err == nil {
		t.Fatal("alias requis")
	}
}

type diagFaux struct{ existe map[string]string } // type → valeur ("" = absente de la table)

func (d diagFaux) LireVariable(_ context.Context, typ, uuid, nom string) (string, bool, error) {
	v, ok := d.existe[typ]
	if !ok {
		return "", false, &coolify.ErreurHTTP{Code: 404, Op: "lecture variable", Methode: "GET", Chemin: "/api/v1/" + typ + "s/" + uuid + "/envs", Message: "Application not found."}
	}
	return v, v != "-absente-", nil
}

func TestDiagnosticSauvegardes(t *testing.T) {
	res := map[string]config.RessourceCoolify{
		"ok":      {Serveur: "data2", UUID: "u-ok-1111", Type: "application", Variables: []string{"A"}},
		"service": {Serveur: "data2", UUID: "u-svc-222", Type: "application", Variables: []string{"A"}},
		"masque":  {Serveur: "data2", UUID: "u-msq-333", Type: "application", Variables: []string{"A"}},
		"perdu":   {Serveur: "project", Coolify: "INFRA", UUID: "u-prd-444", Type: "application", Variables: []string{"A"}},
	}
	clients := map[string]lecteurDiag{"data2": diagFaux{map[string]string{"application": "secret-xyz"}}, "coolify:INFRA": diagFaux{}}
	// « service » et « masque » partagent le client data2 : on les distingue par client dédié via la clé d'instance
	res["service"] = config.RessourceCoolify{Serveur: "svc", UUID: "u-svc-222", Type: "application", Variables: []string{"A"}}
	res["masque"] = config.RessourceCoolify{Serveur: "msq", UUID: "u-msq-333", Type: "application", Variables: []string{"A"}}
	clients["svc"] = diagFaux{map[string]string{"service": "secret-xyz"}}
	clients["msq"] = diagFaux{map[string]string{"application": "********"}}
	var b strings.Builder
	if diagnostiquerSauvegardes(context.Background(), &b, res, clients, map[string]string{"coolify:INFRA": "infra.exemple.test"}) {
		t.Error("problèmes attendus")
	}
	s := b.String()
	for _, w := range []string{"✅ application : variable A lisible", "répond comme service", "masquée", "ni application ni service", "instance coolify:INFRA (infra.exemple.test)"} {
		if !strings.Contains(s, w) {
			t.Errorf("%q absent :\n%s", w, s)
		}
	}
	if strings.Contains(s, "secret-xyz") || strings.Contains(s, "********") {
		t.Errorf("valeur affichée :\n%s", s)
	}
}
