// Package synccrons synchronise les checks Healthchecks des crons déclarés par un dépôt applicatif (crons.yaml) : upsert par slug,
// reprise d'un check existant par UUID, pause, purge bornée aux deux tags de propriété. Le plan reçu est revalidé ; les URL de
// ping n'existent que dans le rapport rendu à l'appelant authentifié, jamais dans les journaux.
package synccrons

import (
	"context"
	"fmt"
	"log/slog"
	"sort"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
)

// États d'un élément du rapport.
const (
	Cree      = "cree"
	MisAJour  = "mis_a_jour"
	Adopte    = "adopte"
	Inchange  = "inchange"
	Pause     = "pause"
	Supprime  = "supprime"
	Orphelin  = "orphelin"
	Echec     = "echec"
	TypeCron  = "cron"
	TypeCheck = "check"
)

// Element : le sort d'un cron (ou d'un check orphelin). URLPing n'est rempli qu'en application réelle.
type Element struct {
	Type    string `json:"type"`
	Cle     string `json:"cle"`
	Slug    string `json:"slug"`
	Etat    string `json:"etat"`
	Detail  string `json:"detail,omitempty"`
	URLPing string `json:"url_ping,omitempty"`
}

// Rapport d'une synchronisation.
type Rapport struct {
	DryRun         bool      `json:"dry_run"`
	Ressource      string    `json:"ressource"`
	Elements       []Element `json:"elements"`
	Avertissements []string  `json:"avertissements,omitempty"`
	Echecs         int       `json:"echecs"`
}

// SansURL renvoie une copie du rapport sans aucune URL de ping (journaux, résumé).
func (r *Rapport) SansURL() *Rapport {
	if r == nil {
		return nil
	}
	c := *r
	c.Elements = make([]Element, len(r.Elements))
	for i, e := range r.Elements {
		e.URLPing = ""
		c.Elements[i] = e
	}
	return &c
}

// Compte : « 2 cree · 1 inchange » (pour les journaux).
func (r *Rapport) Compte() string {
	n := map[string]int{}
	for _, e := range r.Elements {
		n[e.Etat]++
	}
	var k []string
	for e := range n {
		k = append(k, e)
	}
	sort.Strings(k)
	var o []string
	for _, e := range k {
		o = append(o, fmt.Sprintf("%d %s", n[e], e))
	}
	return strings.Join(o, " · ")
}

// Options d'une synchronisation.
type Options struct {
	DryRun             bool
	SupprimerOrphelins bool
	PingBase           string // <healthchecks_ping_url> sans « / » final ; l'URL de ping d'un check est PingBase/<uuid>
	Maximum            int    // plafond de la ressource
	Log                *slog.Logger
	Op                 string
}

// Synchroniser applique le plan au projet Healthchecks de hc. Le plan est revalidé en entier. Les gardes de la purge (plan vide,
// plafond de suppressions) refusent la synchronisation AVANT toute écriture. Renvoie un rapport même en cas d'erreur.
func Synchroniser(ctx context.Context, hc *healthchecks.Client, plan *crons.Plan, o Options) (*Rapport, error) {
	rap := &Rapport{DryRun: o.DryRun, Ressource: plan.Ressource, Elements: []Element{}}
	if err := plan.Controler(o.Maximum); err != nil {
		return rap, err
	}
	alias := plan.Ressource
	source := crons.PrefixeTagSource + alias
	possede := func(c healthchecks.Check) bool { return c.APourTag(crons.TagMarque) && c.APourTag(source) }

	tous, err := hc.Lister(ctx)
	if err != nil {
		return rap, err
	}
	parSlug, parUUID := map[string]*healthchecks.Check{}, map[string]*healthchecks.Check{}
	var possedes []healthchecks.Check
	for i := range tous {
		c := &tous[i]
		if c.Slug != "" {
			parSlug[c.Slug] = c
		}
		parUUID[strings.ToLower(c.UUID)] = c
		if possede(*c) {
			possedes = append(possedes, *c)
		}
	}

	// ---- purge : orphelins et gardes, avant toute écriture ----
	voulus := map[string]bool{}
	for _, c := range plan.Crons {
		voulus[c.Slug] = true
	}
	var orphelins []healthchecks.Check
	for _, c := range possedes {
		if !voulus[c.Slug] {
			orphelins = append(orphelins, c)
		}
	}
	sort.Slice(orphelins, func(i, j int) bool { return orphelins[i].Slug < orphelins[j].Slug })
	if o.SupprimerOrphelins && len(orphelins) > 0 {
		videAutorise := len(plan.Crons) == 0 && plan.PurgeComplete
		switch {
		case len(plan.Crons) == 0 && !plan.PurgeComplete:
			return rap, fmt.Errorf("plan vide alors que %d check(s) existent : refus de tout supprimer (ajoutez purge_complete: true dans crons.yaml si c'est voulu)", len(possedes))
		case !videAutorise && len(orphelins)*2 > len(possedes):
			return rap, fmt.Errorf("%d suppression(s) sur %d check(s) existant(s) : plus de la moitié, refusé (supprimez-les en plusieurs fois, ou vérifiez crons.yaml)", len(orphelins), len(possedes))
		}
	}

	// ---- canaux ----
	var canaux []healthchecks.Canal
	canauxLus := false
	tousCanaux := func() ([]healthchecks.Canal, error) {
		if !canauxLus {
			var e error
			if canaux, e = hc.Canaux(ctx); e != nil {
				return nil, e
			}
			canauxLus = true
		}
		return canaux, nil
	}
	resoudre := func(voulus []string) (string, error) {
		dispo, e := tousCanaux()
		if e != nil {
			return "", e
		}
		var ids []string
		if len(voulus) == 0 { // défaut : tous les canaux du projet du namespace
			for _, c := range dispo {
				ids = append(ids, c.ID)
			}
			return strings.Join(ids, ","), nil
		}
		for _, v := range voulus {
			var trouve []string
			for _, c := range dispo {
				if c.Name == v || strings.EqualFold(c.ID, v) {
					trouve = append(trouve, c.ID)
				}
			}
			switch len(trouve) {
			case 0:
				return "", fmt.Errorf("canal %q introuvable dans le projet Healthchecks du namespace (les intégrations se créent à la main dans Healthchecks)", v)
			case 1:
				ids = append(ids, trouve[0])
			default:
				return "", fmt.Errorf("canal %q ambigu : %d intégrations portent ce nom", v, len(trouve))
			}
		}
		return strings.Join(ids, ","), nil
	}

	ajoute := func(e Element) {
		if e.Etat == Echec {
			rap.Echecs++
		}
		rap.Elements = append(rap.Elements, e)
	}
	echec := func(c crons.PlanCron, err error) {
		diag.Journaliser(o.Log, o.Op, "synchronisation des crons", c.Slug, err, "ressource", alias)
		ajoute(Element{Type: TypeCron, Cle: c.Cle, Slug: c.Slug, Etat: Echec, Detail: diag.Reduit(err, o.Op)})
	}
	ping := func(uuid string) string {
		if o.DryRun || o.PingBase == "" {
			return ""
		}
		return o.PingBase + "/" + uuid
	}

	// ---- crons ----
	for _, c := range plan.Crons {
		cible := parSlug[c.Slug]
		adoption := false
		switch {
		case cible != nil && !possede(*cible):
			echec(c, fmt.Errorf("un check de slug %q existe sans la marque de cette ressource : jamais écrasé (renommez ou supprimez-le à la main, ou reprenez-le avec adopter)", c.Slug))
			continue
		case cible != nil && c.Adopter != "" && !strings.EqualFold(cible.UUID, c.Adopter):
			echec(c, fmt.Errorf("adopter : le slug %q est déjà pris par un autre check", c.Slug))
			continue
		case cible == nil && c.Adopter != "":
			a := parUUID[c.Adopter]
			switch {
			case a == nil:
				echec(c, fmt.Errorf("adopter : check %s introuvable dans le projet Healthchecks du namespace", c.Adopter))
				continue
			case a.APourTag(crons.TagMarque) || a.APourTag(healthchecks.TagGere) || strings.Contains(a.Tags, crons.PrefixeTagSource):
				echec(c, fmt.Errorf("adopter : le check %s appartient déjà à cloud-infra (sauvegardes ou autre ressource)", c.Adopter))
				continue
			}
			cible, adoption = a, true
		}
		canalIDs, err := resoudre(c.Canaux)
		if err != nil {
			echec(c, err)
			continue
		}
		desc := c.Description
		if desc == "" {
			desc = "Cron déclaré dans crons.yaml (" + alias + ")"
		}
		spec := healthchecks.Spec{Name: c.Nom, Slug: c.Slug, Tags: c.TagsCheck(alias), Desc: desc, GraceSec: c.GraceSec, Channels: canalIDs, ChannelsSet: true}
		if c.Cron != "" {
			spec.Schedule, spec.Tz = c.Cron, c.Fuseau
		} else {
			spec.TimeoutSec = c.PeriodeSec
		}
		var diffs []string
		if cible != nil {
			diffs = spec.Differences(*cible)
		}
		pauseVoulue := !c.Actif && (cible == nil || cible.Status != "paused")
		reprise := c.Actif && cible != nil && cible.Status == "paused"
		etat := Inchange
		switch {
		case adoption:
			etat = Adopte
		case cible == nil:
			etat = Cree
		case len(diffs) > 0:
			etat = MisAJour
		case pauseVoulue:
			etat = Pause
		}
		detail := strings.Join(diffs, ", ")
		if reprise {
			detail = strings.TrimLeft(detail+" ; en pause : le prochain ping le réactive (Healthchecks ne le permet pas par l'API)", " ;")
		}
		if o.DryRun {
			if pauseVoulue && etat != Pause {
				detail = strings.TrimLeft(detail+" ; puis mis en pause", " ;")
			}
			ajoute(Element{Type: TypeCron, Cle: c.Cle, Slug: c.Slug, Etat: etat, Detail: strings.TrimSpace(detail)})
			continue
		}
		ck := cible
		switch {
		case adoption:
			var r healthchecks.Check
			if r, err = hc.MettreAJour(ctx, cible.UUID, spec); err == nil {
				ck = &r
			}
		case cible == nil || len(diffs) > 0:
			var r healthchecks.Check
			if r, _, err = hc.Upsert(ctx, spec); err == nil {
				ck = &r
			}
		}
		if err == nil && pauseVoulue {
			err = hc.Pause(ctx, ck.UUID)
		}
		if err != nil {
			echec(c, err)
			continue
		}
		ajoute(Element{Type: TypeCron, Cle: c.Cle, Slug: c.Slug, Etat: etat, Detail: strings.TrimSpace(detail), URLPing: ping(ck.UUID)})
	}

	// ---- suppression des orphelins (jamais après un échec, jamais en simulation) ----
	for _, ck := range orphelins {
		e := Element{Type: TypeCheck, Cle: strings.TrimPrefix(ck.Slug, alias+"-"), Slug: ck.Slug, Etat: Orphelin}
		switch {
		case !o.SupprimerOrphelins:
			e.Detail = "absent de crons.yaml, conservé (supprimer_orphelins: false)"
		case o.DryRun:
			e.Detail = "absent de crons.yaml : serait supprimé"
		case rap.Echecs > 0:
			e.Detail = "absent de crons.yaml : suppression reportée (des crons sont en échec)"
		default:
			if err := hc.Supprimer(ctx, ck.UUID); err != nil {
				diag.Journaliser(o.Log, o.Op, "suppression d'un check de cron", ck.Slug, err, "ressource", alias)
				e.Etat, e.Detail = Echec, diag.Reduit(err, o.Op)
			} else {
				e.Etat, e.Detail = Supprime, "absent de crons.yaml"
			}
		}
		ajoute(e)
	}
	if rap.Echecs > 0 {
		return rap, fmt.Errorf("%d élément(s) en échec", rap.Echecs)
	}
	return rap, nil
}
