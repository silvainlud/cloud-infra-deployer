package crons

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"regexp"
	"sort"
	"strings"
	"time"
)

var (
	reCle         = regexp.MustCompile(`^[a-z0-9][a-z0-9-]{1,40}$`)
	reDestination = regexp.MustCompile(`^[a-z0-9][a-z0-9-]{0,30}$`)
	reAlias       = regexp.MustCompile(`^[a-z0-9-]{3,64}$`)
	reUUID        = regexp.MustCompile(`^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$`)
	reTag         = regexp.MustCompile(`^[A-Za-z0-9_.:-]{1,40}$`)
	reCanal       = regexp.MustCompile(`^[A-Za-z0-9 _.@-]{1,64}$`)
	reControl     = regexp.MustCompile(`[\x00-\x08\x0b-\x1f\x7f]`)
)

// Bornes (secondes).
const (
	GraceMin   = 60
	GraceMax   = 7 * 24 * 3600
	PeriodeMin = 60
	PeriodeMax = 365 * 24 * 3600
)

// PlanCron : un cron normalisé, sans destination ni secret.
type PlanCron struct {
	Cle         string   `json:"cle"`
	Slug        string   `json:"slug"`
	Nom         string   `json:"nom"`
	Description string   `json:"description,omitempty"`
	Cron        string   `json:"cron,omitempty"`      // cinq champs, lu dans Fuseau ; exclusif de PeriodeSec
	Fuseau      string   `json:"fuseau,omitempty"`    // IANA, avec Cron
	PeriodeSec  int      `json:"periode_s,omitempty"` // intervalle attendu entre deux pings
	GraceSec    int      `json:"grace_s"`
	Adopter     string   `json:"adopter,omitempty"` // uuid d'un check existant à reprendre
	Canaux      []string `json:"canaux,omitempty"`  // sous-ensemble des canaux du projet ; vide = tous
	Tags        []string `json:"tags,omitempty"`    // tags utilisateur (jamais ceux de la marque)
	Actif       bool     `json:"actif"`
}

// Plan : ce que l'action envoie à la gateway. La gateway le revalide entièrement.
type Plan struct {
	Version       int        `json:"version"`
	Ressource     string     `json:"ressource"` // alias de ressources.yaml
	PurgeComplete bool       `json:"purge_complete,omitempty"`
	Crons         []PlanCron `json:"crons"` // triés par clé
	SHA256        string     `json:"sha256"`
}

// Slug : identité du check dans Healthchecks, forcée à <ressource>-<clé>.
func Slug(ressource, cle string) string { return ressource + "-" + cle }

// Calculer renvoie l'empreinte du plan (JSON canonique, champ sha256 exclu).
func (p Plan) Calculer() string {
	p.SHA256 = ""
	b, _ := json.Marshal(p)
	s := sha256.Sum256(b)
	return hex.EncodeToString(s[:])
}

// Controler revalide un plan reçu champ par champ ; il ne fait confiance à rien (la gateway l'appelle sur chaque demande).
func (p Plan) Controler(maximum int) error {
	var e []string
	add := func(f string, a ...any) { e = append(e, fmt.Sprintf(f, a...)) }
	if p.Version != 1 {
		add("version %d non prise en charge (attendu 1)", p.Version)
	}
	if !reAlias.MatchString(p.Ressource) {
		add("ressource invalide")
	}
	if maximum <= 0 || maximum > MaxCrons {
		maximum = MaxCrons
	}
	if len(p.Crons) > maximum {
		add("%d cron(s) pour un maximum de %d", len(p.Crons), maximum)
	}
	cles, noms, slugs, adoptes := map[string]bool{}, map[string]bool{}, map[string]bool{}, map[string]bool{}
	for i, c := range p.Crons {
		pre := fmt.Sprintf("cron %q : ", c.Cle)
		if !reCle.MatchString(c.Cle) {
			add("cron n° %d : clé invalide (^[a-z0-9][a-z0-9-]{1,40}$)", i+1)
			continue
		}
		if i > 0 && p.Crons[i-1].Cle >= c.Cle {
			add("%scrons non triés par clé ou clé dupliquée", pre)
		}
		cles[c.Cle] = true
		if c.Slug != Slug(p.Ressource, c.Cle) {
			add("%sslug %q : %q attendu", pre, c.Slug, Slug(p.Ressource, c.Cle))
		}
		if slugs[c.Slug] {
			add("%sslug dupliqué", pre)
		}
		slugs[c.Slug] = true
		e = append(e, controlerTexte(pre+"nom", c.Nom, 1, 100)...)
		if noms[c.Nom] {
			add("%snom déjà utilisé par un autre cron", pre)
		}
		noms[c.Nom] = true
		e = append(e, controlerTexte(pre+"description", c.Description, 0, 500)...)
		switch {
		case c.Cron != "" && c.PeriodeSec != 0:
			add("%scron et période sont exclusifs", pre)
		case c.Cron != "":
			if err := ValiderExpression(c.Cron); err != nil {
				add("%s%v", pre, err)
			}
			if err := ValiderFuseau(c.Fuseau); err != nil {
				add("%s%v", pre, err)
			}
		case c.PeriodeSec != 0:
			if c.PeriodeSec < PeriodeMin || c.PeriodeSec > PeriodeMax {
				add("%spériode hors bornes (%d s à %d s)", pre, PeriodeMin, PeriodeMax)
			}
			if c.Fuseau != "" {
				add("%sfuseau sans cron", pre)
			}
		default:
			add("%scron ou période obligatoire", pre)
		}
		if c.GraceSec < GraceMin || c.GraceSec > GraceMax {
			add("%sgrâce hors bornes (%d s à %d s)", pre, GraceMin, GraceMax)
		}
		if c.Adopter != "" {
			switch {
			case !reUUID.MatchString(c.Adopter):
				add("%sadopter : uuid invalide", pre)
			case adoptes[strings.ToLower(c.Adopter)]:
				add("%sadopter : uuid déjà repris par un autre cron", pre)
			}
			adoptes[strings.ToLower(c.Adopter)] = true
		}
		if len(c.Canaux) > 10 {
			add("%s10 canaux au plus", pre)
		}
		vus := map[string]bool{}
		for _, k := range c.Canaux {
			if !reCanal.MatchString(k) || vus[k] {
				add("%scanal %q invalide ou dupliqué", pre, k)
			}
			vus[k] = true
		}
		if len(c.Tags) > 5 {
			add("%s5 tags au plus", pre)
		}
		for _, t := range c.Tags {
			switch {
			case !reTag.MatchString(t):
				add("%stag %q invalide (^[A-Za-z0-9_.:-]{1,40}$)", pre, t)
			case strings.HasPrefix(strings.ToLower(t), "cloud-infra") || strings.HasPrefix(strings.ToLower(t), PrefixeTagSource):
				add("%stag %q réservé (« cloud-infra… » et « cron-source: » sont posés par la gateway)", pre, t)
			}
		}
	}
	if p.SHA256 != p.Calculer() {
		add("sha256 : empreinte du plan incorrecte")
	}
	if len(e) > 0 {
		if len(e) > 10 {
			e = append(e[:10], fmt.Sprintf("… et %d autre(s) erreur(s)", len(e)-10))
		}
		return fmt.Errorf("plan invalide : %s", strings.Join(e, " ; "))
	}
	return nil
}

func controlerTexte(nom, v string, min, max int) []string {
	n := len([]rune(v))
	switch {
	case n < min || n > max:
		return []string{fmt.Sprintf("%s : %d à %d caractères attendus", nom, min, max)}
	case reControl.MatchString(v) || strings.ContainsAny(v, "\n\r"):
		return []string{nom + " : caractères de contrôle interdits"}
	case strings.Contains(v, "://"):
		return []string{nom + " : pas d'URL (ni de webhook)"}
	}
	return nil
}

// ValiderFuseau : nom IANA connu de la base de fuseaux.
func ValiderFuseau(z string) error {
	if z == "" || len(z) > 64 || strings.ContainsAny(z, " \\") || strings.Contains(z, "..") {
		return fmt.Errorf("fuseau %q invalide", z)
	}
	if _, err := time.LoadLocation(z); err != nil {
		return fmt.Errorf("fuseau %q inconnu (nom IANA attendu, ex. UTC ou Europe/Paris)", z)
	}
	return nil
}

// Tags : tags complets du check, marque d'abord (la gateway les pose, jamais l'appelant).
func (c PlanCron) TagsCheck(ressource string) string {
	t := []string{TagMarque, PrefixeTagSource + ressource}
	u := append([]string(nil), c.Tags...)
	sort.Strings(u)
	return strings.Join(append(t, u...), " ")
}
