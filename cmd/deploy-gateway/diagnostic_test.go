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
