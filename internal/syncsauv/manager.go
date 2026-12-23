package syncsauv

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"fmt"
	"log/slog"
	"os"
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
	plan := *d.Plan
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
		m.Log.Info("📥 synchronisation des sauvegardes acceptée", "id", op.ID, "dry_run", dry, "commit", d.Commit, "jobs", len(plan.Jobs))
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
func (l *lecteurAlias) lireVariable(ctx context.Context, c LecteurCoolify, alias string, r config.RessourceCoolify, nom string) (string, bool, error) {
	v, ok, err := c.LireVariable(ctx, r.Type, r.UUID, nom)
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
	v2, ok2, err2 := c.LireVariable(ctx, autre, r.UUID, nom)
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
	return "", false, &diag.Annotee{Err: err, Note: "ressource Coolify " + alias + " introuvable dans l'équipe " + instance + " : mauvais jeton/équipe ? (champ equipe)"}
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
			v, ok, err := l.lireVariable(ctx, c, alias, r, nom)
			switch {
			case err != nil:
				return Valeur{}, fmt.Errorf("lecture de %s dans la ressource Coolify %s : %w", nom, alias, err)
			case !ok:
				continue
			case valeurMasquee(v):
				return Valeur{}, fmt.Errorf("variable %s de la ressource Coolify %s : valeur vide ou masquée : le jeton Coolify de l'équipe %s doit avoir la permission read:sensitive", nom, alias, r.Serveur)
			}
			return Valeur{Valeur: v, Variable: nom, Ressource: alias}, nil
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
