package crons

import (
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strconv"
	"strings"
)

// TailleMaxDestination : taille maximale d'un fichier de destination.
const TailleMaxDestination = 1 << 20

var (
	reCheminProperties = regexp.MustCompile(`^[A-Za-z0-9_][A-Za-z0-9_.\-\[\]]{0,199}$`)
	reCheminDotenv     = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]{0,127}$`)
	reSegmentYAML      = regexp.MustCompile(`^([A-Za-z0-9_-]+)((?:\[[0-9]{1,4}\])*)$`)
)

// SegmentYAML : une étape du chemin « a.b[0].c » : une clé, ou un indice de séquence.
type SegmentYAML struct {
	Cle       string
	Indice    int
	EstIndice bool
}

// SegmentsYAML analyse un chemin yaml « a.b[0].c » (sous-ensemble strict : clés simples et indices).
func SegmentsYAML(chemin string) ([]SegmentYAML, error) {
	if chemin == "" || len(chemin) > 200 {
		return nil, errors.New("chemin vide ou trop long")
	}
	var out []SegmentYAML
	for _, part := range strings.Split(chemin, ".") {
		m := reSegmentYAML.FindStringSubmatch(part)
		if m == nil {
			return nil, fmt.Errorf("segment %q invalide (clé simple suivie d'indices éventuels, ex. a.b[0].c)", part)
		}
		out = append(out, SegmentYAML{Cle: m[1]})
		for _, idx := range regexp.MustCompile(`\[([0-9]+)\]`).FindAllStringSubmatch(m[2], -1) {
			n, _ := strconv.Atoi(idx[1])
			out = append(out, SegmentYAML{Indice: n, EstIndice: true})
		}
	}
	return out, nil
}

// ValiderChemin vérifie qu'un chemin est valide pour le format de la destination.
func ValiderChemin(format, chemin string) error {
	switch format {
	case FormatProperties:
		if !reCheminProperties.MatchString(chemin) {
			return errors.New("propriété invalide (lettres, chiffres, « _ », « . », « - », « [ » et « ] », 200 caractères au plus)")
		}
	case FormatDotenv:
		if !reCheminDotenv.MatchString(chemin) {
			return errors.New("nom de variable invalide (^[A-Za-z_][A-Za-z0-9_]*$)")
		}
	case FormatYAML:
		_, err := SegmentsYAML(chemin)
		return err
	default:
		return fmt.Errorf("format %q inconnu", format)
	}
	return nil
}

// ValiderCheminFichier contrôle la forme d'un chemin de fichier : relatif au dépôt, propre, sans « .. », sans antislash.
func ValiderCheminFichier(f string) error {
	switch {
	case f == "":
		return errors.New("chemin vide")
	case len(f) > 200:
		return errors.New("chemin trop long")
	case strings.ContainsAny(f, "\\\x00\n\r"):
		return errors.New("caractère interdit")
	case filepath.IsAbs(f) || strings.HasPrefix(f, "/"):
		return errors.New("chemin absolu interdit : relatif au dépôt attendu")
	case filepath.Clean(f) != f || f == ".":
		return errors.New("chemin non normalisé (pas de « .. », « ./ » ni « // »)")
	}
	for _, p := range strings.Split(f, "/") {
		if p == ".." {
			return errors.New("« .. » interdit")
		}
	}
	return nil
}

// Confiner résout le fichier relatif sous la racine et refuse tout ce qui en sort (lien symbolique compris) ; le fichier doit
// exister, être régulier et ne pas dépasser TailleMaxDestination. Renvoie le chemin réel.
func Confiner(racine, rel string) (string, error) {
	if err := ValiderCheminFichier(rel); err != nil {
		return "", err
	}
	r, err := filepath.EvalSymlinks(racine)
	if err != nil {
		return "", fmt.Errorf("racine illisible : %w", err)
	}
	reel, err := filepath.EvalSymlinks(filepath.Join(r, filepath.FromSlash(rel)))
	if err != nil {
		if os.IsNotExist(err) {
			return "", errors.New("fichier introuvable")
		}
		return "", errors.New("fichier illisible")
	}
	if reel != r && !strings.HasPrefix(reel, r+string(filepath.Separator)) {
		return "", errors.New("le fichier sort du dépôt (lien symbolique ?)")
	}
	st, err := os.Stat(reel)
	switch {
	case err != nil:
		return "", errors.New("fichier illisible")
	case !st.Mode().IsRegular():
		return "", errors.New("ce n'est pas un fichier régulier")
	case st.Size() > TailleMaxDestination:
		return "", fmt.Errorf("fichier trop volumineux (%d octets, maximum %d)", st.Size(), TailleMaxDestination)
	}
	return reel, nil
}
