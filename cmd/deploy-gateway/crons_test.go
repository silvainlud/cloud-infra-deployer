package main

import (
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const cronsYAML = `
version: 1
ressource: riftbound-batch
defauts: { fuseau: UTC, grace: 2h }
destinations:
  spring: { fichier: src/main/resources/application.properties, format: properties, valeur: uuid }
  env: { fichier: .env.prod, format: dotenv }
crons:
  prices:
    nom: Prix
    cron: "0 6 * * *"
    chemins: { spring: app.job.prices.healthcheck-uuid, env: HC_PRICES }
  news:
    nom: Actualités
    periode: 1h
    chemins: { spring: app.job.news.healthcheck-uuid }
  sans-fichier:
    nom: Sans fichier
    periode: 2h
`

func depotCrons(t *testing.T) string {
	r := t.TempDir()
	os.MkdirAll(filepath.Join(r, ".cloud-infra"), 0o755)
	os.MkdirAll(filepath.Join(r, "src/main/resources"), 0o755)
	os.WriteFile(filepath.Join(r, ".cloud-infra/crons.yaml"), []byte(cronsYAML), 0o644)
	os.WriteFile(filepath.Join(r, "src/main/resources/application.properties"), []byte("app.job.prices.healthcheck-uuid=${P:}\nautre=1\n"), 0o644)
	os.WriteFile(filepath.Join(r, ".env.prod"), []byte("A=1\n"), 0o644)
	return r
}

func TestValiderCrons(t *testing.T) {
	r := depotCrons(t)
	plan := filepath.Join(t.TempDir(), "plan.json")
	if err := cmdValiderCrons([]string{".cloud-infra/crons.yaml", "--racine", r, "--ressource", "riftbound-batch", "--plan", plan}); err != nil {
		t.Fatal(err)
	}
	b, _ := os.ReadFile(plan)
	var p map[string]any
	if json.Unmarshal(b, &p) != nil || p["ressource"] != "riftbound-batch" || len(p["crons"].([]any)) != 3 || p["sha256"] == "" {
		t.Errorf("plan : %s", b)
	}
	if strings.Contains(string(b), "application.properties") || strings.Contains(string(b), "HC_PRICES") {
		t.Error("le plan ne doit contenir aucune destination")
	}
	if err := cmdValiderCrons([]string{".cloud-infra/crons.yaml", "--racine", r, "--ressource", "autre"}); err == nil {
		t.Error("ressource différente : refus attendu")
	}
	if err := cmdValiderCrons([]string{"../crons.yaml", "--racine", r}); err == nil {
		t.Error("chemin hors du dépôt : refus attendu")
	}
	os.Remove(filepath.Join(r, ".env.prod"))
	if err := cmdValiderCrons([]string{".cloud-infra/crons.yaml", "--racine", r}); err == nil {
		t.Error("fichier de destination absent : refus attendu")
	}
}

func reponseTest(t *testing.T, etat string, dry bool) string {
	rep := map[string]any{"etat": etat, "dry_run": dry, "rapport": map[string]any{"elements": []map[string]any{
		{"type": "cron", "cle": "prices", "etat": "cree", "url_ping": "https://ping.example/ping/05712bf6-23b8-4713-ac4d-ff3aec11f734"},
		{"type": "cron", "cle": "news", "etat": "cree", "url_ping": "https://ping.example/ping/6a720d1f-8921-4207-a2d3-dc9416b71552"},
		{"type": "cron", "cle": "sans-fichier", "etat": "cree", "url_ping": "https://ping.example/ping/11111111-2222-4333-8444-555555555555"},
		{"type": "check", "cle": "ancien", "etat": "supprime"},
	}}}
	b, _ := json.Marshal(rep)
	f := filepath.Join(t.TempDir(), "rep.json")
	os.WriteFile(f, b, 0o600)
	return f
}

func TestEcrireCrons(t *testing.T) {
	r := depotCrons(t)
	sortie := filepath.Join(t.TempDir(), "sortie.json")
	args := []string{".cloud-infra/crons.yaml", "--racine", r, "--reponse", reponseTest(t, "reussi", false), "--sortie", sortie}
	if err := cmdEcrireCrons(args); err != nil {
		t.Fatal(err)
	}
	props, _ := os.ReadFile(filepath.Join(r, "src/main/resources/application.properties"))
	if string(props) != "app.job.prices.healthcheck-uuid=${P:05712bf6-23b8-4713-ac4d-ff3aec11f734}\nautre=1\napp.job.news.healthcheck-uuid=6a720d1f-8921-4207-a2d3-dc9416b71552\n" {
		t.Errorf("properties (valeur uuid) : %q", props)
	}
	env, _ := os.ReadFile(filepath.Join(r, ".env.prod"))
	if string(env) != "A=1\nHC_PRICES=https://ping.example/ping/05712bf6-23b8-4713-ac4d-ff3aec11f734\n" {
		t.Errorf("dotenv (valeur url) : %q", env)
	}
	var s sortieEcriture
	b, _ := os.ReadFile(sortie)
	json.Unmarshal(b, &s)
	if !s.Modifie || len(s.Fichiers) != 2 || len(s.Modifies) != 2 {
		t.Errorf("sortie : %s", b)
	}
	if strings.Contains(string(b), "05712bf6") {
		t.Error("la sortie ne doit contenir aucune valeur")
	}
	// idempotent
	if err := cmdEcrireCrons(args); err != nil {
		t.Fatal(err)
	}
	b, _ = os.ReadFile(sortie)
	json.Unmarshal(b, &s)
	if s.Modifie || len(s.Modifies) != 0 || len(s.Fichiers) != 2 {
		t.Errorf("seconde exécution : %s", b)
	}
}

func TestEcrireCronsRefus(t *testing.T) {
	r := depotCrons(t)
	for nom, rep := range map[string]string{"simulation": reponseTest(t, "reussi", true), "échec": reponseTest(t, "echec", false)} {
		if err := cmdEcrireCrons([]string{".cloud-infra/crons.yaml", "--racine", r, "--reponse", rep}); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
	// URL manquante pour un cron qui a des chemins
	f := filepath.Join(t.TempDir(), "rep.json")
	os.WriteFile(f, []byte(`{"etat":"reussi","dry_run":false,"rapport":{"elements":[{"type":"cron","cle":"prices","etat":"cree","url_ping":"https://p/x"}]}}`), 0o600)
	if err := cmdEcrireCrons([]string{".cloud-infra/crons.yaml", "--racine", r, "--reponse", f}); err == nil || !strings.Contains(err.Error(), "news") && !strings.Contains(err.Error(), "prices") {
		t.Errorf("URL manquante : %v", err)
	}
	if b, _ := os.ReadFile(filepath.Join(r, ".env.prod")); string(b) != "A=1\n" {
		t.Error("rien ne doit être écrit en cas de refus")
	}
	if err := cmdEcrireCrons([]string{".cloud-infra/crons.yaml", "--racine", r}); err == nil {
		t.Error("sans réponse : usage attendu")
	}
}
