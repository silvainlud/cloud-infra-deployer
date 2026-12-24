package crons

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
	"time"
)

type champCron struct {
	nom       string
	min, max  int
	noms      []string // noms acceptés (3 lettres), dans l'ordre à partir de `debutNoms`
	debutNoms int
}

var champsCron = []champCron{
	{"minute", 0, 59, nil, 0},
	{"heure", 0, 23, nil, 0},
	{"jour du mois", 1, 31, nil, 0},
	{"mois", 1, 12, strings.Fields("jan feb mar apr may jun jul aug sep oct nov dec"), 1},
	{"jour de la semaine", 0, 7, strings.Fields("sun mon tue wed thu fri sat"), 0},
}

// ValiderExpression contrôle une expression cron à cinq champs (minute heure jour mois jour-semaine) : listes, intervalles, pas.
func ValiderExpression(expr string) error {
	f := strings.Fields(expr)
	if len(f) != 5 || strings.Join(f, " ") != expr {
		return fmt.Errorf("cinq champs séparés par un espace attendus (minute heure jour mois jour-semaine), pas %d", len(f))
	}
	for i, champ := range f {
		if err := champsCron[i].valider(champ); err != nil {
			return err
		}
	}
	return nil
}

func (c champCron) valeur(s string) (int, error) {
	if n, err := strconv.Atoi(s); err == nil && !strings.HasPrefix(s, "+") && !strings.HasPrefix(s, "-") {
		if n < c.min || n > c.max {
			return 0, fmt.Errorf("champ %s : %d hors de %d-%d", c.nom, n, c.min, c.max)
		}
		return n, nil
	}
	for i, n := range c.noms {
		if strings.EqualFold(n, s) {
			return c.debutNoms + i, nil
		}
	}
	return 0, fmt.Errorf("champ %s : valeur %q invalide", c.nom, s)
}

func (c champCron) valider(champ string) error {
	for _, part := range strings.Split(champ, ",") {
		base, pas, avecPas := strings.Cut(part, "/")
		if avecPas {
			if n, err := strconv.Atoi(pas); err != nil || n < 1 || n > c.max {
				return fmt.Errorf("champ %s : pas %q invalide", c.nom, pas)
			}
		}
		if base == "*" {
			continue
		}
		a, b, plage := strings.Cut(base, "-")
		va, err := c.valeur(a)
		if err != nil {
			return err
		}
		if plage {
			vb, err := c.valeur(b)
			if err != nil {
				return err
			}
			if vb < va {
				return fmt.Errorf("champ %s : intervalle %q inversé", c.nom, base)
			}
		}
	}
	return nil
}

var reDuree = regexp.MustCompile(`^(?:(\d{1,4})j)?([0-9]+[hms](?:[0-9]+[hms])*)?$`)

// ParseDuree lit « 90s », « 1h30m », « 6h », « 2j » ou « 1j12h » (j = 24 h).
func ParseDuree(s string) (time.Duration, error) {
	m := reDuree.FindStringSubmatch(s)
	if s == "" || m == nil {
		return 0, fmt.Errorf("durée %q invalide (exemples : 30m, 1h30m, 2j)", s)
	}
	var d time.Duration
	if m[1] != "" {
		j, _ := strconv.Atoi(m[1])
		d += time.Duration(j) * 24 * time.Hour
	}
	if m[2] != "" {
		r, err := time.ParseDuration(m[2])
		if err != nil {
			return 0, fmt.Errorf("durée %q invalide", s)
		}
		d += r
	}
	return d, nil
}
