package sauvegardes

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestPlanFuseauDatabaseUTC(t *testing.T) {
	// Databasus lit le cron en UTC : le même cron va à Databasus et à Healthchecks (tz=UTC), été comme hiver, même si defauts.fuseau (files) est Paris.
	f := jobsTest(t, [2]string{"fuseau: UTC", "fuseau: Europe/Paris"})
	f.Jobs.Files = nil
	ete := func() time.Time { return time.Date(2026, 7, 15, 12, 0, 0, 0, time.UTC) }
	hiver := func() time.Time { return time.Date(2026, 1, 15, 12, 0, 0, 0, time.UTC) }
	for nom, now := range map[string]func() time.Time{"été": ete, "hiver": hiver} {
		res := Analyser(f, Options{Depot: depotTest, Maintenant: now, Env: func(string) (string, bool) { return "", false }})
		if !res.OK() {
			t.Fatalf("%s : %v", nom, res.Erreurs())
		}
		trouve := false
		for _, j := range res.Plan.Jobs {
			if j.Cle == "keycloak-primary" {
				trouve = true
				if j.CronLocal != "0 2 * * *" || j.Cron != "0 2 * * *" || j.Fuseau != "UTC" {
					t.Errorf("%s : cron identique des deux côtés, en UTC, attendu : %+v", nom, j)
				}
			}
		}
		if !trouve {
			t.Fatal("job absent")
		}
	}
}

func TestFuseauDatabaseSeulementUTC(t *testing.T) {
	f := jobsTest(t)
	f.Defauts.Database.Fuseau = "UTC"
	if res := Analyser(f, Options{Depot: depotTest}); !res.OK() {
		t.Fatalf("UTC accepté : %v", res.Erreurs())
	}
	f.Defauts.Database.Fuseau = "Europe/Paris"
	if res := Analyser(f, Options{Depot: depotTest}); res.OK() || !contient(res, Erreur, "defauts.database.fuseau") {
		t.Errorf("fuseau local refusé attendu : %v", res.Diagnostics)
	}
}

// Databasus ne résout pas les noms MagicDNS : l'hôte d'une passerelle est l'IP tailnet du nœud, contrôlée dans ips-tailnet.yaml.
func TestIPTailnetDeLaPasserelle(t *testing.T) {
	depot := t.TempDir()
	copie := func(noeuds string) {
		t.Helper()
		if err := os.MkdirAll(filepath.Join(depot, "commun/headscale"), 0o755); err != nil {
			t.Fatal(err)
		}
		src := "serveurs:\n  data2: 100.64.0.23\n  project: 100.64.0.13\nnoeuds:\n" + noeuds
		if err := os.WriteFile(filepath.Join(depot, "commun/headscale/ips-tailnet.yaml"), []byte(src), 0o644); err != nil {
			t.Fatal(err)
		}
	}
	cas := []struct{ noeuds, erreur string }{
		{"  git-db: 100.64.0.42\n", ""},
		{"  git-db: A_FOURNIR\n", "à fournir"},
		{"", "absent de la section noeuds"},
		{"  git-db: 192.168.1.5\n", "n'est pas dans 100.64.0.0/10"},
		{"  git-db: pas-une-ip\n", "n'est pas une adresse IPv4"},
		{"  git-db: 100.64.0.23\n", "déjà l'IP du serveur data2"},
		{"  git-db: 100.64.0.42\n  autre: 100.64.0.42\n", "déjà l'IP du nœud autre"},
	}
	for _, c := range cas {
		copie(c.noeuds)
		ip, err := ipNoeudTailnet(depot, "git-db")
		switch {
		case c.erreur == "" && (err != nil || ip.String() != "100.64.0.42"):
			t.Errorf("%q : %v %v", c.noeuds, ip, err)
		case c.erreur != "" && (err == nil || !strings.Contains(err.Error(), c.erreur)):
			t.Errorf("%q : erreur %q attendue, obtenu %v", c.noeuds, c.erreur, err)
		}
	}
	if HoteTailnetValide("git-db") || HoteTailnetValide("10.0.0.1") || !HoteTailnetValide("100.64.0.42") {
		t.Error("HoteTailnetValide")
	}
	// plan complet : A_FOURNIR fait échouer l'analyse avec un message explicite ; sans ip_cle, repli par nom avec avertissement
	f := jobsTest(t)
	copie("  git-db: A_FOURNIR\n")
	res := Analyser(f, Options{Depot: depotTest})
	if !res.OK() {
		t.Fatalf("dépôt de test valide : %v", res.Erreurs())
	}
	f = jobsTest(t, [2]string{", ip_cle: git-db", ""})
	if res := Analyser(f, Options{Depot: depotTest}); !res.OK() || !contient(res, Avertissement, "ne résout pas") {
		t.Errorf("repli par nom : %v", res.Erreurs())
	}
}
