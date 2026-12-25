// Package syncsauv réconcilie un plan de sauvegardes (internal/sauvegardes) avec Databasus et Healthchecks.io :
// idempotent (lit, compare, n'écrit que ce qui diffère), simulation par défaut, rapport créé / mis à jour / inchangé / orphelin.
// Les secrets viennent de l'environnement (jamais du plan) et ne sont jamais journalisés ni placés dans le rapport.
package syncsauv

import (
	"context"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"slices"
	"sort"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

// Actions d'un élément du rapport.
const (
	Cree      = "cree"
	MisAJour  = "mis_a_jour"
	Inchange  = "inchange"
	Orphelin  = "orphelin"
	Supprime  = "supprime"
	Echec     = "echec"
	SimuleCre = "cree (simulation)"
	SimuleMaj = "mis_a_jour (simulation)"
)

// Réglages fixés dans le code : choix de conception documentés dans le README.
const (
	chiffrement      = "ENCRYPTED"
	nbEssais         = 3
	modeSSL          = "disable" // réseau Docker interne ou tunnel Tailscale (WireGuard) ; à durcir par base si besoin
	periodeRetention = "THREE_MONTHS"
	baseAuthMongo    = "admin"
)

var declencheurs = []string{"BACKUP_FAILED", "BACKUP_SUCCESS"}

type Element struct {
	Type      string `json:"type"` // espace | stockage | notifier | check | base | planning (Databasus) ; depot | volume | destination | tache (Zerobyte)
	Cle       string `json:"cle"`
	Namespace string `json:"namespace,omitempty"`
	Action    string `json:"action"`
	Detail    string `json:"detail,omitempty"`
	// ProjetID : projet Healthchecks attendu (uuid déclaré dans jobs.yaml) pour un check ; le check est créé et lu avec la clé d'API de ce projet.
	ProjetID string `json:"projet_id,omitempty"`
}

type Rapport struct {
	DryRun   bool      `json:"dry_run"`
	SHA256   string    `json:"jobs_sha256"`
	Version  string    `json:"version_databasus,omitempty"`
	Elements []Element `json:"elements"`
	Echecs   int       `json:"echecs"`
	Avertir  []string  `json:"avertissements,omitempty"`
	Projets  []Projet  `json:"projets_healthchecks,omitempty"`
	// Identifiants : d'où viennent les comptes administrateurs des bases (noms de variables et de ressources, jamais de valeur).
	Identifiants []Origine `json:"identifiants_bases,omitempty"`
}

type Origine struct {
	Job     string `json:"job"`
	Origine string `json:"origine"`
}

// Projet Healthchecks d'un namespace (identifiant déclaré dans jobs.yaml, lien si le site est connu).
type Projet struct {
	Namespace string   `json:"namespace"`
	Nom       string   `json:"nom,omitempty"`
	ID        string   `json:"id"`
	Lien      string   `json:"lien,omitempty"`
	Jobs      []string `json:"jobs,omitempty"` // jobs dont le check doit se trouver dans ce projet
}

func (r *Rapport) add(e Element) {
	if e.Action == Echec {
		r.Echecs++
	}
	r.Elements = append(r.Elements, e)
}

// Compte renvoie le nombre d'éléments par action.
func (r *Rapport) Compte() map[string]int {
	m := map[string]int{}
	for _, e := range r.Elements {
		m[e.Action]++
	}
	return m
}

// Dependances : clients des deux outils (injectables pour les tests).
type Dependances struct {
	Databasus *databasus.Client
	// Zerobyte : client de l'API Zerobyte (jobs `files`) ; nil si le plan n'en contient pas.
	Zerobyte *zerobyte.Client
	// Variables lit les identifiants dans Coolify (nil = seulement les variables d'environnement DBADMIN_*).
	Variables LecteurVariables
	// HC renvoie le client Healthchecks d'un projet d'après sa clé d'API.
	HC func(cleAPI string) *healthchecks.Client
}

// Valeur lue dans Coolify ; seuls Variable et Ressource (des noms) peuvent être affichés, jamais Valeur.
type Valeur struct {
	Valeur    string
	Variable  string
	Ressource string
	Source    string // provenance Coolify : real_value ou value
	Entouree  bool   // guillemets englobants retirés
	Reference bool   // la valeur enregistrée dans Coolify est une référence (résolue si Source = real_value)
}

// LecteurVariables cherche, pour la stack d'une source, la première variable candidate présente dans la ressource Coolify
// correspondante (puis dans ses ressources associées). ErrAbsente : aucune ; une valeur masquée est une erreur explicite.
type LecteurVariables interface {
	Lire(ctx context.Context, ressources []sauvegardes.RessourceLien, candidats []string) (Valeur, error)
}

// ErrAbsente : aucune variable candidate trouvée dans les ressources Coolify de la stack.
var ErrAbsente = errors.New("variable absente")

type Options struct {
	DryRun             bool
	SupprimerOrphelins bool // seulement les checks Healthchecks portant la marque du deployer
	Env                func(string) (string, bool)
	Log                *slog.Logger // suivi pas à pas (jamais de secret) ; nil = silencieux
	Op                 string       // identifiant d'opération ajouté à chaque ligne
}

func (o Options) env(k string) string {
	f := o.Env
	if f == nil {
		f = os.LookupEnv
	}
	v, _ := f(k)
	return v
}

// SecretsManquants liste les variables d'environnement absentes (noms seulement) pour ce plan.
func SecretsManquants(p *sauvegardes.Plan, env func(string) (string, bool)) []string {
	if env == nil {
		env = os.LookupEnv
	}
	vus := map[string]bool{}
	var m []string
	exiger := func(n string) {
		if v, _ := env(n); v == "" && !vus[n] {
			vus[n] = true
			m = append(m, n)
		}
	}
	if len(p.Jobs) > 0 {
		exiger(sauvegardes.VarDatabasusEmail)
		exiger(sauvegardes.VarDatabasusMdp)
	}
	if len(p.Fichiers) > 0 {
		exiger(sauvegardes.VarZerobyteAPI)
	}
	for _, f := range p.Fichiers {
		exiger(sauvegardes.VarAPIHC(f.Namespace))
		exiger(sauvegardes.VarS3Acces(f.Stockage))
		exiger(sauvegardes.VarS3Secret(f.Stockage))
		exiger(sauvegardes.VarResticMdp(f.Stockage))
	}
	for _, j := range p.Jobs {
		exiger(sauvegardes.VarAPIHC(j.Namespace))
		exiger(sauvegardes.VarS3Acces(j.Stockage))
		exiger(sauvegardes.VarS3Secret(j.Stockage))
		// DBADMIN_<JOB>_* : repli facultatif (les identifiants viennent de Coolify) ; leur absence est signalée à l'usage.
	}
	sort.Strings(m)
	return m
}

// journal renvoie le logger de l'opération (jamais nil).
func (o Options) journal() *slog.Logger {
	l := o.Log
	if l == nil {
		l = slog.New(slog.NewTextHandler(io.Discard, nil))
	}
	if o.Op != "" {
		l = l.With("op", o.Op)
	}
	return l
}

// ajoute enregistre un élément dans le rapport et le journalise (erreur pour un échec, info sinon).
func (s *synchro) ajoute(e Element) {
	s.r.add(e)
	l := s.o.journal().With("type", e.Type, "cle", e.Cle, "namespace", e.Namespace, "action", e.Action)
	if e.ProjetID != "" {
		l = l.With("projet_id", e.ProjetID)
	}
	if e.Detail != "" {
		l = l.With("detail", e.Detail)
	}
	if e.Action == Echec {
		l.Error(emoji[e.Action] + " " + e.Type + " " + e.Cle + " en échec")
		return
	}
	l.Info(emoji[e.Action] + " " + e.Type + " " + e.Cle + " : " + e.Action)
}

type synchro struct {
	p   *sauvegardes.Plan
	d   Dependances
	o   Options
	r   *Rapport
	ctx context.Context
	// cacheIdent : identifiants déjà lus, par groupe (les jobs qui partagent un serveur ne lisent qu'une fois)
	cacheIdent map[string]paire
	// uuids : uuid du check Healthchecks de chaque job (clé du job)
	uuids map[string]string
	// creerPlannings : ZEROBYTE_CREER_PLANNINGS. false = « première étape » : dépôt restic et checks Healthchecks seulement.
	creerPlannings bool
	// retirerAnciens : ZEROBYTE_RETIRER_ANCIENS (migration : désactive, dénotifie et renomme les plannings non gérés).
	retirerAnciens bool
	// adopterDepot : ZEROBYTE_ADOPTER_DEPOT_EXISTANT.
	adopterDepot bool
	// État du retrait des anciens plannings (deux passes : collisions de noms avant la création, le reste après).
	anciensFaits, anciensEchoues map[int]bool
	anciensPris                  map[string]bool
	// volumes dont la machine (agent distant) est indisponible : leurs jobs sont signalés « non synchronisés », sans faire échouer le reste.
	agentIndispo map[string]string
}

// Synchroniser applique le plan. En simulation (DryRun), aucune écriture : seules des lectures (et la connexion).
func Synchroniser(ctx context.Context, p *sauvegardes.Plan, d Dependances, o Options) (*Rapport, error) {
	r := &Rapport{DryRun: o.DryRun, SHA256: p.SHA256}
	if manquants := SecretsManquants(p, o.Env); len(manquants) > 0 {
		return r, fmt.Errorf("variables d'environnement absentes : %s", strings.Join(manquants, ", "))
	}
	// Une même clé d'API pour deux namespaces rangerait les checks de l'un dans le projet de l'autre : refus avant toute écriture (noms seulement).
	vues := map[string]string{}
	for _, ns := range p.Namespaces {
		nom := sauvegardes.VarAPIHC(ns.Cle)
		v := o.env(nom)
		if v == "" {
			continue
		}
		if autre, dup := vues[v]; dup {
			return r, fmt.Errorf("%s et %s contiennent la même clé d'API Healthchecks : chaque namespace doit avoir la clé de son propre projet", autre, nom)
		}
		vues[v] = nom
	}
	creer, retirer := true, false
	if len(p.Fichiers) > 0 {
		var err error
		if creer, err = sauvegardes.CreerPlannings(o.Env); err != nil {
			return r, err
		}
		if retirer, err = sauvegardes.RetirerAnciens(o.Env); err != nil {
			return r, err
		}
		if retirer && !creer {
			return r, fmt.Errorf("%s=true avec %s=false refusé : on couperait les anciennes sauvegardes sans que les nouvelles existent", sauvegardes.VarRetirerAnciens, sauvegardes.VarCreerPlannings)
		}
	}
	adopter := false
	if len(p.Fichiers) > 0 {
		var err error
		if adopter, err = sauvegardes.AdopterDepotExistant(o.Env); err != nil {
			return r, err
		}
	}
	s := &synchro{p: p, d: d, o: o, r: r, ctx: ctx, creerPlannings: creer, retirerAnciens: retirer, adopterDepot: adopter}
	lg := o.journal()
	mode := "application"
	if o.DryRun {
		mode = "simulation"
	}
	lg.Info("🚀 synchronisation des sauvegardes", "mode", mode, "jobs", len(p.Jobs), "fichiers", len(p.Fichiers), "namespaces", len(p.Namespaces), "orphelins_supprimes", o.SupprimerOrphelins)
	if len(p.Fichiers) > 0 && d.Zerobyte == nil {
		return r, errors.New("le plan contient des jobs `files` mais aucun client Zerobyte n'est configuré (zerobyte_url de ressources.yaml)")
	}
	var espaces []databasus.Espace
	if len(p.Jobs) > 0 {
		lg.Info("🔐 connexion à Databasus", "url", p.DatabasusURL)
		if err := d.Databasus.Connexion(ctx, o.env(sauvegardes.VarDatabasusEmail), o.env(sauvegardes.VarDatabasusMdp)); err != nil {
			journaliserArret(lg, ctx, o.Op, "connexion à Databasus", err)
			return r, err
		}
		if v, err := d.Databasus.Version(ctx); err == nil {
			r.Version = v
			lg.Info("🗄️ Databasus joint", "version", v)
			if v != databasus.VersionCiblee {
				r.Avertir = append(r.Avertir, fmt.Sprintf("Databasus %s : le contrat de l'API est figé sur %s (vérifier les tests de contrat avant de monter de version)", v, databasus.VersionCiblee))
			}
		}
		var err error
		if espaces, err = d.Databasus.ListerEspaces(ctx); err != nil {
			journaliserArret(lg, ctx, o.Op, "liste des workspaces Databasus", err)
			return r, err
		}
	}
	for _, ns := range p.Namespaces {
		jobs, fichiers := s.jobsDe(ns.Cle), s.fichiersDe(ns.Cle)
		if len(jobs)+len(fichiers) == 0 {
			continue
		}
		lg.Info("📦 namespace "+ns.Cle, "jobs", len(jobs), "fichiers", len(fichiers))
		lg.Info("🩺 Healthchecks.io", "namespace", ns.Cle)
		var cks []checkJob
		for _, j := range jobs {
			cks = append(cks, checkDeJob(j))
		}
		for _, f := range fichiers {
			cks = append(cks, checkDeFichier(f))
		}
		s.checks(ns, cks)
		if len(jobs) > 0 {
			lg.Info("🗄️ Databasus", "namespace", ns.Cle)
			s.databasus(ns, jobs, espaces)
		}
	}
	if len(p.Fichiers) > 0 {
		lg.Info("📁 Zerobyte", "url", p.ZerobyteURL)
		s.zerobyte()
	}
	for _, a := range r.Avertir {
		lg.Warn("⚠️ " + a)
	}
	if ctx.Err() != nil {
		journaliserArret(lg, ctx, o.Op, "délai global dépassé pendant la synchronisation", ctx.Err())
	}
	lg.Info("🏁 synchronisation terminée", "bilan", r.Compte(), "echecs", r.Echecs)
	if r.Echecs > 0 {
		return r, fmt.Errorf("%d élément(s) en échec", r.Echecs)
	}
	return r, nil
}

func (s *synchro) jobsDe(ns string) []sauvegardes.JobPlan {
	var o []sauvegardes.JobPlan
	for _, j := range s.p.Jobs {
		if j.Namespace == ns {
			o = append(o, j)
		}
	}
	return o
}

func (s *synchro) fichiersDe(ns string) []sauvegardes.FichierPlan {
	var o []sauvegardes.FichierPlan
	for _, f := range s.p.Fichiers {
		if f.Namespace == ns {
			o = append(o, f)
		}
	}
	return o
}

func (s *synchro) echec(typ, cle, ns string, err error) {
	// Les erreurs des clients ne contiennent ni corps de requête ni secret.
	// Cause technique (délai, réseau, réponse d'une API) : détail complet dans les journaux de la gateway, résumé court pour l'appelant.
	// Erreur de configuration : détail conservé, il est actionnable.
	diag.Journaliser(s.o.Log, s.o.Op, "synchronisation "+typ, cle, err, "namespace", ns, "delai_global", s.ctx.Err() != nil)
	s.ajoute(Element{Type: typ, Cle: cle, Namespace: ns, Action: Echec, Detail: diag.Reduit(err, s.o.Op)})
}

func (s *synchro) simule(cree bool) string {
	switch {
	case cree && s.o.DryRun:
		return SimuleCre
	case cree:
		return Cree
	case s.o.DryRun:
		return SimuleMaj
	}
	return MisAJour
}

// ---- Healthchecks.io ----

// checkJob : ce que Healthchecks doit connaître d'un job, qu'il soit `database` (ping par webhook Databasus) ou `files` (ping par destination Zerobyte).
type checkJob struct {
	Cle, Slug, Nom, Cron, Tz string
	GraceSec                 int
	Canaux                   []sauvegardes.CanalAlerte
	CanauxDefinis            bool
	Fichiers                 bool
}

func checkDeJob(j sauvegardes.JobPlan) checkJob {
	return checkJob{Cle: j.Cle, Slug: j.Slug, Nom: nomCheck(j), Cron: cronLocal(j), Tz: fuseauDe(j), GraceSec: j.GraceSec, Canaux: j.Canaux, CanauxDefinis: j.CanauxDefinis}
}

func checkDeFichier(f sauvegardes.FichierPlan) checkJob {
	tz := f.Fuseau
	if tz == "" {
		tz = "UTC"
	}
	return checkJob{Cle: f.Cle, Slug: f.Slug, Nom: f.Nom, Cron: f.Cron, Tz: tz, GraceSec: f.GraceSec, Canaux: f.Canaux, CanauxDefinis: f.CanauxDefinis, Fichiers: true}
}

// nomCheck : le libellé `nom` du job (ancien format « Sauvegarde <clé> » si le plan n'en porte pas).
func nomCheck(j sauvegardes.JobPlan) string {
	if j.Nom != "" {
		return j.Nom
	}
	return "Sauvegarde " + j.Cle
}

// resoudreCanaux apparie chaque canal voulu (nom exact ET type) à une intégration du projet et renvoie leurs identifiants.
// Un canal absent, ambigu ou d'un autre type est une erreur : mieux vaut ne pas créer de check qu'en créer un sans alerte.
// L'API ne crée pas d'intégration : le message donne la marche à suivre manuelle.
func resoudreCanaux(voulus []sauvegardes.CanalAlerte, dispo []healthchecks.Canal, projet string) (string, error) {
	vus := map[string]bool{}
	var ids []string
	for _, v := range voulus {
		if v.ID != "" { // identifié par son id : doit exister dans CE projet et avoir le type déclaré
			var c *healthchecks.Canal
			for i := range dispo {
				if strings.EqualFold(dispo[i].ID, v.ID) {
					c = &dispo[i]
				}
			}
			switch {
			case c == nil:
				return "", fmt.Errorf("canal %s introuvable dans le projet « %s » : clé API du mauvais projet ?", v.ID, projet)
			case !strings.EqualFold(c.Kind, v.Type):
				return "", fmt.Errorf("canal %s du projet « %s » : type %q, %q attendu dans jobs.yaml", v.ID, projet, c.Kind, v.Type)
			}
			if !vus[c.ID] {
				vus[c.ID] = true
				ids = append(ids, c.ID)
			}
			continue
		}
		var trouves, memeNom, memeType []healthchecks.Canal
		for _, c := range dispo {
			bonNom, bonType := c.Name == v.Nom, strings.EqualFold(c.Kind, v.Type)
			switch {
			case bonNom && bonType:
				trouves = append(trouves, c)
			case bonNom:
				memeNom = append(memeNom, c)
			case bonType:
				memeType = append(memeType, c)
			}
		}
		switch len(trouves) {
		case 0:
			msg := fmt.Sprintf("intégration « %s » (type %s) introuvable dans le projet Healthchecks « %s »", v.Nom, v.Type, projet)
			if len(memeNom) > 0 {
				msg += fmt.Sprintf(" : une intégration de ce nom existe mais son type est %q", memeNom[0].Kind)
			} else if len(memeType) > 0 {
				var noms []string
				for _, c := range memeType {
					n := c.Name
					if n == "" {
						n = "(sans nom)"
					}
					noms = append(noms, "« "+n+" »")
				}
				msg += fmt.Sprintf(" : intégrations de type %s présentes : %s", v.Type, strings.Join(noms, ", "))
			}
			return "", fmt.Errorf("%s. À faire dans Healthchecks (l'API ne crée pas les intégrations) : projet « %s » → Integrations → Add Integration → %s, puis donnez-lui le nom exact « %s » (ou corrigez le nom dans jobs.yaml)", msg, projet, v.Type, v.Nom)
		case 1:
			if id := trouves[0].ID; !vus[id] {
				vus[id] = true
				ids = append(ids, id)
			}
		default:
			return "", fmt.Errorf("intégration « %s » (type %s) ambiguë dans le projet « %s » (%d correspondances) : renommez-en pour que le nom soit unique", v.Nom, v.Type, projet, len(trouves))
		}
	}
	sort.Strings(ids)
	return strings.Join(ids, ","), nil
}

// noterUUID : l'uuid du check, rangé par slug (les clés de job de `database` et de `files` peuvent être identiques, pas les slugs).
func (s *synchro) noterUUID(j checkJob, uuid string) {
	if uuid == "" {
		return
	}
	if s.uuids == nil {
		s.uuids = map[string]string{}
	}
	s.uuids[j.Slug] = uuid
}

func specCheck(ns sauvegardes.NamespacePlan, j checkJob) healthchecks.Spec {
	spec := healthchecks.Spec{
		Name: j.Nom, Slug: j.Slug,
		Tags:     healthchecks.TagGere + " databasus " + ns.Cle,
		Desc:     "Géré par cloud-infra-deployer d'après jobs.yaml : ne pas modifier à la main",
		Schedule: j.Cron, Tz: j.Tz, GraceSec: j.GraceSec, Methods: "POST",
		FilterHTTPBody: true, SuccessKw: healthchecks.MotSucces, FailureKw: healthchecks.MotEchec,
	}
	if j.Fichiers {
		// Zerobyte envoie un message libre (destination « generic ») : pas de filtre sur le corps, le succès est un ping simple, l'échec un ping /fail.
		spec.Tags = healthchecks.TagGere + " zerobyte " + ns.Cle
		spec.Methods, spec.FilterHTTPBody, spec.SuccessKw, spec.FailureKw = "", false, "", ""
	}
	return spec
}

func (s *synchro) checks(ns sauvegardes.NamespacePlan, jobs []checkJob) {
	hc := s.d.HC(s.o.env(sauvegardes.VarAPIHC(ns.Cle)))
	projet := ns.ProjetHC
	if projet == "" {
		projet = ns.Nom
	}
	if ns.ProjetHCID != "" {
		p := Projet{Namespace: ns.Cle, Nom: projet, ID: ns.ProjetHCID}
		if s.p.HCSiteURL != "" {
			p.Lien = s.p.HCSiteURL + "/projects/" + ns.ProjetHCID + "/checks/"
		}
		for _, j := range jobs {
			p.Jobs = append(p.Jobs, j.Cle)
		}
		s.r.Projets = append(s.r.Projets, p)
		s.o.journal().Info("🩺 projet Healthchecks", "namespace", ns.Cle, "projet", projet, "id", p.ID, "lien", p.Lien, "jobs", strings.Join(p.Jobs, ","), "cle_api", sauvegardes.VarAPIHC(ns.Cle))
	}
	var canaux []healthchecks.Canal
	sansCanal := 0
	for _, j := range jobs {
		if len(j.Canaux) == 0 {
			sansCanal++
		}
		if len(j.Canaux) > 0 {
			var err error
			if canaux, err = hc.Canaux(s.ctx); err != nil {
				s.echec("check", "(canaux)", ns.Cle, err)
				return
			}
			break
		}
	}
	if sansCanal > 0 {
		msg := fmt.Sprintf("namespace %s : %d job(s) sans canal d'alerte : les échecs ne seront pas notifiés", ns.Cle, sansCanal)
		s.r.Avertir = append(s.r.Avertir, msg)
		s.o.journal().Warn("⚠️ "+msg, "namespace", ns.Cle)
	}
	voulus := map[string]bool{}
	for _, j := range jobs {
		voulus[j.Slug] = true
		spec := specCheck(ns, j)
		if j.CanauxDefinis { // clé absente : champ « channels » non envoyé, canaux d'un check existant inchangés ; liste vide : canaux retirés
			ids, err := resoudreCanaux(j.Canaux, canaux, projet)
			if err != nil {
				s.echec("check", j.Slug, ns.Cle, err)
				continue
			}
			spec.Channels, spec.ChannelsSet = ids, true
		}
		ck, err := hc.Lire(s.ctx, j.Slug)
		if err != nil {
			s.echec("check", j.Slug, ns.Cle, err)
			continue
		}
		if ck != nil && ck.APourTag(healthchecks.TagCrons) {
			s.echec("check", j.Slug, ns.Cle, fmt.Errorf("le check de ce slug appartient aux crons applicatifs (tag %s) : jamais écrasé par les sauvegardes", healthchecks.TagCrons))
			continue
		}
		switch {
		case ck == nil:
			if !s.o.DryRun {
				nouveau, _, err := hc.Upsert(s.ctx, spec)
				if err != nil {
					s.echec("check", j.Slug, ns.Cle, err)
					continue
				}
				s.noterUUID(j, nouveau.UUID)
			}
			s.ajoute(Element{ProjetID: ns.ProjetHCID, Type: "check", Cle: j.Slug, Namespace: ns.Cle, Action: s.simule(true), Detail: detailCanaux(spec, s.o.DryRun)})
		default:
			s.noterUUID(j, ck.UUID)
			if d := spec.Differences(*ck); len(d) > 0 {
				if !s.o.DryRun {
					if _, _, err := hc.Upsert(s.ctx, spec); err != nil {
						s.echec("check", j.Slug, ns.Cle, err)
						continue
					}
				}
				s.ajoute(Element{ProjetID: ns.ProjetHCID, Type: "check", Cle: j.Slug, Namespace: ns.Cle, Action: s.simule(false), Detail: strings.Join(d, ", ") + func() string {
					if x := detailCanaux(spec, s.o.DryRun); x != "" && slices.Contains(d, "channels") {
						return " ; " + x
					}
					return ""
				}()})
			} else {
				s.ajoute(Element{ProjetID: ns.ProjetHCID, Type: "check", Cle: j.Slug, Namespace: ns.Cle, Action: Inchange})
			}
		}
	}
	tous, err := hc.Lister(s.ctx)
	if err != nil {
		s.echec("check", "(liste)", ns.Cle, err)
		return
	}
	for _, ck := range tous {
		if voulus[ck.Slug] || !ck.Gere() || ck.APourTag(healthchecks.TagCrons) {
			continue // jamais un check des crons applicatifs, même s'il portait aussi la marque des sauvegardes
		}
		e := Element{ProjetID: ns.ProjetHCID, Type: "check", Cle: ck.Slug, Namespace: ns.Cle, Action: Orphelin, Detail: "marqué cloud-infra-deployer, absent de jobs.yaml"}
		malRange := false
		if autre := s.namespaceDuSlug(ck.Slug); autre != "" && autre != ns.Cle {
			malRange = true // jamais supprimé automatiquement : à déplacer ou supprimer à la main après vérification
			// check rangé dans le projet d'un autre namespace que celui de son job
			e.Detail = fmt.Sprintf("mal rangé : le job de ce slug appartient au namespace %s, ce check est dans le projet du namespace %s", autre, ns.Cle)
			msg := fmt.Sprintf("check %q : %s", ck.Slug, e.Detail)
			s.r.Avertir = append(s.r.Avertir, msg)
			s.o.journal().Warn("⚠️ "+msg, "namespace", ns.Cle, "projet_id", ns.ProjetHCID)
		} else if autre == "" {
			msg := fmt.Sprintf("check %q du projet du namespace %s : marqué cloud-infra-deployer mais sans job dans jobs.yaml (orphelin)", ck.Slug, ns.Cle)
			s.r.Avertir = append(s.r.Avertir, msg)
		}
		if s.o.SupprimerOrphelins && !s.o.DryRun && !malRange {
			if err := hc.Supprimer(s.ctx, ck.UUID); err != nil {
				s.echec("check", ck.Slug, ns.Cle, err)
				continue
			}
			e.Action = Supprime
		}
		s.ajoute(e)
	}
}

// ---- Databasus ----

func prefixeS3(st sauvegardes.StockagePlan, ns string) string {
	return strings.Trim(strings.Trim(st.Prefix, "/")+"/"+ns, "/")
}

func (s *synchro) stockage(ns sauvegardes.NamespacePlan, ws string, cle string, liste []databasus.Stockage) (id string, ok bool) {
	var plan *sauvegardes.StockagePlan
	for i := range s.p.Stockages {
		if s.p.Stockages[i].Cle == cle {
			plan = &s.p.Stockages[i]
		}
	}
	if plan == nil {
		s.echec("stockage", cle, ns.Cle, errors.New("stockage absent du plan"))
		return "", false
	}
	voulu := databasus.StockageS3{Type: "S3", S3Bucket: plan.Bucket, S3Region: plan.Region, S3Endpoint: plan.Endpoint,
		S3Prefix: prefixeS3(*plan, ns.Cle), IsVirtualHostedStyle: !plan.PathStyle}
	var existant *databasus.Stockage
	for i := range liste {
		if liste[i].Name == cle {
			existant = &liste[i]
		}
	}
	avecCles := voulu
	avecCles.S3AccessKey, avecCles.S3SecretKey = s.o.env(sauvegardes.VarS3Acces(cle)), s.o.env(sauvegardes.VarS3Secret(cle))
	if existant == nil {
		id = "(à créer)"
		if !s.o.DryRun && ws != "" {
			st, err := s.d.Databasus.CreerStockage(s.ctx, ws, cle, avecCles)
			if err != nil {
				s.echec("stockage", cle, ns.Cle, err)
				return "", false
			}
			id = st.ID
		}
		s.ajoute(Element{Type: "stockage", Cle: cle, Namespace: ns.Cle, Action: s.simule(true)})
		return id, true
	}
	got := existant.Settings
	var d []string
	for _, c := range []struct {
		n    string
		a, b any
	}{{"bucket", got.S3Bucket, voulu.S3Bucket}, {"region", got.S3Region, voulu.S3Region}, {"endpoint", got.S3Endpoint, voulu.S3Endpoint},
		{"prefix", got.S3Prefix, voulu.S3Prefix}, {"virtual-hosted", got.IsVirtualHostedStyle, voulu.IsVirtualHostedStyle}} {
		if c.a != c.b {
			d = append(d, c.n)
		}
	}
	if len(d) == 0 {
		s.ajoute(Element{Type: "stockage", Cle: cle, Namespace: ns.Cle, Action: Inchange})
		return existant.ID, true
	}
	if !s.o.DryRun {
		if _, err := s.d.Databasus.MajStockage(s.ctx, existant.ID, cle, avecCles); err != nil {
			s.echec("stockage", cle, ns.Cle, err)
			return "", false
		}
	}
	s.ajoute(Element{Type: "stockage", Cle: cle, Namespace: ns.Cle, Action: s.simule(false), Detail: strings.Join(d, ", ")})
	return existant.ID, true
}

func nomNotifier(j sauvegardes.JobPlan) string { return "ping-" + j.Slug }

// urlPing : <domaine de ping>/<uuid du check>. L'uuid est renvoyé par Healthchecks (création ou lecture du check) : aucune clé de
// ping n'est nécessaire. L'URL reste valable tant que le check existe ; un check recréé change d'uuid et le webhook est mis à jour à la
// synchronisation suivante. Vide si le check n'existe pas encore (simulation).
func (s *synchro) urlPing(j sauvegardes.JobPlan) string {
	u := s.uuids[j.Slug]
	if u == "" {
		return ""
	}
	return s.p.HCPingURL + "/" + u
}

func webhookVoulu(url string) databasus.Webhook {
	cats := []string{"BACKUP_FAILED", "BACKUP_SUCCESS"}
	return databasus.Webhook{Type: "WEBHOOK", WebhookURL: url, WebhookMethod: "POST",
		BodyTemplate: `{"heading":"{{heading}}","message":"{{message}}"}`, Headers: []databasus.EnteteWebhook{}, AcceptedCategories: cats}
}

func memesChaines(a, b []string) bool {
	a, b = append([]string{}, a...), append([]string{}, b...)
	sort.Strings(a)
	sort.Strings(b)
	return strings.Join(a, "\x00") == strings.Join(b, "\x00")
}

func (s *synchro) notifier(ns sauvegardes.NamespacePlan, ws string, j sauvegardes.JobPlan, liste []databasus.Notifier) (id string, ok bool) {
	nom := nomNotifier(j)
	url := s.urlPing(j)
	if url == "" && !s.o.DryRun {
		s.echec("notifier", nom, ns.Cle, errors.New("uuid du check Healthchecks inconnu : le check n'a pas pu être créé ou lu (voir l'élément check)"))
		return "", false
	}
	voulu := webhookVoulu(url)
	var ex *databasus.Notifier
	for i := range liste {
		if liste[i].Name == nom {
			ex = &liste[i]
		}
	}
	if ex == nil {
		id = "(à créer)"
		if !s.o.DryRun && ws != "" {
			n, err := s.d.Databasus.CreerNotifier(s.ctx, ws, nom, voulu)
			if err != nil {
				s.echec("notifier", nom, ns.Cle, err)
				return "", false
			}
			id = n.ID
		}
		s.ajoute(Element{Type: "notifier", Cle: nom, Namespace: ns.Cle, Action: s.simule(true)})
		return id, true
	}
	g := ex.Settings
	var d []string
	if url != "" && g.WebhookURL != voulu.WebhookURL {
		d = append(d, "url")
	}
	if g.WebhookMethod != voulu.WebhookMethod {
		d = append(d, "méthode")
	}
	if g.BodyTemplate != voulu.BodyTemplate {
		d = append(d, "corps")
	}
	if len(g.Headers) != 0 {
		d = append(d, "en-têtes")
	}
	if !memesChaines(g.AcceptedCategories, voulu.AcceptedCategories) {
		d = append(d, "catégories")
	}
	if len(d) == 0 {
		s.ajoute(Element{Type: "notifier", Cle: nom, Namespace: ns.Cle, Action: Inchange})
		return ex.ID, true
	}
	if !s.o.DryRun {
		if _, err := s.d.Databasus.MajNotifier(s.ctx, ex.ID, nom, voulu); err != nil {
			s.echec("notifier", nom, ns.Cle, err)
			return "", false
		}
	}
	s.ajoute(Element{Type: "notifier", Cle: nom, Namespace: ns.Cle, Action: s.simule(false), Detail: strings.Join(d, ", ")})
	return ex.ID, true
}

func (s *synchro) nomBase(j sauvegardes.JobPlan) string { return j.Base }

// nomJob : nom de la base dans l'espace Databasus (le libellé `nom` du job ; la clé pour un plan d'avant la v2).
func nomJob(j sauvegardes.JobPlan) string {
	if j.Nom != "" {
		return j.Nom
	}
	return j.Cle
}

func reglagesBase(j sauvegardes.JobPlan, base, user, mdp string) databasus.ReglagesBase {
	r := databasus.ReglagesBase{Host: j.Hote, Port: j.Port, Username: user, Password: mdp, Database: base, CPUCount: 1}
	if j.Type == "mongodb" {
		r.Type, r.AuthDatabase, r.IsDirectConnection = "MONGODB", baseAuthMongo, j.ConnexionDirecte
		if j.AuthDatabase != "" {
			r.AuthDatabase = j.AuthDatabase
		}
	} else {
		r.Type, r.SSLMode = "POSTGRES_LOGICAL", modeSSL
	}
	return r
}

func (s *synchro) base(ns sauvegardes.NamespacePlan, ws string, j sauvegardes.JobPlan, notifierID string, liste []databasus.Base) (id string, existe, ok bool) {
	base := s.nomBase(j)
	nom := nomJob(j)
	var ex *databasus.Base
	for i := range liste { // nom du job (`nom`), sinon ancien nom (clé du job) : renommé à la synchronisation
		if liste[i].Name == nom {
			ex = &liste[i]
		}
	}
	if ex == nil && nom != j.Cle {
		for i := range liste {
			if liste[i].Name == j.Cle {
				ex = &liste[i]
			}
		}
	}
	compteLimite := func() (string, string, string, error) {
		user, mdp, err := s.identifiants(j)
		if err != nil {
			return "", "", "", err
		}
		s.o.journal().Info("🗄️ base "+j.Cle+" : hôte fourni à Databasus", "hote_port", fmt.Sprintf("%s:%d", j.Hote, j.Port), "chemin", j.Chemin, "namespace", j.Namespace)
		admin := reglagesBase(j, base, user, mdp)
		if j.CompteLectureSeule != "creer" {
			return admin.Username, admin.Password, "compte administrateur conservé (compte_lecture_seule: utiliser_existant)", nil
		}
		v, err := s.d.Databasus.VerifierCompteLimite(s.ctx, ws, admin)
		if err != nil {
			return "", "", "", s.annoterAuth(j, user, err)
		}
		if !v.IsAdvisable {
			return admin.Username, admin.Password, "le compte fourni est déjà limité", nil
		}
		c, err := s.d.Databasus.CreerCompteLimite(s.ctx, ws, admin)
		if err != nil {
			return "", "", "", s.annoterAuth(j, user, err)
		}
		return c.Username, c.Password, "compte en lecture seule créé", nil
	}
	notifiers := []string{}
	if notifierID != "" && !strings.HasPrefix(notifierID, "(") {
		notifiers = []string{notifierID}
	}
	if ex == nil {
		id = "(à créer)"
		detail := "compte en lecture seule à créer"
		if !s.o.DryRun && ws != "" && !strings.HasPrefix(ws, "(") && (notifierID == "" || !strings.HasPrefix(notifierID, "(")) {
			u, m, d, err := compteLimite()
			if err != nil {
				s.echec("base", j.Cle, ns.Cle, err)
				return "", false, false
			}
			b, err := s.d.Databasus.CreerBase(s.ctx, ws, nom, reglagesBase(j, base, u, m), notifiers)
			if err != nil {
				s.echec("base", j.Cle, ns.Cle, s.annoterAuth(j, u, err))
				return "", false, false
			}
			id, detail = b.ID, d
		}
		s.ajoute(Element{Type: "base", Cle: j.Cle, Namespace: ns.Cle, Action: s.simule(true), Detail: detail})
		return id, false, true
	}
	g := ex.Settings
	var d []string
	if ex.Name != nom {
		d = append(d, "nom")
	}
	if g.Host != j.Hote {
		d = append(d, "hôte")
	}
	if g.Port != j.Port {
		d = append(d, "port")
	}
	if g.Database != base {
		d = append(d, "base")
	}
	if !memesChaines(ex.NotifierIDs, notifiers) {
		d = append(d, "notifiers")
	}
	if len(d) == 0 {
		s.ajoute(Element{Type: "base", Cle: j.Cle, Namespace: ns.Cle, Action: Inchange})
		return ex.ID, true, true
	}
	if !s.o.DryRun {
		user, mdp := g.Username, "" // même adresse : le serveur conserve le mot de passe stocké
		if g.Host != j.Hote || g.Port != j.Port {
			u, m, _, err := compteLimite() // autre adresse : le secret doit être renvoyé, donc un nouveau compte
			if err != nil {
				s.echec("base", j.Cle, ns.Cle, err)
				return "", true, false
			}
			user, mdp = u, m
		}
		if _, err := s.d.Databasus.MajBase(s.ctx, ex.ID, nom, reglagesBase(j, base, user, mdp), notifiers); err != nil {
			s.echec("base", j.Cle, ns.Cle, s.annoterAuth(j, user, err))
			return "", true, false
		}
	}
	s.ajoute(Element{Type: "base", Cle: j.Cle, Namespace: ns.Cle, Action: s.simule(false), Detail: strings.Join(d, ", ")})
	return ex.ID, true, true
}

func configVoulue(j sauvegardes.JobPlan, storageID string) databasus.ConfigSauvegarde {
	r := j.Retention
	return databasus.ConfigSauvegarde{IsBackupsEnabled: true, StorageID: &storageID, Encryption: chiffrement,
		Settings: databasus.ReglagesSauvegarde{Type: "LOGICAL", Schedule: databasus.Planning{Type: "CRON", CronExpression: j.Cron},
			IsRetryIfFailed: true, MaxFailedTriesCount: nbEssais, NotificationTriggers: declencheurs,
			Retention: databasus.RetentionGFS{Policy: "GFS", Period: periodeRetention, Count: 7,
				GFSHours: r.Horaires, GFSDays: r.Quotidiennes, GFSWeeks: r.Hebdomadaires, GFSMonths: r.Mensuelles, GFSYears: r.Annuelles}}}
}

func differencesConfig(g, v databasus.ConfigSauvegarde) []string {
	var d []string
	if g.IsBackupsEnabled != v.IsBackupsEnabled {
		d = append(d, "activation")
	}
	if g.StorageID == nil || v.StorageID == nil || *g.StorageID != *v.StorageID {
		d = append(d, "stockage")
	}
	if g.Encryption != v.Encryption {
		d = append(d, "chiffrement")
	}
	gs, vs := g.Settings, v.Settings
	if gs.Type != vs.Type || gs.Schedule.Type != vs.Schedule.Type || gs.Schedule.CronExpression != vs.Schedule.CronExpression {
		d = append(d, "planning")
	}
	gr, vr := gs.Retention, vs.Retention
	if gr.Policy != vr.Policy || gr.GFSHours != vr.GFSHours || gr.GFSDays != vr.GFSDays || gr.GFSWeeks != vr.GFSWeeks || gr.GFSMonths != vr.GFSMonths || gr.GFSYears != vr.GFSYears {
		d = append(d, "rétention")
	}
	if gs.IsRetryIfFailed != vs.IsRetryIfFailed || gs.MaxFailedTriesCount != vs.MaxFailedTriesCount {
		d = append(d, "reprises")
	}
	if !memesChaines(gs.NotificationTriggers, vs.NotificationTriggers) {
		d = append(d, "notifications")
	}
	return d
}

func (s *synchro) planning(ns sauvegardes.NamespacePlan, j sauvegardes.JobPlan, baseID, storageID string, baseExistait bool) {
	voulu := configVoulue(j, storageID)
	var differences []string
	if baseExistait && !strings.HasPrefix(baseID, "(") && !strings.HasPrefix(storageID, "(") {
		g, err := s.d.Databasus.LireConfigSauvegarde(s.ctx, baseID)
		if err != nil {
			s.echec("planning", j.Cle, ns.Cle, err)
			return
		}
		differences = differencesConfig(g, voulu)
		if len(differences) == 0 {
			s.ajoute(Element{Type: "planning", Cle: j.Cle, Namespace: ns.Cle, Action: Inchange})
			return
		}
	}
	creation := !baseExistait
	if baseExistait && strings.HasPrefix(storageID, "(") {
		differences = []string{"stockage"}
	}
	if !s.o.DryRun && !strings.HasPrefix(baseID, "(") && !strings.HasPrefix(storageID, "(") {
		if _, err := s.d.Databasus.EnregistrerConfigSauvegarde(s.ctx, baseID, voulu); err != nil {
			s.echec("planning", j.Cle, ns.Cle, err)
			return
		}
	}
	s.ajoute(Element{Type: "planning", Cle: j.Cle, Namespace: ns.Cle, Action: s.simule(creation), Detail: strings.Join(differences, ", ")})
}

// nomWS : nom du workspace Databasus du namespace (champ workspace, sinon nom).
func nomWS(ns sauvegardes.NamespacePlan) string {
	if ns.Workspace != "" {
		return ns.Workspace
	}
	return ns.Nom
}

func (s *synchro) databasus(ns sauvegardes.NamespacePlan, jobs []sauvegardes.JobPlan, espaces []databasus.Espace) {
	ws := ""
	for _, e := range espaces {
		if e.Name == nomWS(ns) {
			ws = e.ID
		}
	}
	if ws == "" {
		ws = "(à créer)"
		if !s.o.DryRun {
			e, err := s.d.Databasus.CreerEspace(s.ctx, nomWS(ns))
			if err != nil {
				s.echec("espace", nomWS(ns), ns.Cle, err)
				return
			}
			ws = e.ID
		}
		s.ajoute(Element{Type: "espace", Cle: nomWS(ns), Namespace: ns.Cle, Action: s.simule(true)})
	} else {
		s.ajoute(Element{Type: "espace", Cle: nomWS(ns), Namespace: ns.Cle, Action: Inchange})
	}
	var stockages []databasus.Stockage
	var notifiers []databasus.Notifier
	var bases []databasus.Base
	if !strings.HasPrefix(ws, "(") {
		var err error
		if stockages, err = s.d.Databasus.ListerStockages(s.ctx, ws); err != nil {
			s.echec("stockage", "(liste)", ns.Cle, err)
			return
		}
		if notifiers, err = s.d.Databasus.ListerNotifiers(s.ctx, ws); err != nil {
			s.echec("notifier", "(liste)", ns.Cle, err)
			return
		}
		if bases, err = s.d.Databasus.ListerBases(s.ctx, ws); err != nil {
			s.echec("base", "(liste)", ns.Cle, err)
			return
		}
	}
	idStock := map[string]string{}
	for _, j := range jobs {
		if _, vu := idStock[j.Stockage]; !vu {
			if id, ok := s.stockage(ns, ws, j.Stockage, stockages); ok {
				idStock[j.Stockage] = id
			} else {
				idStock[j.Stockage] = ""
			}
		}
	}
	voulus := map[string]bool{}
	for _, j := range jobs {
		voulus[j.Cle], voulus[nomJob(j)] = true, true
		if s.nomBase(j) == "" {
			s.echec("base", j.Cle, ns.Cle, errors.New("nom de la base absent du plan (base: obligatoire dans jobs.yaml)"))
			continue
		}
		nid, ok := s.notifier(ns, ws, j, notifiers)
		if !ok {
			continue
		}
		bid, existait, ok := s.base(ns, ws, j, nid, bases)
		if !ok {
			continue
		}
		if sid := idStock[j.Stockage]; sid == "" {
			s.echec("planning", j.Cle, ns.Cle, errors.New("stockage indisponible"))
		} else {
			s.planning(ns, j, bid, sid, existait)
		}
	}
	for _, b := range bases {
		if !voulus[b.Name] {
			s.ajoute(Element{Type: "base", Cle: b.Name, Namespace: ns.Cle, Action: Orphelin, Detail: "présente dans l'espace Databasus, absente de jobs.yaml (jamais supprimée par le deployer)"})
		}
	}
}

type paire struct{ user, mdp, origine string }

// identifiants renvoie le compte administrateur du job : variables d'environnement DBADMIN_<JOB>_* si elles sont toutes les deux
// présentes (repli), sinon variables de la ressource Coolify de la stack de la source (convention par moteur), sinon erreur.
// Une valeur lue n'est jamais journalisée ; seule l'origine (noms de variables et de ressources) l'est.
func (s *synchro) identifiants(j sauvegardes.JobPlan) (string, string, error) {
	lg := s.o.journal()
	if u, m := s.o.env(sauvegardes.VarAdminUser(j.Cle)), s.o.env(sauvegardes.VarAdminMdp(j.Cle)); u != "" && m != "" {
		s.origine(j, "variables DBADMIN_"+strings.ToUpper(strings.NewReplacer("-", "_").Replace(j.Cle))+"_* de la gateway (repli)", "")
		return u, m, nil
	}
	if s.d.Variables == nil {
		return "", "", fmt.Errorf("identifiants de la base absents : aucune lecture Coolify configurée (sauvegardes.ressources de ressources.yaml) ; repli : %s et %s", sauvegardes.VarAdminUser(j.Cle), sauvegardes.VarAdminMdp(j.Cle))
	}
	ress := j.Identifiants.Ressources
	cle := fmt.Sprint(ress) + "|" + strings.Join(j.Identifiants.Utilisateur, ",") + "|" + strings.Join(j.Identifiants.MotDePasse, ",")
	if p, ok := s.cacheIdent[cle]; ok {
		s.origine(j, p.origine, "")
		return p.user, p.mdp, nil
	}
	var ou, om string
	u, err := s.d.Variables.Lire(s.ctx, ress, j.Identifiants.Utilisateur)
	switch {
	case err == nil:
		ou = fmt.Sprintf("%s (ressource %s)", u.Variable, u.Ressource)
	case errors.Is(err, ErrAbsente) && j.Identifiants.UtilisateurDeclare != "":
		u = Valeur{Valeur: j.Identifiants.UtilisateurDeclare}
		ou = "déclaré dans le dépôt (compose, stack.env) ou défaut de l'image"
	default:
		return "", "", fmt.Errorf("utilisateur de la base : %w", err)
	}
	m, err := s.d.Variables.Lire(s.ctx, ress, j.Identifiants.MotDePasse)
	if err != nil {
		return "", "", fmt.Errorf("mot de passe de la base : %w", err)
	}
	om = fmt.Sprintf("%s (ressource %s)", m.Variable, m.Ressource)
	orig := "utilisateur ← " + ou + " ; mot de passe ← " + om
	if s.cacheIdent == nil {
		s.cacheIdent = map[string]paire{}
	}
	u.Valeur, m.Valeur = strings.TrimSpace(u.Valeur), strings.TrimSpace(m.Valeur) // espaces ou retour à la ligne parasites d'une variable Coolify
	s.cacheIdent[cle] = paire{u.Valeur, m.Valeur, orig}
	s.origine(j, orig, "")
	lg.Info("🔑 identifiants de la base lus dans Coolify", "job", j.Cle, "origine", orig,
		"utilisateur_longueur", len([]rune(u.Valeur)), "utilisateur_source", u.Source, "mdp_longueur", len([]rune(m.Valeur)), "mdp_source", m.Source,
		"mdp_reference_resolue", m.Reference && m.Source == "real_value", "mdp_guillemets_retires", m.Entouree, "mdp_caracteres_speciaux", caracteresSpeciaux(m.Valeur))
	return u.Valeur, m.Valeur, nil
}

func (s *synchro) origine(j sauvegardes.JobPlan, orig, _ string) {
	for _, o := range s.r.Identifiants {
		if o.Job == j.Cle {
			return
		}
	}
	s.r.Identifiants = append(s.r.Identifiants, Origine{Job: j.Cle, Origine: orig})
}

// valeurMasquee : valeur vide, ou faite uniquement d'astérisques ou « <hidden> » (formes de masquage possibles : à confirmer sur la
// version de Coolify installée).
// ValeurMasquee : exporté pour le diagnostic local.
func ValeurMasquee(v string) bool { return valeurMasquee(v) }

func valeurMasquee(v string) bool {
	t := strings.TrimSpace(v)
	return t == "" || strings.Trim(t, "*•") == "" || strings.EqualFold(t, "<hidden>") || strings.EqualFold(t, "hidden")
}

// cronLocal et fuseauDe : planning du check Healthchecks, dans le fuseau d'origine (natif, suit l'heure d'été). Un plan sans
// cron_local (ancien client) retombe sur le cron UTC.
func cronLocal(j sauvegardes.JobPlan) string {
	if j.CronLocal != "" {
		return j.CronLocal
	}
	return j.Cron
}

func fuseauDe(j sauvegardes.JobPlan) string {
	if j.CronLocal == "" || j.Fuseau == "" {
		return "UTC"
	}
	return j.Fuseau
}

// journaliserArret écrit dans les journaux du conteneur la cause d'un arrêt (y compris un délai dépassé) : ces informations ne doivent
// pas n'apparaître que dans l'action GitHub.
func journaliserArret(lg *slog.Logger, ctx context.Context, op, etape string, err error) {
	diag.Journaliser(lg, op, "arrêt de la synchronisation", etape, err, "delai_global", errors.Is(ctx.Err(), context.DeadlineExceeded))
}

// namespaceDuSlug : namespace du job qui porte ce slug de check ("" si aucun job).
func (s *synchro) namespaceDuSlug(slug string) string {
	for _, j := range s.p.Jobs {
		if j.Slug == slug {
			return j.Namespace
		}
	}
	for _, f := range s.p.Fichiers {
		if f.Slug == slug {
			return f.Namespace
		}
	}
	return ""
}

// annoterAuth : pour un échec d'authentification MongoDB, journalise un diagnostic sans secret (authSource, utilisateur réduit à sa première
// lettre et sa longueur, hôte:port) et ajoute au message court la cause probable.
func (s *synchro) annoterAuth(j sauvegardes.JobPlan, user string, err error) error {
	if err != nil && (strings.Contains(err.Error(), "25006") || strings.Contains(err.Error(), "read-only transaction")) {
		return &diag.Annotee{Err: err, Note: "la base est en lecture seule (réplique ?) : définir compte_lecture_seule: utiliser_existant pour ce job"}
	}
	if err == nil || j.Type != "mongodb" || !(strings.Contains(err.Error(), "AuthenticationFailed") || strings.Contains(err.Error(), "unable to authenticate")) {
		return err
	}
	auth := baseAuthMongo
	if j.AuthDatabase != "" {
		auth = j.AuthDatabase
	}
	masque := "(vide)"
	if user != "" {
		masque = fmt.Sprintf("%c… (%d caractères)", []rune(user)[0], len([]rune(user)))
	}
	s.o.journal().Error("❌ authentification MongoDB refusée : authSource, utilisateur ou mot de passe ?", "job", j.Cle, "auth_source", auth,
		"utilisateur", masque, "hote_port", fmt.Sprintf("%s:%d", j.Hote, j.Port), "connexion_directe", j.ConnexionDirecte)
	return &diag.Annotee{Err: err, Note: "échec d'authentification MongoDB : vérifier l'utilisateur, le mot de passe et la base d'authentification (auth_database, actuellement « " + auth + " »)"}
}

// detailCanaux : « rattacherait / rattaché : canal e-mail (5dff4735…) » : identifiants abrégés, jamais d'adresse.
func detailCanaux(spec healthchecks.Spec, simulation bool) string {
	if !spec.ChannelsSet || spec.Channels == "" {
		return ""
	}
	var ab []string
	for _, id := range strings.Split(spec.Channels, ",") {
		if len(id) > 8 {
			id = id[:8] + "…"
		}
		ab = append(ab, id)
	}
	verbe := "canal rattaché"
	if simulation {
		verbe = "rattacherait le canal"
	}
	return verbe + " (" + strings.Join(ab, ", ") + ")"
}

// caracteresSpeciaux : le mot de passe contient autre chose que des lettres et chiffres (à comparer avec la valeur réelle, sans l'afficher).
func caracteresSpeciaux(v string) bool {
	for _, r := range v {
		if !(r >= '0' && r <= '9' || r >= 'a' && r <= 'z' || r >= 'A' && r <= 'Z') {
			return true
		}
	}
	return false
}

// VariablePartagee et CaracteresSpeciaux : exportés pour le diagnostic local (jamais de valeur affichée).
func VariablePartagee(v string) bool   { return variablePartagee(v) }
func CaracteresSpeciaux(v string) bool { return caracteresSpeciaux(v) }
