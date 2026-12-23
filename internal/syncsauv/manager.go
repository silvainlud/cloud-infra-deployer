package syncsauv

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"regexp"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

// États d'une opération.
const (
	EtatEnCours = "en_cours"
	EtatReussi  = "reussi"
	EtatEchec   = "echec"
)

// Demande reçue par la gateway. Les URL et les secrets ne viennent jamais d'elle.
type Demande struct {
	Commit             string            `json:"commit"`
	DryRun             *bool             `json:"dry_run"` // absent = simulation
	SupprimerOrphelins bool              `json:"supprimer_orphelins"`
	Plan               *sauvegardes.Plan `json:"plan"`
}

type Op struct {
	ID      string    `json:"id"`
	Etat    string    `json:"etat"`
	DryRun  bool      `json:"dry_run"`
	Commit  string    `json:"commit"`
	Debut   time.Time `json:"debut"`
	Fin     time.Time `json:"fin,omitempty"`
	Erreur  string    `json:"erreur,omitempty"`
	Rapport *Rapport  `json:"rapport,omitempty"`
}

// ErrRequete : demande refusée (400) ; ErrOccupe : une opération est déjà en cours (409).
type ErrRequete struct{ Msg string }

func (e *ErrRequete) Error() string { return e.Msg }

type ErrOccupe struct{ Actif string }

func (e *ErrOccupe) Error() string { return "opération en cours : " + e.Actif }

// Manager exécute une synchronisation à la fois, en tâche de fond, et garde les dernières opérations en mémoire.
type Manager struct {
	Cfg *config.Sauvegardes
	Env func(string) (string, bool) // nil = os.LookupEnv
	Log *slog.Logger
	// Coolify : lecteurs de variables par serveur (clé de « serveurs » de ressources.yaml) ; nil = aucune lecture dans Coolify.
	Coolify map[string]LecteurCoolify
	// Deps remplace la construction des clients (tests) ; nil = clients HTTP vers les URL de Cfg.
	Deps func(plan *sauvegardes.Plan) Dependances

	mu    sync.Mutex
	ops   map[string]*Op
	ordre []string
	actif string
}

const operationsGardees = 20

func (m *Manager) env(k string) (string, bool) {
	if m.Env != nil {
		return m.Env(k)
	}
	return os.LookupEnv(k)
}

// Lancer valide la demande puis démarre la synchronisation en arrière-plan.
func (m *Manager) Lancer(d Demande) (*Op, error) {
	if d.Plan == nil {
		return nil, &ErrRequete{"plan absent"}
	}
	if err := d.Plan.Controler(); err != nil {
		return nil, &ErrRequete{err.Error()}
	}
	for _, j := range d.Plan.Jobs {
		if !m.Cfg.NamespaceAutorise(j.Namespace) {
			return nil, &ErrRequete{fmt.Sprintf("namespace %q non autorisé sur cette gateway", j.Namespace)}
		}
	}
	for _, f := range d.Plan.Fichiers {
		if !m.Cfg.NamespaceAutorise(f.Namespace) {
			return nil, &ErrRequete{fmt.Sprintf("namespace %q non autorisé sur cette gateway", f.Namespace)}
		}
	}
	if len(d.Plan.Fichiers) > 0 && m.Cfg.ZerobyteURL == "" {
		return nil, &ErrRequete{"le plan contient des jobs `files` mais zerobyte_url n'est pas défini dans sauvegardes de ressources.yaml de la gateway"}
	}
	plan := *d.Plan
	plan.ZerobyteURL = strings.TrimRight(m.Cfg.ZerobyteURL, "/") // l'URL vient de la configuration de la gateway, jamais du plan
	plan.DatabasusURL, plan.HCURL, plan.HCPingURL = m.Cfg.DatabasusURL, m.Cfg.HCURL, strings.TrimRight(m.Cfg.HCPingURL, "/")
	plan.HCSiteURL = strings.TrimRight(m.Cfg.HCSiteURL, "/")
	if manquants := SecretsManquants(&plan, m.env); len(manquants) > 0 {
		return nil, &ErrRequete{"variables d'environnement absentes sur la gateway : " + strings.Join(manquants, ", ")}
	}
	dry := d.DryRun == nil || *d.DryRun
	m.mu.Lock()
	if m.actif != "" {
		a := m.actif
		m.mu.Unlock()
		return nil, &ErrOccupe{a}
	}
	b := make([]byte, 8)
	rand.Read(b)
	op := &Op{ID: hex.EncodeToString(b), Etat: EtatEnCours, DryRun: dry, Commit: d.Commit, Debut: time.Now().UTC()}
	if m.ops == nil {
		m.ops = map[string]*Op{}
	}
	m.ops[op.ID] = op
	m.ordre = append(m.ordre, op.ID)
	for len(m.ordre) > operationsGardees {
		delete(m.ops, m.ordre[0])
		m.ordre = m.ordre[1:]
	}
	m.actif = op.ID
	m.mu.Unlock()
	if m.Log != nil {
		m.Log.Info("📥 synchronisation des sauvegardes acceptée", "id", op.ID, "dry_run", dry, "commit", d.Commit, "jobs", len(plan.Jobs), "fichiers", len(plan.Fichiers))
	}
	go m.executer(op, &plan, dry, d.SupprimerOrphelins)
	return m.copie(op), nil
}

func (m *Manager) executer(op *Op, plan *sauvegardes.Plan, dry, supprimer bool) {
	var deps Dependances
	if m.Deps != nil {
		deps = m.Deps(plan)
	} else {
		deps = Dependances{Databasus: databasus.New(plan.DatabasusURL),
			HC: func(cle string) *healthchecks.Client { return healthchecks.New(plan.HCURL, cle) }}
		if len(plan.Fichiers) > 0 {
			cle, _ := m.env(sauvegardes.VarZerobyteAPI)
			deps.Zerobyte = zerobyte.New(plan.ZerobyteURL, cle)
		}
		if m.Coolify != nil {
			deps.Variables = &lecteurAlias{cfg: m.Cfg, clients: m.Coolify, log: m.Log, op: op.ID}
		}
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(m.Cfg.DelaiMinutes)*time.Minute)
	defer cancel()
	rap, err := Synchroniser(ctx, plan, deps, Options{DryRun: dry, SupprimerOrphelins: supprimer, Env: m.env, Log: m.Log, Op: op.ID})
	m.mu.Lock()
	defer m.mu.Unlock()
	op.Fin = time.Now().UTC()
	op.Rapport = rap
	op.Etat = EtatReussi
	if err != nil {
		op.Etat, op.Erreur = EtatEchec, diag.Reduit(err, op.ID)
	}
	m.actif = ""
	if m.Log != nil && err != nil {
		diag.Journaliser(m.Log, op.ID, "synchronisation des sauvegardes", "opération", err, "echecs", rap.Echecs,
			"delai_global_depasse", errors.Is(ctx.Err(), context.DeadlineExceeded), "delai_minutes", m.Cfg.DelaiMinutes, "duree", op.Fin.Sub(op.Debut).Round(time.Second).String())
	}
	if m.Log != nil {
		m.Log.Info("🏁 synchronisation des sauvegardes terminée", "id", op.ID, "etat", op.Etat, "dry_run", dry, "commit", op.Commit, "bilan", rap.Compte())
	}
}

func (m *Manager) copie(op *Op) *Op {
	c := *op
	return &c
}

// Lire renvoie une copie de l'opération.
func (m *Manager) Lire(id string) (*Op, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	op, ok := m.ops[id]
	if !ok {
		return nil, false
	}
	return m.copie(op), true
}

// Actif renvoie l'identifiant de l'opération en cours, vide sinon.
func (m *Manager) Actif() string {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.actif
}

// Identifiants triés (tests).
func (m *Manager) Identifiants() []string {
	m.mu.Lock()
	defer m.mu.Unlock()
	o := append([]string{}, m.ordre...)
	sort.Strings(o)
	return o
}

// LecteurCoolify : client Coolify d'un serveur (implémenté par *coolify.Client).
type LecteurCoolify interface {
	LireVariable(ctx context.Context, typ, uuid, nom string) (string, bool, error)
}

// lecteurAlias lit les variables des ressources Coolify désignées par le plan (uuid issus de coolify.yaml), à condition que chaque
// uuid figure dans la liste blanche sauvegardes.ressources avec le même serveur et le même type ; seules les variables listées
// sont lues. Le plan reçu ne peut donc rien faire lire d'autre.
type lecteurAlias struct {
	cfg     *config.Sauvegardes
	clients map[string]LecteurCoolify
	log     *slog.Logger
	op      string
}

// CleClient : clé du client Coolify d'une ressource : son équipe (paire COOLIFY_<NOM>), jamais son serveur.
func CleClient(r config.RessourceCoolify) string { return r.Equipe }

// lireVariable lit une variable ; sur un 404 (uuid inconnu de cette instance pour ce type), essaie l'autre type (application ↔ service)
// et journalise dans la gateway la route qui répond, l'instance et son hôte (jamais le jeton).
// lireDetail : lecture avec provenance si le client la fournit (client réel), sinon valeur seule.
func lireDetail(ctx context.Context, c LecteurCoolify, typ, uuid, nom string) (coolify.Variable, bool, error) {
	if d, ok := c.(interface {
		LireVariableDetail(ctx context.Context, typ, uuid, nom string) (coolify.Variable, bool, error)
	}); ok {
		return d.LireVariableDetail(ctx, typ, uuid, nom)
	}
	v, ok, err := c.LireVariable(ctx, typ, uuid, nom)
	return coolify.Variable{Valeur: v, Source: "value"}, ok, err
}

func (l *lecteurAlias) lireVariable(ctx context.Context, c LecteurCoolify, alias string, r config.RessourceCoolify, nom string) (coolify.Variable, bool, error) {
	v, ok, err := lireDetail(ctx, c, r.Type, r.UUID, nom)
	var h *coolify.ErreurHTTP
	if err == nil || !errors.As(err, &h) || h.Code != 404 || (r.Type != "application" && r.Type != "service") {
		return v, ok, err
	}
	hote := ""
	if hc, y := c.(interface{ Hote() string }); y {
		hote = hc.Hote()
	}
	autre := "service"
	if r.Type == "service" {
		autre = "application"
	}
	v2, ok2, err2 := lireDetail(ctx, c, autre, r.UUID, nom)
	instance := CleClient(r)
	if err2 == nil {
		if l.log != nil {
			l.log.Warn("⚠️ ressource Coolify trouvée sous un autre type", "operation", l.op, "ressource", alias, "type_declare", r.Type, "type_reel", autre,
				"instance", instance, "hote_coolify", hote, "indice", "corrigez type: dans .coolify.yaml et dans sauvegardes.ressources")
		}
		return v2, ok2, nil
	}
	if l.log != nil {
		l.log.Error("❌ ressource Coolify introuvable dans l'équipe (application et service)", "operation", l.op, "ressource", alias, "uuid", r.UUID, "type_declare", r.Type,
			"equipe", r.Equipe, "instance", instance, "hote_coolify", hote, "route_essayee", h.Chemin, "http", h.Code, "message_coolify", h.Message,
			"indice", "uuid inconnu de cette équipe Coolify : mauvais jeton/équipe (champ equipe de sauvegardes.ressources : INFRA ou PROJECT, aligné sur « coolify: » du .coolify.yaml) ? uuid mal copié ? ressource de type database (non lisible) ?")
	}
	return coolify.Variable{}, false, &diag.Annotee{Err: err, Note: "ressource Coolify " + alias + " introuvable dans l'équipe " + instance + " : mauvais jeton/équipe ? (champ equipe)"}
}

func (l *lecteurAlias) autorisee(rl sauvegardes.RessourceLien) (string, config.RessourceCoolify, bool) {
	for alias, r := range l.cfg.Ressources {
		if r.UUID == rl.UUID && r.Type == rl.Type && (r.Serveur == "" || r.Serveur == rl.Serveur) {
			return alias, r, true
		}
	}
	return "", config.RessourceCoolify{}, false
}

// Verifier contrôle, avant tout appel, que toutes les ressources du plan sont dans la liste blanche.
func (l *lecteurAlias) Verifier(ressources []sauvegardes.RessourceLien) error {
	for _, rl := range ressources {
		if _, _, ok := l.autorisee(rl); !ok {
			return fmt.Errorf("ressource Coolify %s (%s %s, stack %s) absente de sauvegardes.ressources de ressources.yaml de la gateway : ajoutez-la (alias libre, même serveur, même type, liste de variables)", rl.UUID, rl.Type, rl.Serveur, rl.Stack)
		}
	}
	return nil
}

func (l *lecteurAlias) Lire(ctx context.Context, ressources []sauvegardes.RessourceLien, candidats []string) (Valeur, error) {
	if err := l.Verifier(ressources); err != nil {
		return Valeur{}, err
	}
	refuses := map[string]bool{}
	var noms []string
	for _, rl := range ressources {
		alias, r, _ := l.autorisee(rl)
		noms = append(noms, alias)
		c := l.clients[CleClient(r)]
		if c == nil {
			connues := make([]string, 0, len(l.clients))
			for k := range l.clients {
				connues = append(connues, k)
			}
			sort.Strings(connues)
			return Valeur{}, fmt.Errorf("équipe Coolify %q inconnue pour la ressource %s ; équipes disponibles : %s (COOLIFY_<ÉQUIPE>_URL / _TOKEN dans l'environnement de la gateway)", CleClient(r), alias, strings.Join(connues, ", "))
		}
		for _, nom := range candidats {
			permis := false
			for _, v := range r.Variables {
				permis = permis || v == nom
			}
			if !permis {
				refuses[nom] = true
				continue
			}
			vd, ok, err := l.lireVariable(ctx, c, alias, r, nom)
			v := vd.Valeur
			// Référence {{team|project|environment.X}} que Coolify n'a pas résolue (real_value absente) : lecture de la variable partagée.
			if err == nil && ok && !valeurMasquee(v) && reRefPartagee.MatchString(v) {
				nv, portees, e2 := ResoudreReferences(ctx, c, r, v)
				if e2 != nil {
					return Valeur{}, fmt.Errorf("variable %s de la ressource Coolify %s : la valeur est une référence de variable partagée que la gateway n'a pas pu résoudre (équipe %s) : %w ; repli : une variable littérale propre à la ressource, nommée dans sauvegardes.ressources.%s.variables et dans identifiants du job (jobs.yaml)", nom, alias, r.Equipe, e2, alias)
				}
				v, vd.Source, vd.Reference = nv, "variable partagée ("+strings.Join(portees, ", ")+")", true
				if l.log != nil {
					l.log.Info("🔗 référence de variable partagée résolue", "operation", l.op, "ressource", alias, "variable", nom, "portees", strings.Join(portees, ","), "longueur", len([]rune(v)))
				}
			}
			switch {
			case err != nil:
				return Valeur{}, fmt.Errorf("lecture de %s dans la ressource Coolify %s : %w", nom, alias, err)
			case !ok:
				continue
			case valeurMasquee(v):
				return Valeur{}, fmt.Errorf("variable %s de la ressource Coolify %s : valeur vide ou masquée : le jeton Coolify de l'équipe %s doit avoir la permission read:sensitive", nom, alias, r.Equipe)
			case variablePartagee(v):
				return Valeur{}, fmt.Errorf("variable %s de la ressource Coolify %s : la valeur est la référence {{...}} / ${...} (variable partagée, source %s) que l'API Coolify ne résout pas ici : fournissez la valeur autrement, par exemple une variable propre à la ressource Coolify (valeur littérale) dont le nom est déclaré dans sauvegardes.ressources.%s.variables et dans identifiants.utilisateur / identifiants.mot_de_passe du job (jobs.yaml) ; équipe %s", nom, alias, vd.Source, alias, r.Equipe)
			}
			return Valeur{Valeur: v, Variable: nom, Ressource: alias, Source: vd.Source, Entouree: vd.Entouree, Reference: vd.Reference}, nil
		}
	}
	msg := fmt.Sprintf("aucune des variables candidates (%s) trouvée dans les ressources Coolify %s", strings.Join(candidats, ", "), strings.Join(noms, ", "))
	if len(refuses) > 0 {
		var n []string
		for k := range refuses {
			n = append(n, k)
		}
		sort.Strings(n)
		msg += " ; non autorisées par la liste blanche (à ajouter à sauvegardes.ressources.<alias>.variables si besoin) : " + strings.Join(n, ", ")
	}
	return Valeur{}, fmt.Errorf("%w : %s", ErrAbsente, msg)
}

var reVarPartagee = regexp.MustCompile(`\{\{[^}]*\}\}|\$\{[^}]*\}`)

// variablePartagee : la valeur lue est encore une référence de variable partagée Coolify ({{team.X}}) : ce n'est pas le vrai mot de passe.
func variablePartagee(v string) bool { return reVarPartagee.MatchString(v) }

var reRefPartagee = regexp.MustCompile(`\{\{\s*(team|project|environment)\.([A-Za-z_][A-Za-z0-9_]*)\s*\}\}`)

// ResoudreReferences remplace les références {{team|project|environment.NOM}} d'une valeur par celles des variables partagées Coolify
// (API publique : /team/envs, /projects/{uuid}/envs, /projects/{uuid}/environments/{env}/envs). Profondeur maximale 3, cycles détectés ;
// seules les variables partagées nommées dans `variables` ou `variables_partagees` de la ressource sont lues. Renvoie les portées utilisées.
// Les messages d'erreur ne contiennent jamais de valeur.
func ResoudreReferences(ctx context.Context, c LecteurCoolify, r config.RessourceCoolify, v string) (string, []string, error) {
	lp, ok := c.(interface {
		LirePartagee(ctx context.Context, portee, projet, environnement, nom string) (string, bool, error)
	})
	if !ok {
		return "", nil, errors.New("ce client Coolify ne sait pas lire les variables partagées")
	}
	permis := map[string]bool{}
	for _, n := range append(append([]string{}, r.Variables...), r.VariablesPartagees...) {
		permis[n] = true
	}
	vues := map[string]bool{}
	var portees []string
	var res func(s string, prof int) (string, error)
	res = func(s string, prof int) (string, error) {
		var erreur error
		out := reRefPartagee.ReplaceAllStringFunc(s, func(m string) string {
			if erreur != nil {
				return m
			}
			g := reRefPartagee.FindStringSubmatch(m)
			portee, nom := g[1], g[2]
			cle := portee + "." + nom
			switch {
			case prof >= 3:
				erreur = fmt.Errorf("références imbriquées sur plus de 3 niveaux ({{%s}})", cle)
				return m
			case vues[cle]:
				erreur = fmt.Errorf("référence circulaire ({{%s}})", cle)
				return m
			case !permis[nom]:
				erreur = fmt.Errorf("variable partagée %s non autorisée : ajoutez-la à sauvegardes.ressources.<ressource>.variables_partagees", nom)
				return m
			}
			vues[cle] = true
			val, trouve, err := lp.LirePartagee(ctx, portee, r.Projet, r.Environnement, nom)
			switch {
			case err != nil:
				erreur = fmt.Errorf("lecture de la variable partagée {{%s}} : %w", cle, err)
				return m
			case !trouve:
				erreur = fmt.Errorf("variable partagée {{%s}} introuvable (portée %s)", cle, portee)
				return m
			case valeurMasquee(val):
				erreur = fmt.Errorf("variable partagée {{%s}} : valeur vide ou masquée (jeton sans read:sensitive ?)", cle)
				return m
			}
			portees = append(portees, portee)
			sub, err := res(val, prof+1)
			delete(vues, cle)
			if err != nil {
				erreur = err
				return m
			}
			return sub
		})
		return out, erreur
	}
	out, err := res(v, 0)
	if err != nil {
		return "", nil, err
	}
	seen := map[string]bool{}
	var uniques []string
	for _, p := range portees {
		if !seen[p] {
			seen[p] = true
			uniques = append(uniques, p)
		}
	}
	return out, uniques, nil
}
