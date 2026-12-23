package main

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const donnees = "../../internal/sauvegardes/testdata"

func TestValiderSauvegardesCLI(t *testing.T) {
	rep := t.TempDir()
	b, _ := os.ReadFile(filepath.Join(donnees, "jobs.yaml"))
	jobs := filepath.Join(rep, "jobs.yaml")
	os.WriteFile(jobs, b, 0o644)
	// dépôt copié : la génération écrit serve.json et jobs.lock.yaml sans toucher aux données de test
	depot := filepath.Join(rep, "depot")
	if err := os.CopyFS(depot, os.DirFS(filepath.Join(donnees, "depot"))); err != nil {
		t.Fatal(err)
	}
	plan := filepath.Join(rep, "plan.json")
	if err := cmdValiderSauvegardes([]string{jobs, "--depot", depot, "--plan", plan, "--generer"}); err != nil {
		t.Fatal(err)
	}
	if _, err := os.Stat(filepath.Join(rep, "jobs.lock.yaml")); err != nil {
		t.Errorf("verrou non écrit : %v", err)
	}
	serve, _ := os.ReadFile(filepath.Join(depot, "src/project/headscale/config/client/backup/serve.json"))
	if !strings.Contains(string(serve), "riftbound-database:27017") {
		t.Errorf("serve.json : %s", serve)
	}
	p, _ := os.ReadFile(plan)
	if strings.Contains(string(p), "password") || !strings.Contains(string(p), `"keycloak-primary"`) {
		t.Errorf("plan inattendu : %s", p)
	}
	// seconde exécution : rien à régénérer, options avant ou après l'argument
	if err := cmdValiderSauvegardes([]string{"--depot", depot, jobs}); err != nil {
		t.Errorf("rejeu : %v", err)
	}
}

func TestValiderSauvegardesRefuse(t *testing.T) {
	rep := t.TempDir()
	jobs := filepath.Join(rep, "jobs.yaml")
	os.WriteFile(jobs, []byte("version: 1\nnamespaces: {}\njobs:\n  x: {namespace: a, source: 'data2/immich#nope', type: postgres, cron: '0 2 * * *', check: {slug: x}}\n"), 0o644)
	if err := cmdValiderSauvegardes([]string{jobs, "--depot", filepath.Join(donnees, "depot")}); err == nil {
		t.Error("un fichier incohérent doit échouer")
	}
	if err := cmdValiderSauvegardes([]string{jobs}); err == nil {
		t.Error("--depot est obligatoire")
	}
}
