package editeur

import (
	"regexp"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
)

var (
	reLigneEnv = regexp.MustCompile(`^(\s*(?:export\s+)?)([A-Za-z_][A-Za-z0-9_]*)(\s*=\s*)(.*)$`)
	reSimple   = regexp.MustCompile(`^[A-Za-z0-9_@%+=:,./-]+$`)
)

// valeurEnv sépare la valeur lue (sans guillemets), le guillemet utilisé et ce qui suit la valeur (commentaire de fin de ligne compris).
func valeurEnv(reste string) (valeur, guillemet, queue string) {
	if reste != "" && (reste[0] == '"' || reste[0] == '\'') {
		q := reste[0]
		for i := 1; i < len(reste); i++ {
			if q == '"' && reste[i] == '\\' {
				i++
				continue
			}
			if reste[i] == q {
				return reste[1:i], string(q), reste[i+1:]
			}
		}
		return reste, "", "" // guillemet non fermé : valeur brute
	}
	if i := strings.Index(reste, " #"); i >= 0 {
		return strings.TrimRight(reste[:i], " \t"), "", reste[len(strings.TrimRight(reste[:i], " \t")):]
	}
	if i := strings.Index(reste, "\t#"); i >= 0 {
		return strings.TrimRight(reste[:i], " \t"), "", reste[len(strings.TrimRight(reste[:i], " \t")):]
	}
	return strings.TrimRight(reste, " \t"), "", reste[len(strings.TrimRight(reste, " \t")):]
}

func rendreEnv(v, guillemetAncien string) string {
	switch {
	case guillemetAncien == `"` && !strings.ContainsAny(v, `"\`):
		return `"` + v + `"`
	case guillemetAncien == "'" && !strings.Contains(v, "'"):
		return "'" + v + "'"
	case reSimple.MatchString(v):
		return v
	case !strings.Contains(v, "'"):
		return "'" + v + "'"
	}
	return `"` + strings.NewReplacer(`\`, `\\`, `"`, `\"`).Replace(v) + `"`
}

// ecrireDotenv : remplace la valeur de la dernière ligne « [export ]CLE=valeur » (guillemets et commentaire de fin de ligne conservés),
// ou ajoute « CLE=valeur » en fin de fichier.
func ecrireDotenv(b []byte, e crons.Ecriture) ([]byte, bool, error) {
	ls := lignes(b)
	cible := -1
	for i, l := range ls {
		texte, _ := separerFin(l)
		if t := strings.TrimLeft(texte, " \t"); t == "" || t[0] == '#' {
			continue
		}
		if m := reLigneEnv.FindStringSubmatch(texte); m != nil && m[2] == e.Chemin {
			cible = i
		}
	}
	if cible < 0 {
		return ajouter(b, e.Chemin+"="+rendreEnv(e.Valeur, "")), true, nil
	}
	texte, fin := separerFin(ls[cible])
	m := reLigneEnv.FindStringSubmatch(texte)
	ancienne, guillemet, queue := valeurEnv(m[4])
	if ancienne == e.Valeur {
		return b, false, nil
	}
	ls[cible] = m[1] + m[2] + m[3] + rendreEnv(e.Valeur, guillemet) + queue + fin
	return []byte(strings.Join(ls, "")), true, nil
}
