// Package writer pose la configuration dynamique de Traefik dans un dossier hôte :
// validation stricte, sauvegarde préalable, écriture atomique, historique de X changements.
package writer

import (
	"bytes"
	"crypto/x509"
	"encoding/pem"
	"errors"
	"fmt"
	"path"
	"regexp"
	"strings"

	"gopkg.in/yaml.v3"
)

// Limites par défaut (la gateway peut les resserrer, jamais les élargir au-delà de ces plafonds).
const (
	MaxFichiers         = 32
	MaxOctetsFichier    = 64 * 1024
	MaxOctetsTotal      = 256 * 1024
	CheminTraefik       = "/traefik/dynamic/" // chemin vu par le conteneur du proxy Coolify
	NomManifeste        = ".gere-par-deployer.json"
	extensionTemporaire = ".tmp"
)

var reNom = regexp.MustCompile(`^[a-z0-9][a-z0-9._-]{0,63}\.(ya?ml|crt)$`)

// Lot est le contenu à poser : nom de fichier -> octets.
type Lot struct {
	Commit   string            `json:"commit"`
	Fichiers map[string][]byte `json:"fichiers"`
}

// NomValide indique si le nom est un nom plat autorisé.
func NomValide(nom string) bool {
	return reNom.MatchString(nom) && !strings.Contains(nom, "..") && path.Base(nom) == nom
}

// Valider contrôle un lot complet. existants = noms déjà présents dans le dossier cible
// (pour résoudre les références caFiles vers des fichiers déjà posés).
func Valider(l Lot, existants map[string]bool) error {
	if len(l.Fichiers) == 0 {
		return errors.New("lot vide")
	}
	if len(l.Fichiers) > MaxFichiers {
		return fmt.Errorf("trop de fichiers (%d > %d)", len(l.Fichiers), MaxFichiers)
	}
	total := 0
	for nom, contenu := range l.Fichiers {
		if !NomValide(nom) {
			return fmt.Errorf("nom de fichier refusé : %q", nom)
		}
		if len(contenu) == 0 {
			return fmt.Errorf("%s : fichier vide", nom)
		}
		if len(contenu) > MaxOctetsFichier {
			return fmt.Errorf("%s : trop gros (%d octets)", nom, len(contenu))
		}
		total += len(contenu)
		if bytes.Contains(contenu, []byte("PRIVATE KEY")) {
			return fmt.Errorf("%s : clé privée refusée", nom)
		}
		switch {
		case strings.HasSuffix(nom, ".crt"):
			if err := validerCertificat(contenu); err != nil {
				return fmt.Errorf("%s : %w", nom, err)
			}
		default:
			if err := validerYAML(nom, contenu, l.Fichiers, existants); err != nil {
				return err
			}
		}
	}
	if total > MaxOctetsTotal {
		return fmt.Errorf("lot trop gros (%d octets)", total)
	}
	return nil
}

func validerCertificat(b []byte) error {
	n := 0
	for {
		var blk *pem.Block
		blk, b = pem.Decode(b)
		if blk == nil {
			break
		}
		if blk.Type != "CERTIFICATE" {
			return fmt.Errorf("bloc PEM %q refusé", blk.Type)
		}
		if _, err := x509.ParseCertificate(blk.Bytes); err != nil {
			return fmt.Errorf("certificat invalide : %w", err)
		}
		n++
	}
	if n == 0 {
		return errors.New("aucun certificat PEM")
	}
	if len(bytes.TrimSpace(b)) != 0 {
		return errors.New("contenu inattendu après les certificats")
	}
	return nil
}

func validerYAML(nom string, contenu []byte, lot map[string][]byte, existants map[string]bool) error {
	var doc any
	if err := yaml.Unmarshal(contenu, &doc); err != nil {
		return fmt.Errorf("%s : YAML invalide : %w", nom, err)
	}
	if doc == nil {
		return fmt.Errorf("%s : document vide", nom)
	}
	var refs []string
	collecterFichiers(doc, &refs)
	for _, ref := range refs {
		if !strings.HasPrefix(ref, CheminTraefik) {
			return fmt.Errorf("%s : chemin %q hors de %s", nom, ref, CheminTraefik)
		}
		cible := strings.TrimPrefix(ref, CheminTraefik)
		if !NomValide(cible) {
			return fmt.Errorf("%s : référence %q invalide", nom, ref)
		}
		if _, ok := lot[cible]; !ok && !existants[cible] {
			return fmt.Errorf("%s : fichier référencé absent : %s", nom, cible)
		}
	}
	return nil
}

// collecterFichiers relève les valeurs des clés caFiles, certFile et keyFile (listes ou chaînes).
func collecterFichiers(v any, out *[]string) {
	switch t := v.(type) {
	case map[string]any:
		for k, val := range t {
			switch k {
			case "caFiles":
				if l, ok := val.([]any); ok {
					for _, e := range l {
						if s, ok := e.(string); ok {
							*out = append(*out, s)
						}
					}
				}
			case "certFile", "keyFile":
				if s, ok := val.(string); ok {
					*out = append(*out, s)
				}
			}
			collecterFichiers(val, out)
		}
	case []any:
		for _, e := range t {
			collecterFichiers(e, out)
		}
	}
}
