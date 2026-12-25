package crons

import (
	"sort"
	"strings"
)

// Ecriture : une valeur à écrire à un chemin d'un fichier de destination.
type Ecriture struct {
	Chemin string
	Valeur string
}

// Cible : un fichier de destination et ce qu'il doit recevoir.
type Cible struct {
	ID        string
	Fichier   string
	Format    string
	Ecritures []Ecriture
}

// Cibles construit, à partir des URL de ping rendues par la gateway (clé du cron → URL), les écritures de chaque destination.
// Une destination sans écriture n'est pas renvoyée ; un cron sans URL (absent de la réponse) est ignoré.
func Cibles(f *Fichier, urls map[string]string) []Cible {
	ids := make([]string, 0, len(f.Destinations))
	for id := range f.Destinations {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	cles := make([]string, 0, len(f.Crons))
	for c := range f.Crons {
		cles = append(cles, c)
	}
	sort.Strings(cles)
	var out []Cible
	for _, id := range ids {
		d := f.Destinations[id]
		c := Cible{ID: id, Fichier: d.Fichier, Format: d.Format}
		for _, cle := range cles {
			chemin, ok := f.Crons[cle].Chemins[id]
			u := urls[cle]
			if !ok || u == "" {
				continue
			}
			c.Ecritures = append(c.Ecritures, Ecriture{Chemin: chemin, Valeur: ValeurPour(d.Valeur, u)})
		}
		if len(c.Ecritures) > 0 {
			out = append(out, c)
		}
	}
	return out
}

// ValeurPour : « uuid » = dernier segment de l'URL de ping (l'application ajoute elle-même le domaine), sinon l'URL entière.
func ValeurPour(valeur, url string) string {
	if valeur != ValeurUUID {
		return url
	}
	u := strings.TrimRight(url, "/")
	return u[strings.LastIndex(u, "/")+1:]
}
