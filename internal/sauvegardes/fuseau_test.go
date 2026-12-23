package sauvegardes

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestConvertirCronEnUTC(t *testing.T) {
	hiver := time.Date(2026, 1, 15, 12, 0, 0, 0, time.UTC)
	ete := time.Date(2026, 7, 15, 12, 0, 0, 0, time.UTC)
	cas := []struct {
		expr, fuseau string
		ref          time.Time
		attendu      string
		erreur       string
	}{
		{"30 2 * * *", "Europe/Paris", hiver, "30 1 * * *", ""},
		{"30 2 * * *", "Europe/Paris", ete, "30 0 * * *", ""},
		{"30 2 * * 0", "Europe/Paris", ete, "30 0 * * 0", ""},
		{"30 2 * * *", "UTC", ete, "30 2 * * *", ""},
		{"30 2 * * *", "", ete, "30 2 * * *", ""},
		{"0 0 * * *", "Europe/Paris", hiver, "0 23 * * *", ""},           // la veille UTC, tout « * »
		{"15 0 * * 1,3", "Europe/Paris", ete, "15 22 * * 0,2", ""},       // jours de semaine reculés
		{"0 1 * * 0", "Europe/Paris", ete, "0 23 * * 6", ""},             // dimanche 01:00 Paris → samedi 23:00 UTC
		{"0 0 1 * *", "Europe/Paris", hiver, "", "jour du mois et mois"}, // veille et jour du mois fixé
		{"*/15 2 * * *", "Europe/Paris", hiver, "", "minute et heure doivent être des entiers"},
		{"0 */2 * * *", "Europe/Paris", hiver, "", "minute et heure doivent être des entiers"},
		{"0 0,2 * * *", "Europe/Paris", hiver, "", "même jour UTC"},
		{"0 2 * * *", "Mars/Olympus", hiver, "", "inconnu"},
	}
	for _, c := range cas {
		got, err := ConvertirCronEnUTC(c.expr, c.fuseau, c.ref)
		if c.erreur != "" {
			if err == nil || !strings.Contains(err.Error(), c.erreur) {
				t.Errorf("%q %s : erreur %q attendue, obtenu %q %v", c.expr, c.fuseau, c.erreur, got, err)
			}
			continue
		}
		if err != nil || got != c.attendu {
			t.Errorf("%q %s %s : %q %v, attendu %q", c.expr, c.fuseau, c.ref.Format("Jan"), got, err, c.attendu)
		}
	}
}

func TestPlanFuseauParis(t *testing.T) {
	// Zerobyte lit les cron dans son TZ : on supprime les jobs `files` (testés ailleurs) pour ne contrôler que Databasus.
	f := jobsTest(t, [2]string{"fuseau: UTC", "fuseau: Europe/Paris"})
	f.Jobs.Files = nil
	ete := func() time.Time { return time.Date(2026, 7, 15, 12, 0, 0, 0, time.UTC) }
	hiver := func() time.Time { return time.Date(2026, 1, 15, 12, 0, 0, 0, time.UTC) }
	for nom, c := range map[string]struct {
		now     func() time.Time
		attendu string
	}{"été": {ete, "0 0 * * *"}, "hiver": {hiver, "0 1 * * *"}} {
		res := Analyser(f, Options{Depot: depotTest, Maintenant: c.now, Env: func(string) (string, bool) { return "", false }})
		if !res.OK() {
			t.Fatalf("%s : %v", nom, res.Erreurs())
		}
		trouve := false
		for _, j := range res.Plan.Jobs {
			if j.Cle == "keycloak-primary" {
				trouve = true
				if j.CronLocal != "0 2 * * *" || j.Cron != c.attendu || j.Fuseau != "Europe/Paris" {
					t.Errorf("%s : %+v", nom, j)
				}
			}
		}
		if !trouve {
			t.Fatal("job absent")
		}
		if !contient(res, Avertissement, "changement d'heure") {
			t.Errorf("avertissement de changement d'heure absent")
		}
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
