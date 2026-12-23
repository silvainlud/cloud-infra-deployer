package syncsauv

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"log/slog"
	"os"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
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
		op.Etat, op.Erreur = EtatEchec, err.Error()
	}
	m.actif = ""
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
