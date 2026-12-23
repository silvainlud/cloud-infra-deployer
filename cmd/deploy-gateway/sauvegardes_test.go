package main

import (
	"context"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/fakedatabasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakehc"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakezerobyte"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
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

func TestSyncSauvegardesCLI(t *testing.T) {
	db := fakedatabasus.New("tech@example.test", "mdp")
	hc := fakehc.New("cle-api-INFRA", "cle-api-MEDIA")
	sdb, shc := httptest.NewServer(db), httptest.NewServer(hc)
	defer sdb.Close()
	defer shc.Close()
	t.Setenv("DATABASUS_URL", sdb.URL)
	t.Setenv("HC_URL", shc.URL)
	zb := fakezerobyte.New("cle-zb", "https://ping.hc.example.test")
	zb.Machines = []map[string]any{{"id": "a1", "name": "project", "status": "online", "trustedRoots": []map[string]any{{"id": "r1", "label": "app-data", "canBackup": true}}}}
	szb := httptest.NewServer(zb)
	defer szb.Close()
	t.Setenv("ZEROBYTE_URL", szb.URL)
	t.Setenv("ZEROBYTE_API_KEY", "cle-zb")
	t.Setenv("RESTIC_S3_TEST_PASSWORD", "mdp-restic")
	t.Setenv("ZEROBYTE_CREER_PLANNINGS", "true")
	t.Setenv("DATABASUS_EMAIL", "tech@example.test")
	t.Setenv("DATABASUS_PASSWORD", "mdp")
	t.Setenv("S3_S3_TEST_ACCESS_KEY", "a")
	t.Setenv("S3_S3_TEST_SECRET_KEY", "b")
	for _, ns := range []string{"INFRA", "MEDIA"} {
		t.Setenv("HC_API_KEY_"+ns, "cle-api-"+ns)
	}
	for _, j := range []string{"KEYCLOAK_PRIMARY", "KEYCLOAK_SECONDARY", "IMMICH", "RIFTBOUND_MONGODB"} {
		t.Setenv("DBADMIN_"+j+"_USER", "adm")
		t.Setenv("DBADMIN_"+j+"_PASSWORD", "pw")
	}
	jobs := filepath.Join(donnees, "jobs.yaml")
	depot := filepath.Join(donnees, "depot")
	rap := filepath.Join(t.TempDir(), "rapport.json")

	// simulation par défaut : rien n'est écrit
	if err := cmdSyncSauvegardes([]string{jobs, "--depot", depot, "--rapport", rap}); err != nil {
		t.Fatal(err)
	}
	if len(db.Bases) != 0 || len(hc.Checks("cle-api-INFRA"))+len(hc.Checks("cle-api-MEDIA")) != 0 {
		t.Fatal("la simulation ne doit rien écrire")
	}
	b, _ := os.ReadFile(rap)
	if !strings.Contains(string(b), `"dry_run": true`) || strings.Contains(string(b), "cle-ping") || strings.Contains(string(b), "pw") {
		t.Errorf("rapport : %s", b)
	}
	// application explicite
	if err := cmdSyncSauvegardes([]string{jobs, "--depot", depot, "--dry-run=false"}); err != nil {
		t.Fatal(err)
	}
	if len(db.Bases) != 4 || len(hc.Checks("cle-api-INFRA"))+len(hc.Checks("cle-api-MEDIA")) != 7 {
		t.Errorf("bases %d, checks %d (4 bases + 3 jobs files)", len(db.Bases), len(hc.Checks("cle-api-INFRA"))+len(hc.Checks("cle-api-MEDIA")))
	}
	if dp, dv, dd, dpl := zb.Compteurs(); dp != 1 || dv != 2 || dd != 8 || dpl != 3 {
		t.Errorf("Zerobyte : %d dépôt, %d volumes, %d destinations, %d plannings", dp, dv, dd, dpl)
	}
	// secret manquant : refus avant tout appel
	t.Setenv("HC_API_KEY_MEDIA", "")
	if err := cmdSyncSauvegardes([]string{jobs, "--depot", depot}); err == nil || !strings.Contains(err.Error(), "HC_API_KEY_MEDIA") {
		t.Errorf("%v", err)
	}
}

func TestDiagnosticZerobyte(t *testing.T) {
	zb := fakezerobyte.New("cle-zb", "https://ping.example.test")
	zb.Machines = []map[string]any{{"id": "a1", "name": "project", "status": "online", "trustedRoots": []map[string]any{{"id": "r1", "label": "app-data", "canBackup": true}}}}
	s := httptest.NewServer(zb)
	defer s.Close()
	var sortie strings.Builder
	t.Setenv("ZEROBYTE_API_KEY", "cle-zb")
	if !diagnostiquerZerobyte(context.Background(), &sortie, zerobyte.New(s.URL, "cle-zb"), s.URL) {
		t.Errorf("diagnostic en échec : %s", sortie.String())
	}
	if !strings.Contains(sortie.String(), "machine project (online)") || strings.Contains(sortie.String(), "cle-zb") {
		t.Errorf("sortie : %s", sortie.String())
	}
	for _, a := range zb.Appels {
		if !strings.HasPrefix(a, "GET") {
			t.Errorf("le diagnostic est en lecture seule : %s", a)
		}
	}
	sortie.Reset()
	if diagnostiquerZerobyte(context.Background(), &sortie, zerobyte.New(s.URL, "mauvaise"), s.URL) || !strings.Contains(sortie.String(), "401") {
		t.Errorf("clé refusée à signaler : %s", sortie.String())
	}
}
