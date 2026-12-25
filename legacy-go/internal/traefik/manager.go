package traefik

import (
	"context"
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"sort"
	"strings"
	"sync"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"github.com/silvainlud/cloud-infra-deployer/internal/writer"
)

// Etats d'une opération ou d'une cible.
const (
	EtatEnCours = "en_cours"
	EtatReussi  = "reussi"
	EtatEchec   = "echec"
)

// ErrOccupe : une autre opération détient le verrou global (HTTP 409).
type ErrOccupe struct{ Actif string }

func (e *ErrOccupe) Error() string { return "une opération est déjà en cours : " + e.Actif }

// ErrRequete : lot ou paramètre invalide (HTTP 400).
type ErrRequete struct{ Msg string }

func (e *ErrRequete) Error() string { return e.Msg }

// Coolify est la surface utilisée (implémentée par *coolify.Client, simulée dans les tests).
type Coolify interface {
	CreerService(ctx context.Context, s coolify.CreationService) (string, error)
	EtatService(ctx context.Context, uuid string) (string, error)
	LogsService(ctx context.Context, uuid, sous string, lignes int) (string, error)
	SupprimerService(ctx context.Context, uuid string) error
	ListerServices(ctx context.Context) ([]coolify.ServiceInfo, error)
	LireProxy(ctx context.Context, serveur string) (coolify.EtatProxy, error)
	EcrireConfigurationProxy(ctx context.Context, serveur, compose string) error
	RedemarrerProxy(ctx context.Context, serveur string) error
}

// ResultatCible est l'état d'une cible dans une opération.
type ResultatCible struct {
	Etat     string           `json:"etat"`
	Resultat *writer.Resultat `json:"resultat,omitempty"`
	Erreur   string           `json:"erreur,omitempty"`
	Supprime bool             `json:"service_supprime"`
	Proxy    *ResultatProxy   `json:"proxy,omitempty"`
}

// Operation est visible par l'API (GET).
type Operation struct {
	ID     string                    `json:"id"`
	Type   string                    `json:"type"` // synchronisation | restauration
	Etat   string                    `json:"etat"`
	Commit string                    `json:"commit,omitempty"`
	Debut  time.Time                 `json:"debut"`
	Fin    *time.Time                `json:"fin,omitempty"`
	Cibles map[string]*ResultatCible `json:"cibles"`
	cle    string
}

// verrou persistant : survit à un redémarrage de la gateway.
type verrou struct {
	ID    string    `json:"id"`
	Type  string    `json:"type"`
	Debut time.Time `json:"debut"`
	Bail  time.Time `json:"bail"`
}

type Manager struct {
	Cfg        *config
	C          Coolify
	Now        func() time.Time
	Log        *slog.Logger
	Etat       string        // dossier d'état (traefik.lock) ; vide = mémoire seule
	Intervalle time.Duration // période d'interrogation des logs
	BailSync   time.Duration
	// Surcharges pour les tests ; zéro = valeurs de traefik.yaml.
	DelaiProxy, StabiliteProxy time.Duration

	mu    sync.Mutex
	ops   map[string]*Operation
	actif *verrou
}

type config = Config

func NewManager(cfg *Config, c Coolify, etat string, log *slog.Logger) *Manager {
	if log == nil {
		log = slog.New(slog.NewJSONHandler(os.Stderr, nil))
	}
	return &Manager{Cfg: cfg, C: c, Now: time.Now, Log: log, Etat: etat, Intervalle: 2 * time.Second, BailSync: 5 * time.Minute,
		ops: map[string]*Operation{}}
}

func nouvelID() string {
	b := make([]byte, 8)
	rand.Read(b)
	return "syn_" + hex.EncodeToString(b)
}

func (m *Manager) fichierVerrou() string {
	if m.Etat == "" {
		return ""
	}
	return filepath.Join(m.Etat, "traefik.lock")
}

// Recuperer : au démarrage, balaie les services éphémères orphelins puis libère le verrou resté sur disque.
func (m *Manager) Recuperer(ctx context.Context) error {
	if err := m.balayer(ctx); err != nil {
		return err
	}
	if f := m.fichierVerrou(); f != "" {
		if err := os.Remove(f); err != nil && !errors.Is(err, os.ErrNotExist) {
			return err
		}
	}
	return nil
}

func (m *Manager) balayer(ctx context.Context) error {
	l, err := m.C.ListerServices(ctx)
	if err != nil {
		return err
	}
	for _, s := range l {
		if strings.HasPrefix(s.Name, PrefixeService) {
			m.Log.Warn("service éphémère orphelin supprimé", "uuid", s.UUID, "nom", s.Name)
			if err := m.C.SupprimerService(ctx, s.UUID); err != nil {
				return err
			}
		}
	}
	return nil
}

func (m *Manager) prendre(typ string, bail time.Duration) (*verrou, error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	now := m.Now()
	if m.actif != nil && now.Before(m.actif.Bail) {
		return nil, &ErrOccupe{Actif: m.actif.ID}
	}
	v := &verrou{ID: nouvelID(), Type: typ, Debut: now, Bail: now.Add(bail)}
	if f := m.fichierVerrou(); f != "" {
		b, _ := json.Marshal(v)
		if err := os.MkdirAll(filepath.Dir(f), 0o755); err != nil {
			return nil, err
		}
		if err := os.WriteFile(f, b, 0o600); err != nil {
			return nil, err
		}
	}
	m.actif = v
	return v, nil
}

func (m *Manager) liberer(v *verrou) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.actif == v {
		m.actif = nil
		if f := m.fichierVerrou(); f != "" {
			os.Remove(f)
		}
	}
}

// Etat indique l'état du verrou (GET /v1/traefik/etat), sans donnée sensible.
func (m *Manager) EtatVerrou() map[string]any {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.actif == nil || !m.Now().Before(m.actif.Bail) {
		return map[string]any{"verrou": false}
	}
	return map[string]any{"verrou": true, "operation": m.actif.ID, "type": m.actif.Type, "depuis": m.actif.Debut}
}

func (m *Manager) Lire(id string) (Operation, bool) {
	m.mu.Lock()
	defer m.mu.Unlock()
	o, ok := m.ops[id]
	if !ok {
		return Operation{}, false
	}
	cp := *o
	cp.Cibles = map[string]*ResultatCible{}
	for k, v := range o.Cibles {
		c := *v
		cp.Cibles[k] = &c
	}
	return cp, true
}

// LotCible : les fichiers propres à une cible (le dépôt distingue fichiers communs et fichiers spécifiques ;
// l'action assemble et rend le lot de chaque serveur avant l'envoi).
type LotCible struct {
	Fichiers map[string][]byte `json:"fichiers"`
}

// Demande d'une synchronisation : un lot par cible, jamais le même ensemble de fichiers imposé aux deux serveurs.
type Demande struct {
	Commit string              `json:"commit"`
	Cibles map[string]LotCible `json:"cibles"`
}

func empreinte(d Demande, cibles []string) string {
	h := sha256.New()
	h.Write([]byte(d.Commit + "\n"))
	for _, c := range cibles {
		h.Write([]byte("cible:" + c + "\n"))
		f := d.Cibles[c].Fichiers
		noms := make([]string, 0, len(f))
		for n := range f {
			noms = append(noms, n)
		}
		sort.Strings(noms)
		for _, n := range noms {
			sum := sha256.Sum256(f[n])
			h.Write([]byte(n + "\x00" + hex.EncodeToString(sum[:]) + "\n"))
		}
	}
	return hex.EncodeToString(h.Sum(nil))
}

// Synchroniser valide chaque lot, prend le verrou global et lance l'opération en arrière-plan.
// Une demande identique (même commit et mêmes lots) déjà connue renvoie l'opération existante (idempotence).
func (m *Manager) Synchroniser(d Demande) (*Operation, bool, error) {
	if len(d.Cibles) == 0 {
		return nil, false, &ErrRequete{"aucune cible"}
	}
	var cibles []string
	for n := range d.Cibles {
		if _, ok := m.Cfg.Cibles[n]; !ok {
			return nil, false, &ErrRequete{"cible inconnue : " + n}
		}
		cibles = append(cibles, n)
	}
	sort.Strings(cibles)
	lots := map[string]*writer.Lot{}
	for _, n := range cibles {
		f := d.Cibles[n].Fichiers
		if len(f) > m.Cfg.Limites.Fichiers {
			return nil, false, &ErrRequete{n + " : trop de fichiers"}
		}
		total := 0
		for nom, b := range f {
			if len(b) > m.Cfg.Limites.OctetsFichier {
				return nil, false, &ErrRequete{n + " : " + nom + " : trop gros"}
			}
			total += len(b)
		}
		if total > m.Cfg.Limites.OctetsTotal {
			return nil, false, &ErrRequete{n + " : lot trop gros"}
		}
		l := &writer.Lot{Commit: d.Commit, Fichiers: f}
		// le contenu des dossiers distants est inconnu ici : les références caFiles doivent être satisfaites par le lot lui-même
		// (le service éphémère revalide avec les fichiers déjà présents)
		if err := writer.Valider(*l, nil); err != nil {
			return nil, false, &ErrRequete{n + " : " + err.Error()}
		}
		lots[n] = l
	}
	cle := empreinte(d, cibles)
	m.mu.Lock()
	for _, o := range m.ops {
		if o.cle == cle && (o.Etat == EtatEnCours || m.Now().Sub(o.Debut) < 10*time.Minute) {
			m.mu.Unlock()
			return o, true, nil
		}
	}
	m.mu.Unlock()
	v, err := m.prendre("synchronisation", m.BailSync)
	if err != nil {
		return nil, false, err
	}
	op := &Operation{ID: v.ID, Type: "synchronisation", Etat: EtatEnCours, Commit: d.Commit, Debut: m.Now(), Cibles: map[string]*ResultatCible{}, cle: cle}
	for _, c := range cibles {
		op.Cibles[c] = &ResultatCible{Etat: EtatEnCours}
	}
	m.mu.Lock()
	m.ops[op.ID] = op
	m.mu.Unlock()
	go m.executer(v, op, cibles, "appliquer", nil, lots)
	return op, false, nil
}

// Restaurer remet une entrée de l'historique sur une cible.
func (m *Manager) Restaurer(cible, entree string) (*Operation, error) {
	if _, ok := m.Cfg.Cibles[cible]; !ok {
		return nil, &ErrRequete{"cible inconnue : " + cible}
	}
	v, err := m.prendre("restauration", m.BailSync)
	if err != nil {
		return nil, err
	}
	op := &Operation{ID: v.ID, Type: "restauration", Etat: EtatEnCours, Commit: entree, Debut: m.Now(),
		Cibles: map[string]*ResultatCible{cible: {Etat: EtatEnCours}}}
	m.mu.Lock()
	m.ops[op.ID] = op
	m.mu.Unlock()
	go m.executer(v, op, []string{cible}, "restaurer", []string{entree}, nil)
	return op, nil
}

func (m *Manager) executer(v *verrou, op *Operation, cibles []string, commande string, args []string, lots map[string]*writer.Lot) {
	defer m.liberer(v)
	var wg sync.WaitGroup
	for _, nom := range cibles {
		wg.Add(1)
		go func(nom string) {
			defer wg.Done()
			ctx, cancel := context.WithTimeout(context.Background(), time.Duration(m.Cfg.Limites.DelaiSecondes)*time.Second)
			defer cancel()
			res, supprime, err := m.executerCible(ctx, op.ID, nom, commande, args, lots[nom])
			m.mu.Lock()
			rc := op.Cibles[nom]
			rc.Supprime = supprime
			rc.Resultat = res
			if err != nil {
				diag.Journaliser(m.Log, op.ID, "synchronisation Traefik "+commande, nom, err, "delai_secondes", m.Cfg.Limites.DelaiSecondes, "delai_global_depasse", ctx.Err() != nil)
				rc.Etat, rc.Erreur = EtatEchec, diag.Reduit(err, op.ID)
			} else {
				rc.Etat = EtatReussi
			}
			m.mu.Unlock()
			m.Log.Info("audit", "evt", "traefik", "operation", op.ID, "cible", nom, "etat", rc.Etat, "erreur", rc.Erreur)
		}(nom)
	}
	wg.Wait()
	m.mu.Lock()
	op.Etat = EtatReussi
	for _, c := range op.Cibles {
		if c.Etat != EtatReussi {
			op.Etat = EtatEchec
		}
	}
	fin := m.Now()
	op.Fin = &fin
	m.mu.Unlock()
}

// executerCible : crée le service, attend le résultat dans les logs, supprime TOUJOURS le service.
func (m *Manager) executerCible(ctx context.Context, opID, cible, commande string, args []string, lot *writer.Lot) (res *writer.Resultat, supprime bool, err error) {
	compose, err := m.Cfg.Compose(commande, args, lot)
	if err != nil {
		return nil, false, err
	}
	nom := PrefixeService + cible + "-" + strings.TrimPrefix(opID, "syn_")
	uuid, err := m.C.CreerService(ctx, coolify.CreationService{Nom: nom, ProjetUUID: m.Cfg.Projet, Environment: m.Cfg.Environnement,
		ServeurUUID: m.Cfg.Cibles[cible].Serveur, Compose: compose})
	if err != nil {
		return nil, false, fmt.Errorf("création du service : %w", err)
	}
	defer func() {
		// le contexte de l'opération peut être expiré : la suppression a son propre délai
		dctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
		defer cancel()
		if derr := m.C.SupprimerService(dctx, uuid); derr != nil {
			m.Log.Error("suppression du service éphémère impossible", "uuid", uuid, "erreur", derr.Error())
			if err == nil {
				err = fmt.Errorf("résultat obtenu mais suppression du service impossible : %w", derr)
			}
			return
		}
		supprime = true
	}()
	tick := time.NewTicker(m.Intervalle)
	defer tick.Stop()
	for {
		logs, lerr := m.C.LogsService(ctx, uuid, NomServiceCompose, 50)
		if lerr == nil {
			if r, ok := ExtraireResultat(logs); ok {
				if !r.OK {
					return &r, false, errors.New(r.Erreur)
				}
				return &r, false, nil
			}
		}
		select {
		case <-ctx.Done():
			return nil, false, fmt.Errorf("délai dépassé en attendant le résultat du service : %w", context.DeadlineExceeded)
		case <-tick.C:
		}
	}
}

// ExtraireResultat retrouve la dernière ligne JSON de résultat dans des logs (préfixes d'horodatage tolérés).
func ExtraireResultat(logs string) (writer.Resultat, bool) {
	lignes := strings.Split(logs, "\n")
	for i := len(lignes) - 1; i >= 0; i-- {
		l := lignes[i]
		j := strings.Index(l, `{"`)
		if j < 0 || !strings.Contains(l, `"ok"`) {
			continue
		}
		var r writer.Resultat
		dec := json.NewDecoder(strings.NewReader(l[j:]))
		if err := dec.Decode(&r); err == nil {
			return r, true
		}
	}
	return writer.Resultat{}, false
}
