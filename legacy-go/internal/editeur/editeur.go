// Package editeur écrit des valeurs (URL ou UUID de ping) dans les fichiers de configuration d'un dépôt applicatif : properties
// (style Spring), dotenv et yaml. L'édition est minimale : commentaires, ordre et mise en forme sont conservés, une valeur
// identique laisse le fichier intact (idempotence), et le fichier doit rester dans le dépôt (confinement).
package editeur

import (
	"errors"
	"fmt"
	"os"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
)

// Appliquer renvoie le contenu modifié ; modifie est faux (et le contenu identique) si toutes les valeurs y étaient déjà.
func Appliquer(format string, contenu []byte, ecritures []crons.Ecriture) (sortie []byte, modifie bool, err error) {
	for _, e := range ecritures {
		if strings.ContainsAny(e.Valeur, "\r\n\x00") || e.Valeur == "" {
			return nil, false, errors.New("valeur vide ou contenant un saut de ligne")
		}
		if err := crons.ValiderChemin(format, e.Chemin); err != nil {
			return nil, false, fmt.Errorf("chemin %q : %w", e.Chemin, err)
		}
	}
	sortie = contenu
	for _, e := range ecritures {
		var m bool
		switch format {
		case crons.FormatProperties:
			sortie, m, err = ecrireProperties(sortie, e)
		case crons.FormatDotenv:
			sortie, m, err = ecrireDotenv(sortie, e)
		case crons.FormatYAML:
			sortie, m, err = ecrireYAML(sortie, e)
		default:
			err = fmt.Errorf("format %q inconnu", format)
		}
		if err != nil {
			return nil, false, fmt.Errorf("chemin %q : %w", e.Chemin, err)
		}
		modifie = modifie || m
	}
	return sortie, modifie, nil
}

// Ecrire édite le fichier (relatif à la racine, qu'il ne peut pas quitter) et ne le réécrit que s'il change ; les droits sont conservés.
func Ecrire(racine, fichier, format string, ecritures []crons.Ecriture) (bool, error) {
	chemin, err := crons.Confiner(racine, fichier)
	if err != nil {
		return false, fmt.Errorf("%s : %w", fichier, err)
	}
	b, err := os.ReadFile(chemin)
	if err != nil {
		return false, fmt.Errorf("%s : lecture impossible", fichier)
	}
	sortie, modifie, err := Appliquer(format, b, ecritures)
	if err != nil {
		return false, fmt.Errorf("%s : %w", fichier, err)
	}
	if !modifie {
		return false, nil
	}
	st, err := os.Stat(chemin)
	if err != nil {
		return false, fmt.Errorf("%s : lecture impossible", fichier)
	}
	if err := os.WriteFile(chemin, sortie, st.Mode().Perm()); err != nil {
		return false, fmt.Errorf("%s : écriture impossible", fichier)
	}
	return true, nil
}

// lignes découpe en conservant la fin de ligne de chaque ligne (\n ou \r\n) : un fichier sans fin de ligne finale donne une dernière
// ligne sans fin.
func lignes(b []byte) []string {
	var out []string
	s := string(b)
	for len(s) > 0 {
		i := strings.IndexByte(s, '\n')
		if i < 0 {
			out = append(out, s)
			break
		}
		out = append(out, s[:i+1])
		s = s[i+1:]
	}
	return out
}

// finLigne : « \r\n » si le fichier l'utilise (première fin de ligne), sinon « \n ».
func finLigne(b []byte) string {
	if i := strings.IndexByte(string(b), '\n'); i > 0 && b[i-1] == '\r' {
		return "\r\n"
	}
	return "\n"
}

func separerFin(l string) (texte, fin string) {
	switch {
	case strings.HasSuffix(l, "\r\n"):
		return l[:len(l)-2], "\r\n"
	case strings.HasSuffix(l, "\n"):
		return l[:len(l)-1], "\n"
	}
	return l, ""
}

// ajouter ajoute une ligne en fin de fichier (en terminant au besoin la dernière).
func ajouter(b []byte, ligne string) []byte {
	eol := finLigne(b)
	s := string(b)
	if s != "" && !strings.HasSuffix(s, "\n") {
		s += eol
	}
	return []byte(s + ligne + eol)
}
