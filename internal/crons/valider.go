package crons

import (
	"fmt"
	"sort"
	"strings"
	"time"
)

// Diagnostic : erreur (bloquante) ou avertissement de validation.
type Diagnostic struct {
	Erreur  bool
	Message string
}

func (d Diagnostic) String() string {
	if d.Erreur {
		return "❌ " + d.Message
	}
	return "⚠️ " + d.Message
}

// Options de validation.
type Options struct {
	Racine    string // racine du dépôt applicatif : les fichiers de destination doivent y exister ; vide = non vérifiés
	Ressource string // si renseignée, doit être celle du fichier
	Maximum   int    // 0 = plafond absolu
}

// Resultat de Valider.
type Resultat struct {
	Plan        *Plan
	Diagnostics []Diagnostic
}

func (r *Resultat) OK() bool {
	for _, d := range r.Diagnostics {
		if d.Erreur {
			return false
		}
	}
	return true
}

func (r *Resultat) Erreurs() []Diagnostic {
	var o []Diagnostic
	for _, d := range r.Diagnostics {
		if d.Erreur {
			o = append(o, d)
		}
	}
	return o
}

// Valider applique toutes les règles de validation locales à crons.yaml et construit le plan (nil si une erreur bloque).
func Valider(f *Fichier, o Options) *Resultat {
	r := &Resultat{}
	err := func(format string, a ...any) {
		r.Diagnostics = append(r.Diagnostics, Diagnostic{true, fmt.Sprintf(format, a...)})
	}
	warn := func(format string, a ...any) {
		r.Diagnostics = append(r.Diagnostics, Diagnostic{false, fmt.Sprintf(format, a...)})
	}

	if f.Version != 1 {
		err("version %d non prise en charge (attendu 1)", f.Version)
	}
	switch {
	case !reAlias.MatchString(f.Ressource):
		err("ressource %q invalide (alias de ressources.yaml)", f.Ressource)
	case o.Ressource != "" && o.Ressource != f.Ressource:
		err("ressource %q : l'action est configurée pour %q", f.Ressource, o.Ressource)
	}
	fuseauDef, graceDef := f.Defauts.Fuseau, time.Hour
	if fuseauDef == "" {
		fuseauDef = "UTC" // pas de défaut implicite « Europe/Paris »
	}
	if e := ValiderFuseau(fuseauDef); e != nil {
		err("defauts.fuseau : %v", e)
	}
	if f.Defauts.Grace != "" {
		d, e := ParseDuree(f.Defauts.Grace)
		if e == nil && (d < GraceMin*time.Second || d > GraceMax*time.Second) {
			e = fmt.Errorf("entre 1 minute et 7 jours attendus")
		}
		if e != nil {
			err("defauts.grace : %v", e)
		} else {
			graceDef = d
		}
	}

	// destinations
	ids := make([]string, 0, len(f.Destinations))
	for id := range f.Destinations {
		ids = append(ids, id)
	}
	sort.Strings(ids)
	if len(ids) > MaxDestinations {
		err("%d destinations : %d au plus", len(ids), MaxDestinations)
	}
	fichiersDest := map[string]string{}
	for _, id := range ids {
		d := f.Destinations[id]
		p := "destination " + id + " : "
		if !reDestination.MatchString(id) {
			err("%sidentifiant invalide (^[a-z0-9][a-z0-9-]{0,30}$)", p)
		}
		switch d.Format {
		case FormatProperties, FormatDotenv, FormatYAML:
		default:
			err("%sformat %q inconnu (properties, dotenv ou yaml)", p, d.Format)
		}
		switch d.Valeur {
		case "", ValeurURL, ValeurUUID:
		default:
			err("%svaleur %q inconnue (uuid ou url)", p, d.Valeur)
		}
		if e := ValiderCheminFichier(d.Fichier); e != nil {
			err("%sfichier %q : %v", p, d.Fichier, e)
			continue
		}
		if autre, dup := fichiersDest[d.Fichier]; dup {
			err("%sfichier %q déjà utilisé par la destination %s", p, d.Fichier, autre)
		}
		fichiersDest[d.Fichier] = id
		if o.Racine != "" {
			if _, e := Confiner(o.Racine, d.Fichier); e != nil {
				err("%sfichier %q : %v", p, d.Fichier, e)
			}
		}
	}

	// crons
	cles := make([]string, 0, len(f.Crons))
	for c := range f.Crons {
		cles = append(cles, c)
	}
	sort.Strings(cles)
	maximum := o.Maximum
	if maximum <= 0 || maximum > MaxCrons {
		maximum = MaxCrons
	}
	if len(cles) > maximum {
		err("%d crons : %d au plus", len(cles), maximum)
	}
	if len(cles) == 0 {
		warn("aucun cron : la synchronisation supprimera tous les checks de la ressource si purge_complete: true, et sera refusée sinon")
	}
	utilisees := map[string]bool{}
	cheminsUtilises := map[string]string{} // destination + chemin → cron
	plan := &Plan{Version: 1, Ressource: f.Ressource, PurgeComplete: f.PurgeComplete, Crons: []PlanCron{}}
	for _, cle := range cles {
		c := f.Crons[cle]
		p := "cron " + cle + " : "
		if !reCle.MatchString(cle) {
			err("%sclé invalide (^[a-z0-9][a-z0-9-]{1,40}$)", p)
		}
		pc := PlanCron{Cle: cle, Slug: Slug(f.Ressource, cle), Nom: c.Nom, Description: c.Description, Adopter: strings.ToLower(c.Adopter),
			Canaux: c.Canaux, Tags: c.Tags, Actif: c.Actif == nil || *c.Actif}
		if pc.Nom == "" {
			err("%snom obligatoire", p)
		}
		switch {
		case c.Cron != "" && c.Periode != "":
			err("%scron et periode sont exclusifs", p)
		case c.Cron != "":
			if e := ValiderExpression(c.Cron); e != nil {
				err("%scron : %v", p, e)
			}
			pc.Cron, pc.Fuseau = c.Cron, fuseauDef
			if c.Fuseau != "" {
				pc.Fuseau = c.Fuseau
			}
			if e := ValiderFuseau(pc.Fuseau); e != nil {
				err("%s%v", p, e)
			}
		case c.Periode != "":
			if c.Fuseau != "" {
				err("%sfuseau n'a pas de sens avec periode", p)
			}
			d, e := ParseDuree(c.Periode)
			if e == nil && (d < PeriodeMin*time.Second || d > PeriodeMax*time.Second) {
				e = fmt.Errorf("entre 1 minute et 365 jours attendus")
			}
			if e != nil {
				err("%speriode : %v", p, e)
			}
			pc.PeriodeSec = int(d / time.Second)
		default:
			err("%scron ou periode obligatoire", p)
		}
		pc.GraceSec = int(graceDef / time.Second)
		if c.Grace != "" {
			d, e := ParseDuree(c.Grace)
			if e == nil && (d < GraceMin*time.Second || d > GraceMax*time.Second) {
				e = fmt.Errorf("entre 1 minute et 7 jours attendus")
			}
			if e != nil {
				err("%sgrace : %v", p, e)
			} else {
				pc.GraceSec = int(d / time.Second)
			}
		}
		if c.Adopter != "" && !reUUID.MatchString(c.Adopter) {
			err("%sadopter : uuid invalide", p)
		}
		// chemins
		dests := make([]string, 0, len(c.Chemins))
		for d := range c.Chemins {
			dests = append(dests, d)
		}
		sort.Strings(dests)
		for _, d := range dests {
			chemin := c.Chemins[d]
			dest, ok := f.Destinations[d]
			if !ok {
				err("%schemins : destination %q inconnue", p, d)
				continue
			}
			utilisees[d] = true
			if e := ValiderChemin(dest.Format, chemin); e != nil {
				err("%schemins.%s : %v", p, d, e)
			}
			k := d + "\x00" + chemin
			if autre, dup := cheminsUtilises[k]; dup {
				err("%schemins.%s : %q déjà utilisé par le cron %s", p, d, chemin, autre)
			}
			cheminsUtilises[k] = cle
		}
		plan.Crons = append(plan.Crons, pc)
	}
	for _, id := range ids {
		if !utilisees[id] {
			warn("destination %s : aucun cron ne l'utilise", id)
		}
	}
	// contrôles du plan lui-même (nom unique, tags réservés, longueurs…), identiques à ceux de la gateway
	plan.SHA256 = plan.Calculer()
	if e := plan.Controler(maximum); e != nil && r.OK() {
		err("%v", e)
	}
	if r.OK() {
		r.Plan = plan
	}
	return r
}
