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
		if !strings.HasPrefix(a, "GET /api/v1/") && !strings.HasPrefix(a, "POST /api/v1/deploy") && !strings.HasPrefix(a, "PATCH /api/v1/applications/app1/envs") && !strings.HasPrefix(a, "POST /api/v1/applications/app1/envs") {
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

func TestNormaliserBase(t *testing.T) {
	for in, want := range map[string]string{
		"https://c.example.org":         "https://c.example.org",
		"https://c.example.org/":        "https://c.example.org",
		"https://c.example.org/api":     "https://c.example.org",
		"https://c.example.org/api/":    "https://c.example.org",
		"https://c.example.org/api/v1/": "https://c.example.org",
		" http://127.0.0.1:8000 ":       "http://127.0.0.1:8000",
		"https://c.example.org/coolify": "https://c.example.org/coolify",
	} {
		if got := NormaliserBase(in); got != want {
			t.Errorf("%q: %q, attendu %q", in, got, want)
		}
	}
}

func TestErreurIndiqueMethodeEtChemin(t *testing.T) {
	f := fakecoolify.New("tok")
	defer f.Close()
	c := New(f.URL, "tok")
	c.CheminEnv = "/api/v1/inconnu/{uuid}/envs"
	_, _, err := c.GetEnv(context.Background(), "u1", "X")
	var h *ErreurHTTP
	if !errors.As(err, &h) || h.Code != 404 || h.Methode != "GET" || h.Chemin != "/api/v1/inconnu/u1/envs" {
		t.Fatalf("%v", err)
	}
	if !strings.Contains(h.Resume(), "GET /api/v1/inconnu/u1/envs") || !strings.Contains(h.Resume(), "uuid d'application inconnu") {
		t.Fatal(h.Resume())
	}
	// la query du déclenchement n'apparaît pas dans le chemin
	f.SetPanne(true)
	_, err = c.Deploy(context.Background(), "u1")
	if !errors.Is(err, ErrIndisponible) || strings.Contains(err.Error(), "?") || strings.Contains(err.Error(), "tok") {
		t.Fatalf("%v", err)
	}
}

// Cas exact de production : COOLIFY_PROJECT_URL se termine par « / » (https://coolify.silvain.eu/).
// Un « // » devant /api provoquerait un 404 ; la base doit être normalisée.
func TestBaseAvecSlashFinal(t *testing.T) {
	f := fakecoolify.New("tok")
	defer f.Close()
	f.Envs["fsfcujhwaa4xxpm1giyyioir"] = []fakecoolify.Env{{Key: "TAG", Value: "1.0"}}
	for _, base := range []string{f.URL + "/", f.URL + "//", f.URL + "/api", f.URL + "/api/v1/"} {
		c := New(base, "tok")
		if v, ok, err := c.GetEnv(context.Background(), "fsfcujhwaa4xxpm1giyyioir", "TAG"); err != nil || !ok || v != "1.0" {
			t.Errorf("%q: %q %v %v", base, v, ok, err)
		}
	}
}

func TestDeployRepliGET(t *testing.T) {
	f := fakecoolify.New("tok")
	defer f.Close()
	c := New(f.URL, "tok")
	if d, err := c.Deploy(context.Background(), "app1"); err != nil || d == "" {
		t.Fatalf("POST: %v", err)
	}
	f.SetGETSeulement(true)
	if d, err := c.Deploy(context.Background(), "app1"); err != nil || d == "" {
		t.Fatalf("repli GET: %v", err)
	}
	var posts, gets int
	for _, a := range f.Appels {
		if strings.HasPrefix(a, "POST /api/v1/deploy") {
			posts++
		}
		if strings.HasPrefix(a, "GET /api/v1/deploy") {
			gets++
		}
	}
	if posts != 2 || gets != 1 {
		t.Fatalf("posts=%d gets=%d %v", posts, gets, f.Appels)
	}
}
