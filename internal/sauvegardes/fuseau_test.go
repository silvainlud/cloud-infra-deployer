package sauvegardes

import (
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
	f := jobsTest(t, [2]string{"fuseau: UTC", "fuseau: Europe/Paris"})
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
