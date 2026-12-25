package synccrons

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"log/slog"
	"os"
	"strings"
	"sync"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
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

// Demande reçue par la gateway (corps de POST /v1/crons/syncs).
type Demande struct {
	Commit string `json:"commit"`
	// DryRun absent = simulation.
	DryRun *bool `json:"dry_run"`
	// SupprimerOrphelins absent = vrai (le fichier poussé est la source de vérité).
	SupprimerOrphelins *bool       `json:"supprimer_orphelins"`
	Plan               *crons.Plan `json:"plan"`
}

// Op : opération de synchronisation. Depot (propriétaire de la demande) n'est jamais sérialisé.
type Op struct {
	ID        string    `json:"id"`
	Etat      string    `json:"etat"`
	DryRun    bool      `json:"dry_run"`
	Ressource string    `json:"ressource"`
	Commit    string    `json:"commit"`
	Debut     time.Time `json:"debut"`
	Fin       time.Time `json:"fin,omitempty"`
	Erreur    string    `json:"erreur,omitempty"`
	Rapport   *Rapport  `json:"rapport,omitempty"`
	depot     string
}

// ErrRequete : demande refusée (400) ; ErrOccupe : une synchronisation est déjà en cours pour cet alias (409).
type ErrRequete struct{ Msg string }

func (e *ErrRequete) Error() string { return e.Msg }

type ErrOccupe struct{ Actif string }

func (e *ErrOccupe) Error() string { return "opération en cours : " + e.Actif }

// Manager exécute une synchronisation à la fois par alias, en tâche de fond, et garde les dernières opérations en mémoire.
type Manager struct {
	Cfg *config.Config
	Env func(string) (string, bool) // nil = os.LookupEnv
	Log *slog.Logger
	// HC remplace la construction du client (tests) ; nil = healthchecks.New(URL de sauvegardes.healthchecks_url, clé).
	HC func(base, cle string) *healthchecks.Client

	mu     sync.Mutex
	ops    map[string]*Op
	ordre  []string
	actifs map[string]string // alias → id
}

const operationsGardees = 20

func (m *Manager) env(k string) (string, bool) {
	if m.Env != nil {
		return m.Env(k)
	}
	return os.LookupEnv(k)
}

// Lancer valide la demande (le plan est revalidé en entier) puis démarre la synchronisation en arrière-plan. L'appelant a déjà
// été autorisé sur l'alias du plan (authz.AutoriserCrons) et fournit son dépôt.
func (m *Manager) Lancer(depot string, d Demande) (*Op, error) {
	if d.Plan == nil {
		return nil, &ErrRequete{"plan absent"}
	}
	res, ok := m.Cfg.Ressources[d.Plan.Ressource]
	if !ok || res.Crons == nil || m.Cfg.Sauvegardes == nil {
		return nil, &ErrRequete{"ressource sans crons sur cette gateway"}
	}
	if err := d.Plan.Controler(res.Crons.Maximum); err != nil {
		return nil, &ErrRequete{err.Error()}
	}
	cle := sauvegardes.VarAPIHC(res.Crons.Namespace)
	if v, ok := m.env(cle); !ok || v == "" {
		return nil, &ErrRequete{"variable d'environnement absente sur la gateway : " + cle}
	}
	dry := d.DryRun == nil || *d.DryRun
	supprimer := d.SupprimerOrphelins == nil || *d.SupprimerOrphelins
	alias := d.Plan.Ressource
	m.mu.Lock()
	if a := m.actifs[alias]; a != "" {
		m.mu.Unlock()
		return nil, &ErrOccupe{a}
	}
	b := make([]byte, 8)
	rand.Read(b)
	op := &Op{ID: hex.EncodeToString(b), Etat: EtatEnCours, DryRun: dry, Ressource: alias, Commit: d.Commit, Debut: time.Now().UTC(), depot: depot}
	if m.ops == nil {
		m.ops, m.actifs = map[string]*Op{}, map[string]string{}
	}
	m.ops[op.ID] = op
	m.ordre = append(m.ordre, op.ID)
	for len(m.ordre) > operationsGardees {
		delete(m.ops, m.ordre[0])
		m.ordre = m.ordre[1:]
	}
	m.actifs[alias] = op.ID
	retour := m.copie(op, false)
	m.mu.Unlock()
	if m.Log != nil {
		m.Log.Info("📥 synchronisation des crons acceptée", "id", op.ID, "ressource", alias, "dry_run", dry, "supprimer_orphelins", supprimer, "commit", d.Commit, "crons", len(d.Plan.Crons), "plan_sha256", d.Plan.SHA256)
	}
	plan := *d.Plan
	go m.executer(op, &plan, res.Crons, dry, supprimer)
	return retour, nil
}

func (m *Manager) executer(op *Op, plan *crons.Plan, cr *config.Crons, dry, supprimer bool) {
	s := m.Cfg.Sauvegardes
	cle, _ := m.env(sauvegardes.VarAPIHC(cr.Namespace))
	var hc *healthchecks.Client
	if m.HC != nil {
		hc = m.HC(s.HCURL, cle)
	} else {
		hc = healthchecks.New(s.HCURL, cle)
	}
	ctx, cancel := context.WithTimeout(context.Background(), time.Duration(s.DelaiMinutes)*time.Minute)
	defer cancel()
	rap, err := Synchroniser(ctx, hc, plan, Options{DryRun: dry, SupprimerOrphelins: supprimer, PingBase: strings.TrimRight(s.HCPingURL, "/"),
		Maximum: cr.Maximum, Log: m.Log, Op: op.ID})
	m.mu.Lock()
	defer m.mu.Unlock()
	op.Fin = time.Now().UTC()
	op.Rapport = rap
	op.Etat = EtatReussi
	if err != nil {
		op.Etat, op.Erreur = EtatEchec, diag.Reduit(err, op.ID)
		diag.Journaliser(m.Log, op.ID, "synchronisation des crons", plan.Ressource, err)
	}
	delete(m.actifs, plan.Ressource)
	if m.Log != nil {
		bilan := ""
		if rap != nil {
			bilan = rap.Compte() // jamais d'URL : le bilan ne compte que des états
		}
		m.Log.Info("🏁 synchronisation des crons terminée", "id", op.ID, "ressource", plan.Ressource, "etat", op.Etat, "dry_run", dry, "bilan", bilan)
	}
}

// copie : avecURL=false retire les URL de ping (réponse du POST, qui n'en a de toute façon pas encore).
func (m *Manager) copie(op *Op, avecURL bool) *Op {
	c := *op
	if !avecURL {
		c.Rapport = op.Rapport.SansURL()
	}
	return &c
}

// Lire renvoie l'opération avec les URL de ping, uniquement à l'appelant dont le dépôt a lancé la synchronisation (sinon : inconnue).
func (m *Manager) Lire(id, depot string) (*Op, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	op, ok := m.ops[id]
	if !ok || !strings.EqualFold(op.depot, depot) {
		return nil, false
	}
	return m.copie(op, true), true
}

// Actif : identifiant de l'opération en cours pour cet alias, vide sinon.
func (m *Manager) Actif(alias string) string {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.actifs[alias]
}

func (o *Op) String() string { return fmt.Sprintf("%s(%s)", o.ID, o.Etat) }
