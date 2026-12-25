package writer

import (
	"crypto/rand"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strings"
	"time"
)

// Config décrit les dossiers de travail. Aucun chemin ne vient de l'appelant de la gateway.
type Config struct {
	Cible         string // dossier surveillé par Traefik
	Historique    string // dossier des sauvegardes, HORS de Cible
	HistoriqueMax int    // nombre d'entrées conservées (1 à 50)
	Maintenant    func() time.Time
}

// Resultat est la ligne JSON finale du conteneur.
type Resultat struct {
	OK         bool     `json:"ok"`
	Erreur     string   `json:"erreur,omitempty"`
	Ecrits     []string `json:"ecrits,omitempty"`
	Supprimes  []string `json:"supprimes,omitempty"`
	Inchanges  []string `json:"inchanges,omitempty"`
	SHA256     string   `json:"sha256,omitempty"`
	Sauvegarde string   `json:"sauvegarde,omitempty"`
	Premiere   bool     `json:"premiere,omitempty"`
}

type manifeste struct {
	Fichiers map[string]string `json:"fichiers"` // nom -> sha256
}

type meta struct {
	Commit    string            `json:"commit"`
	Date      string            `json:"date"`
	Operation string            `json:"operation"`
	Premiere  bool              `json:"premiere"`
	Gere      map[string]string `json:"gere"` // manifeste avant le changement (vide à la première synchronisation)
}

var reEntree = regexp.MustCompile(`^\d{8}T\d{6}Z-[a-z0-9_.-]{1,40}$`)

func (c *Config) maintenant() time.Time {
	if c.Maintenant != nil {
		return c.Maintenant().UTC()
	}
	return time.Now().UTC()
}

func (c *Config) verifier() error {
	if c.Cible == "" || c.Historique == "" {
		return errors.New("dossiers non configurés")
	}
	cible, err1 := filepath.Abs(c.Cible)
	histo, err2 := filepath.Abs(c.Historique)
	if err1 != nil || err2 != nil {
		return errors.New("chemins invalides")
	}
	if histo == cible || strings.HasPrefix(histo, cible+string(os.PathSeparator)) {
		return errors.New("l'historique ne doit pas être dans le dossier surveillé")
	}
	if c.HistoriqueMax < 1 || c.HistoriqueMax > 50 {
		return fmt.Errorf("historique : %d hors de 1..50", c.HistoriqueMax)
	}
	return nil
}

func sha(b []byte) string { s := sha256.Sum256(b); return hex.EncodeToString(s[:]) }

func listerFichiers(dir string) (map[string][]byte, error) {
	ents, err := os.ReadDir(dir)
	if err != nil {
		return nil, err
	}
	out := map[string][]byte{}
	for _, e := range ents {
		if !e.Type().IsRegular() || e.Name() == NomManifeste || strings.HasSuffix(e.Name(), extensionTemporaire) {
			continue
		}
		b, err := os.ReadFile(filepath.Join(dir, e.Name()))
		if err != nil {
			return nil, err
		}
		out[e.Name()] = b
	}
	return out, nil
}

func lireManifeste(dir string) (*manifeste, error) {
	b, err := os.ReadFile(filepath.Join(dir, NomManifeste))
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var m manifeste
	if err := json.Unmarshal(b, &m); err != nil {
		return nil, fmt.Errorf("manifeste illisible : %w", err)
	}
	if m.Fichiers == nil {
		m.Fichiers = map[string]string{}
	}
	return &m, nil
}

func ecrireAtomique(dir, nom string, contenu []byte) error {
	tmp := make([]byte, 6)
	if _, err := rand.Read(tmp); err != nil {
		return err
	}
	chemin := filepath.Join(dir, "."+nom+"."+hex.EncodeToString(tmp)+extensionTemporaire)
	f, err := os.OpenFile(chemin, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0o644)
	if err != nil {
		return err
	}
	if _, err := f.Write(contenu); err != nil {
		f.Close()
		os.Remove(chemin)
		return err
	}
	if err := f.Sync(); err != nil {
		f.Close()
		os.Remove(chemin)
		return err
	}
	if err := f.Close(); err != nil {
		os.Remove(chemin)
		return err
	}
	if err := os.Chmod(chemin, 0o644); err != nil {
		os.Remove(chemin)
		return err
	}
	if err := os.Rename(chemin, filepath.Join(dir, nom)); err != nil {
		os.Remove(chemin)
		return err
	}
	return syncDir(dir)
}

func syncDir(dir string) error {
	d, err := os.Open(dir)
	if err != nil {
		return err
	}
	defer d.Close()
	return d.Sync()
}

func nettoyerTemporaires(dir string) {
	ents, _ := os.ReadDir(dir)
	for _, e := range ents {
		if strings.HasSuffix(e.Name(), extensionTemporaire) && strings.HasPrefix(e.Name(), ".") {
			os.Remove(filepath.Join(dir, e.Name()))
		}
	}
}

func suffixeCommit(commit string) string {
	c := strings.ToLower(commit)
	var b strings.Builder
	for _, r := range c {
		if (r >= 'a' && r <= 'z') || (r >= '0' && r <= '9') || r == '-' || r == '.' || r == '_' {
			b.WriteRune(r)
		}
		if b.Len() >= 12 {
			break
		}
	}
	if b.Len() == 0 {
		return "inconnu"
	}
	return b.String()
}

// sauvegarder copie l'état courant dans l'historique avant toute modification.
// premiere : tout le dossier (fichiers manuels compris) ; sinon seulement les fichiers gérés.
func (c *Config) sauvegarder(existants map[string][]byte, man *manifeste, commit, operation string) (string, error) {
	if err := os.MkdirAll(c.Historique, 0o755); err != nil {
		return "", err
	}
	id := c.maintenant().Format("20060102T150405Z") + "-" + suffixeCommit(commit)
	tmp := filepath.Join(c.Historique, "."+id+extensionTemporaire)
	final := filepath.Join(c.Historique, id)
	if _, err := os.Stat(final); err == nil {
		return "", fmt.Errorf("entrée d'historique déjà existante : %s", id)
	}
	if err := os.MkdirAll(filepath.Join(tmp, "fichiers"), 0o755); err != nil {
		return "", err
	}
	m := meta{Commit: commit, Date: c.maintenant().Format(time.RFC3339), Operation: operation, Premiere: man == nil, Gere: map[string]string{}}
	if man != nil {
		for k, v := range man.Fichiers {
			m.Gere[k] = v
		}
	}
	for nom, b := range existants {
		if man != nil {
			if _, gere := man.Fichiers[nom]; !gere {
				continue
			}
		}
		if err := os.WriteFile(filepath.Join(tmp, "fichiers", nom), b, 0o644); err != nil {
			os.RemoveAll(tmp)
			return "", err
		}
	}
	mb, _ := json.MarshalIndent(m, "", "  ")
	if err := os.WriteFile(filepath.Join(tmp, "meta.json"), mb, 0o644); err != nil {
		os.RemoveAll(tmp)
		return "", err
	}
	if err := os.Rename(tmp, final); err != nil {
		os.RemoveAll(tmp)
		return "", err
	}
	return id, nil
}

// Lister renvoie les identifiants de l'historique, du plus récent au plus ancien.
func (c *Config) Lister() ([]string, error) {
	ents, err := os.ReadDir(c.Historique)
	if errors.Is(err, os.ErrNotExist) {
		return nil, nil
	}
	if err != nil {
		return nil, err
	}
	var ids []string
	for _, e := range ents {
		if e.IsDir() && reEntree.MatchString(e.Name()) {
			ids = append(ids, e.Name())
		}
	}
	sort.Sort(sort.Reverse(sort.StringSlice(ids)))
	return ids, nil
}

func (c *Config) tourner() error {
	ids, err := c.Lister()
	if err != nil {
		return err
	}
	for i := c.HistoriqueMax; i < len(ids); i++ {
		if err := os.RemoveAll(filepath.Join(c.Historique, ids[i])); err != nil {
			return err
		}
	}
	return nil
}

func empreinteLot(fichiers map[string][]byte) string {
	noms := make([]string, 0, len(fichiers))
	for n := range fichiers {
		noms = append(noms, n)
	}
	sort.Strings(noms)
	h := sha256.New()
	for _, n := range noms {
		h.Write([]byte(n + "\x00" + sha(fichiers[n]) + "\n"))
	}
	return hex.EncodeToString(h.Sum(nil))
}

// Appliquer sauvegarde puis écrit le lot, supprime les fichiers gérés disparus, met à jour le manifeste.
func (c *Config) Appliquer(l Lot) (res Resultat, err error) {
	return c.appliquer(l, "appliquer")
}

func (c *Config) appliquer(l Lot, operation string) (res Resultat, err error) {
	if err = c.verifier(); err != nil {
		return res, err
	}
	if err = os.MkdirAll(c.Cible, 0o755); err != nil {
		return res, err
	}
	nettoyerTemporaires(c.Cible)
	existants, err := listerFichiers(c.Cible)
	if err != nil {
		return res, err
	}
	noms := map[string]bool{}
	for n := range existants {
		noms[n] = true
	}
	if err = Valider(l, noms); err != nil {
		return res, err
	}
	man, err := lireManifeste(c.Cible)
	if err != nil {
		return res, err
	}
	premiere := man == nil
	if !premiere {
		for nom := range l.Fichiers {
			if _, existe := existants[nom]; !existe {
				continue
			}
			if _, gere := man.Fichiers[nom]; !gere {
				return res, fmt.Errorf("%s existe déjà et n'est pas géré (fichier manuel) : refusé", nom)
			}
		}
	}
	res.Premiere = premiere
	res.SHA256 = empreinteLot(l.Fichiers)
	if res.Sauvegarde, err = c.sauvegarder(existants, man, l.Commit, operation); err != nil {
		return res, fmt.Errorf("sauvegarde impossible, rien n'a été écrit : %w", err)
	}

	// Certificats d'abord : une configuration qui les référence ne doit jamais précéder leur présence.
	ordre := make([]string, 0, len(l.Fichiers))
	for n := range l.Fichiers {
		ordre = append(ordre, n)
	}
	sort.Slice(ordre, func(i, j int) bool {
		ci, cj := strings.HasSuffix(ordre[i], ".crt"), strings.HasSuffix(ordre[j], ".crt")
		if ci != cj {
			return ci
		}
		return ordre[i] < ordre[j]
	})
	nouveau := &manifeste{Fichiers: map[string]string{}}
	for _, nom := range ordre {
		b := l.Fichiers[nom]
		nouveau.Fichiers[nom] = sha(b)
		if actuel, ok := existants[nom]; ok && sha(actuel) == nouveau.Fichiers[nom] {
			res.Inchanges = append(res.Inchanges, nom)
			continue
		}
		if err = ecrireAtomique(c.Cible, nom, b); err != nil {
			return res, fmt.Errorf("écriture de %s : %w", nom, err)
		}
		res.Ecrits = append(res.Ecrits, nom)
	}
	if man != nil {
		var obsoletes []string
		for nom := range man.Fichiers {
			if _, reste := l.Fichiers[nom]; !reste {
				obsoletes = append(obsoletes, nom)
			}
		}
		sort.Strings(obsoletes)
		for _, nom := range obsoletes {
			if err = os.Remove(filepath.Join(c.Cible, nom)); err != nil && !errors.Is(err, os.ErrNotExist) {
				return res, fmt.Errorf("suppression de %s : %w", nom, err)
			}
			res.Supprimes = append(res.Supprimes, nom)
		}
	}
	mb, _ := json.MarshalIndent(nouveau, "", "  ")
	if err = ecrireAtomique(c.Cible, NomManifeste, mb); err != nil {
		return res, fmt.Errorf("manifeste : %w", err)
	}
	if err = c.tourner(); err != nil {
		return res, fmt.Errorf("rotation de l'historique : %w", err)
	}
	res.OK = true
	return res, nil
}

// Restaurer remet le dossier dans l'état d'une entrée d'historique (l'état actuel est lui-même sauvegardé d'abord).
func (c *Config) Restaurer(id string) (res Resultat, err error) {
	if err = c.verifier(); err != nil {
		return res, err
	}
	if !reEntree.MatchString(id) {
		return res, fmt.Errorf("identifiant d'historique invalide : %q", id)
	}
	base := filepath.Join(c.Historique, id)
	mb, err := os.ReadFile(filepath.Join(base, "meta.json"))
	if err != nil {
		return res, fmt.Errorf("entrée introuvable : %w", err)
	}
	var m meta
	if err = json.Unmarshal(mb, &m); err != nil {
		return res, err
	}
	fichiers, err := listerFichiers(filepath.Join(base, "fichiers"))
	if err != nil && !errors.Is(err, os.ErrNotExist) {
		return res, err
	}
	if fichiers == nil {
		fichiers = map[string][]byte{}
	}
	for nom, b := range fichiers {
		if !NomValide(nom) {
			return res, fmt.Errorf("entrée corrompue : %q", nom)
		}
		if m.Gere[nom] != "" && m.Gere[nom] != sha(b) {
			return res, fmt.Errorf("entrée corrompue : empreinte de %s", nom)
		}
	}
	nettoyerTemporaires(c.Cible)
	existants, err := listerFichiers(c.Cible)
	if err != nil {
		return res, err
	}
	man, err := lireManifeste(c.Cible)
	if err != nil {
		return res, err
	}
	res.Sauvegarde, err = c.sauvegarder(existants, man, "restauration-"+id, "restaurer")
	if err != nil {
		return res, fmt.Errorf("sauvegarde impossible, rien n'a été restauré : %w", err)
	}
	for nom, b := range fichiers {
		if actuel, ok := existants[nom]; ok && sha(actuel) == sha(b) {
			res.Inchanges = append(res.Inchanges, nom)
			continue
		}
		if err = ecrireAtomique(c.Cible, nom, b); err != nil {
			return res, err
		}
		res.Ecrits = append(res.Ecrits, nom)
	}
	if man != nil {
		for nom := range man.Fichiers {
			if _, reste := fichiers[nom]; reste {
				continue
			}
			if err = os.Remove(filepath.Join(c.Cible, nom)); err != nil && !errors.Is(err, os.ErrNotExist) {
				return res, err
			}
			res.Supprimes = append(res.Supprimes, nom)
		}
	}
	if len(m.Gere) == 0 {
		// retour à l'état « jamais synchronisé »
		if err = os.Remove(filepath.Join(c.Cible, NomManifeste)); err != nil && !errors.Is(err, os.ErrNotExist) {
			return res, err
		}
	} else {
		mn, _ := json.MarshalIndent(&manifeste{Fichiers: m.Gere}, "", "  ")
		if err = ecrireAtomique(c.Cible, NomManifeste, mn); err != nil {
			return res, err
		}
	}
	if err = c.tourner(); err != nil {
		return res, err
	}
	res.OK = true
	return res, nil
}
