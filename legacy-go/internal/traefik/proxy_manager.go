package traefik

import (
	"context"
	"errors"
	"fmt"
	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"time"

	"gopkg.in/yaml.v3"
)

// Etats du volet proxy pour une cible.
const (
	ProxyApplique   = "applique"
	ProxyInchange   = "inchange"
	ProxyAnnule     = "annule"   // échec, ancienne configuration restaurée et saine
	ProxyCritique   = "critique" // échec, restauration impossible ou non saine : intervention manuelle
	ProxyNonExecute = "non_execute"
)

// ResultatProxy détaille le traitement d'une cible.
type ResultatProxy struct {
	Etat       string `json:"etat"`
	Sauvegarde string `json:"sauvegarde,omitempty"` // fichier de sauvegarde de l'ancienne configuration
	Detail     string `json:"detail,omitempty"`
}

// DemandeProxy : un compose complet par cible (le texte est envoyé tel quel à Coolify après validation).
type DemandeProxy struct {
	Commit         string            `json:"commit"`
	Configurations map[string]string `json:"configurations"`
}

const bailProxy = 15 * time.Minute

// MettreAJourProxy valide, prend le verrou global (même verrou que les fichiers) et lance l'opération.
func (m *Manager) MettreAJourProxy(d DemandeProxy) (*Operation, error) {
	p := m.Cfg.Proxy
	if p == nil {
		return nil, &ErrRequete{"volet proxy désactivé"}
	}
	if len(d.Configurations) == 0 {
		return nil, &ErrRequete{"aucune configuration"}
	}
	var cibles []string
	for n := range d.Configurations {
		cibles = append(cibles, n)
	}
	for _, n := range cibles {
		if err := p.ValiderProxy(n, d.Configurations[n]); err != nil {
			return nil, &ErrRequete{n + " : " + err.Error()}
		}
	}
	ordre := p.ordreProxy(cibles)
	v, err := m.prendre("proxy", bailProxy)
	if err != nil {
		return nil, err
	}
	op := &Operation{ID: v.ID, Type: "proxy", Etat: EtatEnCours, Commit: d.Commit, Debut: m.Now(), Cibles: map[string]*ResultatCible{}}
	for _, n := range ordre {
		op.Cibles[n] = &ResultatCible{Etat: EtatEnCours, Proxy: &ResultatProxy{Etat: ProxyNonExecute}}
	}
	m.mu.Lock()
	m.ops[op.ID] = op
	m.mu.Unlock()
	go m.executerProxy(v, op, ordre, d)
	return op, nil
}

func (m *Manager) executerProxy(v *verrou, op *Operation, ordre []string, d DemandeProxy) {
	defer m.liberer(v)
	arret := false
	for _, nom := range ordre {
		if arret {
			m.mu.Lock()
			op.Cibles[nom].Etat, op.Cibles[nom].Erreur = EtatEchec, "non exécuté : cible précédente en échec"
			m.mu.Unlock()
			continue
		}
		res, err := m.appliquerProxy(nom, d.Configurations[nom], d.Commit)
		m.mu.Lock()
		rc := op.Cibles[nom]
		rc.Proxy = res
		if err != nil {
			diag.Journaliser(m.Log, op.ID, "mise à jour du proxy Traefik", nom, err)
			rc.Etat, rc.Erreur = EtatEchec, diag.Reduit(err, op.ID)
			arret = true
		} else {
			rc.Etat = EtatReussi
		}
		m.mu.Unlock()
		m.Log.Info("audit", "evt", "traefik-proxy", "operation", op.ID, "cible", nom, "etat", res.Etat, "erreur", rc.Erreur)
	}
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

func memeYAML(a, b string) bool {
	var x, y any
	if yaml.Unmarshal([]byte(a), &x) != nil || yaml.Unmarshal([]byte(b), &y) != nil {
		return false
	}
	return reflect.DeepEqual(x, y)
}

func (m *Manager) delaiProxy() (delai, stabilite time.Duration) {
	delai = time.Duration(m.Cfg.Proxy.DelaiSecondes) * time.Second
	stabilite = time.Duration(m.Cfg.Proxy.StabiliteSecondes) * time.Second
	if m.DelaiProxy > 0 {
		delai = m.DelaiProxy
	}
	if m.StabiliteProxy > 0 {
		stabilite = m.StabiliteProxy
	}
	return
}

// appliquerProxy : sauvegarde, écriture, redémarrage, contrôle de santé, rollback automatique.
func (m *Manager) appliquerProxy(cible, compose, commit string) (*ResultatProxy, error) {
	res := &ResultatProxy{Etat: ProxyNonExecute}
	serveur := m.Cfg.Cibles[cible].Serveur
	ctx, cancel := context.WithTimeout(context.Background(), 10*time.Minute)
	defer cancel()

	actuel, err := m.C.LireProxy(ctx, serveur)
	if err != nil {
		return res, fmt.Errorf("lecture de la configuration actuelle : %w", err)
	}
	if actuel.Configuration == "" {
		return res, errors.New("configuration actuelle illisible (droit read:sensitive requis) : rien n'a été modifié")
	}
	if memeYAML(actuel.Configuration, compose) {
		res.Etat, res.Detail = ProxyInchange, "configuration identique à l'actuelle"
		return res, nil
	}
	// sauvegarde AVANT toute modification
	fichier, err := m.sauvegarderProxy(cible, commit, actuel.Configuration)
	if err != nil {
		return res, fmt.Errorf("sauvegarde impossible, rien n'a été modifié : %w", err)
	}
	res.Sauvegarde = fichier
	if err := m.C.EcrireConfigurationProxy(ctx, serveur, compose); err != nil {
		return res, fmt.Errorf("écriture de la configuration : %w", err)
	}
	if err := m.C.RedemarrerProxy(ctx, serveur); err != nil {
		return res, m.annulerProxy(ctx, res, serveur, actuel.Configuration, fmt.Errorf("redémarrage : %w", err))
	}
	if err := m.attendreProxy(ctx, serveur); err != nil {
		return res, m.annulerProxy(ctx, res, serveur, actuel.Configuration, err)
	}
	res.Etat = ProxyApplique
	return res, nil
}

func (m *Manager) annulerProxy(ctx context.Context, res *ResultatProxy, serveur, ancienne string, cause error) error {
	// le contexte de l'opération peut être consommé : la restauration a son propre délai
	rctx, cancel := context.WithTimeout(context.Background(), 5*time.Minute)
	defer cancel()
	if err := m.C.EcrireConfigurationProxy(rctx, serveur, ancienne); err != nil {
		res.Etat = ProxyCritique
		return &diag.Annotee{Err: fmt.Errorf("%w ; RESTAURATION IMPOSSIBLE (écriture) : %w", cause, err), Note: "RESTAURATION IMPOSSIBLE (écriture)"}
	}
	if err := m.C.RedemarrerProxy(rctx, serveur); err != nil {
		res.Etat = ProxyCritique
		return &diag.Annotee{Err: fmt.Errorf("%w ; RESTAURATION IMPOSSIBLE (redémarrage) : %w", cause, err), Note: "RESTAURATION IMPOSSIBLE (redémarrage)"}
	}
	if err := m.attendreProxy(rctx, serveur); err != nil {
		res.Etat = ProxyCritique
		return &diag.Annotee{Err: fmt.Errorf("%w ; l'ancienne configuration restaurée n'est pas saine : %w", cause, err), Note: "l'ancienne configuration restaurée n'est pas saine"}
	}
	res.Etat = ProxyAnnule
	return &diag.Annotee{Err: cause, Note: "ancienne configuration restaurée"}
}

// attendreProxy : « running » doit être observé sans interruption pendant la durée de stabilité.
func (m *Manager) attendreProxy(ctx context.Context, serveur string) error {
	delai, stabilite := m.delaiProxy()
	limite := time.Now().Add(delai)
	var depuis time.Time
	dernier := ""
	for {
		e, err := m.C.LireProxy(ctx, serveur)
		if err == nil {
			dernier = e.Statut
			if e.Statut == "running" {
				if depuis.IsZero() {
					depuis = time.Now()
				}
				if time.Since(depuis) >= stabilite {
					return nil
				}
			} else {
				depuis = time.Time{}
			}
		} else {
			depuis = time.Time{}
			dernier = "illisible"
		}
		if time.Now().After(limite) {
			return fmt.Errorf("le proxy n'est pas revenu à « running » stable dans le délai (dernier état : %s) : %w", dernier, context.DeadlineExceeded)
		}
		select {
		case <-ctx.Done():
			return ctx.Err()
		case <-time.After(m.Intervalle):
		}
	}
}

func (m *Manager) sauvegarderProxy(cible, commit, configuration string) (string, error) {
	if m.Etat == "" {
		return "(mémoire seule)", nil
	}
	dir := filepath.Join(m.Etat, "proxy-historique", cible)
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return "", err
	}
	nom := m.Now().UTC().Format("20060102T150405Z") + "-" + suffixe(commit) + ".compose.yaml"
	if err := os.WriteFile(filepath.Join(dir, nom), []byte(configuration), 0o600); err != nil {
		return "", err
	}
	ents, err := os.ReadDir(dir)
	if err != nil {
		return "", err
	}
	var noms []string
	for _, e := range ents {
		noms = append(noms, e.Name())
	}
	sort.Sort(sort.Reverse(sort.StringSlice(noms)))
	for i := m.Cfg.Historique; i < len(noms); i++ {
		os.Remove(filepath.Join(dir, noms[i]))
	}
	return nom, nil
}

func suffixe(c string) string {
	var b []rune
	for _, r := range c {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || (r >= 'A' && r <= 'Z') {
			b = append(b, r)
		}
		if len(b) >= 12 {
			break
		}
	}
	if len(b) == 0 {
		return "inconnu"
	}
	return string(b)
}
