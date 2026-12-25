package editeur

import (
	"regexp"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
)

var (
	reLigneProps = regexp.MustCompile(`^(\s*)([^\s=:#!\\][^\s=:\\]*)(\s*[=:]\s*|\s+)(.*)$`)
	// ${NOM:défaut} : valeur Spring avec variable d'environnement ; seul le défaut est remplacé, la surcharge par l'environnement reste possible.
	rePlaceholder = regexp.MustCompile(`^\$\{([^:{}]+):([^{}]*)\}$`)
)

func echapperProps(v string) string { return strings.ReplaceAll(v, `\`, `\\`) }

// continuation : la ligne se termine par un nombre impair d'antislashs (la valeur continue sur la ligne suivante).
func continuation(texte string) bool {
	n := 0
	for i := len(texte) - 1; i >= 0 && texte[i] == '\\'; i-- {
		n++
	}
	return n%2 == 1
}

// ecrireProperties : remplace la valeur de la dernière ligne qui définit la clé (dernière occurrence = valeur effective pour Java),
// ou ajoute « clé=valeur » en fin de fichier. Une valeur « ${NOM:défaut} » voit son défaut remplacé.
func ecrireProperties(b []byte, e crons.Ecriture) ([]byte, bool, error) {
	ls := lignes(b)
	cible := -1
	for i := 0; i < len(ls); i++ {
		texte, _ := separerFin(ls[i])
		t := strings.TrimLeft(texte, " \t\f")
		if t == "" || t[0] == '#' || t[0] == '!' {
			continue
		}
		m := reLigneProps.FindStringSubmatch(texte)
		if m != nil && m[2] == e.Chemin {
			cible = i
		}
		for continuation(texte) && i+1 < len(ls) { // lignes de continuation : jamais des clés
			i++
			texte, _ = separerFin(ls[i])
		}
	}
	valeur := echapperProps(e.Valeur)
	if cible < 0 {
		return ajouter(b, e.Chemin+"="+valeur), true, nil
	}
	// fin2 : fin (exclue) de la ligne logique, lignes de continuation comprises
	fin2 := cible
	for {
		t, _ := separerFin(ls[fin2])
		fin2++
		if !continuation(t) || fin2 >= len(ls) {
			break
		}
	}
	texte, _ := separerFin(ls[cible])
	_, fin := separerFin(ls[fin2-1])
	m := reLigneProps.FindStringSubmatch(texte)
	ancienne, nouvelle := m[4], valeur
	if p := rePlaceholder.FindStringSubmatch(strings.TrimRight(ancienne, " \t")); p != nil && fin2 == cible+1 {
		nouvelle = "${" + p[1] + ":" + valeur + "}" + ancienne[len(strings.TrimRight(ancienne, " \t")):] // espaces de fin conservés
	}
	if ancienne == nouvelle && fin2 == cible+1 {
		return b, false, nil
	}
	// la valeur et ses lignes de continuation sont remplacées par la seule nouvelle valeur
	out := append([]string{}, ls[:cible]...)
	out = append(out, m[1]+m[2]+m[3]+nouvelle+fin)
	out = append(out, ls[fin2:]...)
	return []byte(strings.Join(out, "")), true, nil
}
