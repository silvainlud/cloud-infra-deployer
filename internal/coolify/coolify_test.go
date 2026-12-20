package coolify

import (
	"context"
	"errors"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/fakecoolify"
)

func TestContratCoolify(t *testing.T) {
	f := fakecoolify.New("tok")
	defer f.Close()
	c := New(f.URL+"/", "tok")
	ctx := context.Background()
	const app = "app1"

	if _, ok, err := c.GetEnv(ctx, app, "X"); err != nil || ok {
		t.Fatalf("variable absente: %v %v", ok, err)
	}
	if err := c.SetEnv(ctx, app, "X", "1", false); err != nil {
		t.Fatal(err)
	}
	if err := c.SetEnv(ctx, app, "X", "2", true); err != nil {
		t.Fatal(err)
	}
	if v, ok, _ := c.GetEnv(ctx, app, "X"); !ok || v != "2" {
		t.Fatalf("%q %v", v, ok)
	}
	d, err := c.Deploy(ctx, app)
	if err != nil || d != "dep0001" {
		t.Fatalf("%q %v", d, err)
	}
	f.Fixer(d, "finished")
	f.FixerSante(app, "running:healthy")
	if e, err := c.Deploiement(ctx, d); err != nil || e.Statut != "finished" || e.Commit == "" {
		t.Fatalf("%+v %v", e, err)
	}
	if s, _ := c.Sante(ctx, app); s != "running:healthy" {
		t.Fatal(s)
	}
	// seules les routes prévues sont appelées
	for _, a := range f.Appels {
		if !strings.HasPrefix(a, "GET /api/v1/") && !strings.HasPrefix(a, "PATCH /api/v1/applications/app1/envs") && !strings.HasPrefix(a, "POST /api/v1/applications/app1/envs") {
			t.Errorf("appel inattendu: %s", a)
		}
	}
}

func TestErreurs(t *testing.T) {
	f := fakecoolify.New("tok")
	defer f.Close()
	if _, _, err := New(f.URL, "mauvais").GetEnv(context.Background(), "a", "X"); err == nil || errors.Is(err, ErrIndisponible) {
		t.Fatalf("401 doit être une erreur non-5xx: %v", err)
	}
	f.SetPanne(true)
	_, _, err := New(f.URL, "tok").GetEnv(context.Background(), "a", "X")
	if !errors.Is(err, ErrIndisponible) {
		t.Fatalf("5xx: %v", err)
	}
	if strings.Contains(err.Error(), "tok") {
		t.Fatal("jeton dans l'erreur")
	}
	if _, err := New("http://127.0.0.1:1", "tok").Deploy(context.Background(), "a"); !errors.Is(err, ErrIndisponible) {
		t.Fatalf("réseau: %v", err)
	}
}
