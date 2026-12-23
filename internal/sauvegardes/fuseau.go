package sauvegardes

import (
	"fmt"
	"regexp"
	"strconv"
	"strings"
	"time"
)

var reListeEntiers = regexp.MustCompile(`^[0-9]+(,[0-9]+)*$`)

// ConvertirCronEnUTC convertit un cron exprimé dans un fuseau en cron UTC, avec le décalage du fuseau à l'instant ref.
// Databasus évalue ses cron en UTC (horloge « time.Now().UTC() », le TZ du conteneur est sans effet) : un cron « heure de Paris »
// doit donc être converti, et il l'est avec le décalage en vigueur à ref ; il glisse d'une heure au changement d'heure tant que la
// synchronisation n'a pas été relancée. Seuls les cron dont minute et heure sont des entiers (ou listes d'entiers) sont convertibles ;
// si la conversion franchit minuit, jour du mois et mois doivent être « * » et le jour de semaine « * » ou une liste d'entiers.
func ConvertirCronEnUTC(expr, fuseau string, ref time.Time) (string, error) {
	if fuseau == "" || fuseau == "UTC" {
		return strings.TrimSpace(expr), nil
	}
	loc, err := time.LoadLocation(fuseau)
	if err != nil {
		return "", fmt.Errorf("fuseau %q inconnu", fuseau)
	}
	_, dec := ref.In(loc).Zone()
	if dec%3600 != 0 {
		return "", fmt.Errorf("fuseau %q : décalage non entier en heures, non géré", fuseau)
	}
	dh := dec / 3600
	ch := strings.Fields(strings.TrimSpace(expr))
	if len(ch) != 5 {
		return "", fmt.Errorf("cron %q : cinq champs attendus", expr)
	}
	if !reListeEntiers.MatchString(ch[0]) || !reListeEntiers.MatchString(ch[1]) {
		return "", fmt.Errorf("cron %q : minute et heure doivent être des entiers (ou listes d'entiers) pour être convertis de %s en UTC ; écrivez-le en UTC avec fuseau: UTC sinon", expr, fuseau)
	}
	var heures []string
	veille, memeJour := false, false
	for _, h := range strings.Split(ch[1], ",") {
		n, _ := strconv.Atoi(h)
		if n > 23 {
			return "", fmt.Errorf("cron %q : heure %d invalide", expr, n)
		}
		u := n - dh
		if u < 0 {
			u += 24
			veille = true
		} else {
			memeJour = true
		}
		if u > 23 {
			return "", fmt.Errorf("cron %q : conversion en UTC franchit minuit vers le lendemain, non gérée", expr)
		}
		heures = append(heures, strconv.Itoa(u))
	}
	if veille && memeJour {
		return "", fmt.Errorf("cron %q : les heures de la liste ne tombent pas le même jour UTC, scindez le job", expr)
	}
	if veille {
		if ch[2] != "*" || ch[3] != "*" {
			return "", fmt.Errorf("cron %q : la conversion en UTC recule d'un jour : jour du mois et mois doivent être « * »", expr)
		}
		if ch[4] != "*" {
			if !reListeEntiers.MatchString(ch[4]) {
				return "", fmt.Errorf("cron %q : jour de semaine non convertible quand l'heure UTC passe à la veille", expr)
			}
			var jours []string
			for _, j := range strings.Split(ch[4], ",") {
				n, _ := strconv.Atoi(j)
				if n > 7 {
					return "", fmt.Errorf("cron %q : jour de semaine %d invalide", expr, n)
				}
				jours = append(jours, strconv.Itoa((n+6)%7))
			}
			ch[4] = strings.Join(jours, ",")
		}
	}
	ch[1] = strings.Join(heures, ",")
	return strings.Join(ch, " "), nil
}
