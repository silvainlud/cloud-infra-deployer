package editeur

import (
	"bytes"
	"errors"
	"fmt"
	"io"
	"strings"

	"gopkg.in/yaml.v3"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
)

// ecrireYAML : fixe la chaîne e.Valeur au chemin « a.b[0].c ». Quand la valeur existe déjà comme scalaire sur une seule ligne, seul son
// texte est remplacé (le reste du fichier reste octet pour octet identique). Sinon (chemin à créer, valeur nulle ou multiligne), le
// document est ré-encodé avec yaml.v3 (Node) : commentaires et ordre des clés conservés, mise en forme normalisée.
func ecrireYAML(b []byte, e crons.Ecriture) ([]byte, bool, error) {
	segs, err := crons.SegmentsYAML(e.Chemin)
	if err != nil {
		return nil, false, err
	}
	var doc yaml.Node
	dec := yaml.NewDecoder(bytes.NewReader(b))
	if err := dec.Decode(&doc); err != nil {
		if errors.Is(err, io.EOF) { // fichier vide ou réduit à des commentaires
			racine := &yaml.Node{Kind: yaml.MappingNode, Tag: "!!map"}
			if err := creer(racine, segs, e.Valeur); err != nil {
				return nil, false, err
			}
			rendu, err := encoder(&yaml.Node{Kind: yaml.DocumentNode, Content: []*yaml.Node{racine}}, 2)
			if err != nil {
				return nil, false, err
			}
			return append(b[:len(b):len(b)], append(sautSiNecessaire(b), rendu...)...), true, nil
		}
		return nil, false, fmt.Errorf("YAML illisible : %w", err)
	}
	var extra yaml.Node
	if err := dec.Decode(&extra); !errors.Is(err, io.EOF) {
		return nil, false, errors.New("un seul document YAML est attendu")
	}
	if len(doc.Content) != 1 {
		return nil, false, errors.New("document YAML vide")
	}
	racine := doc.Content[0]
	if racine.Kind == yaml.ScalarNode && racine.Tag == "!!null" {
		racine.Kind, racine.Tag, racine.Value, racine.Style = yaml.MappingNode, "!!map", "", 0
	}
	noeud, reste, err := descendre(racine, segs)
	if err != nil {
		return nil, false, err
	}
	if len(reste) == 0 { // le chemin existe
		switch {
		case noeud.Kind != yaml.ScalarNode:
			return nil, false, errors.New("la valeur existante n'est pas un scalaire (mapping ou séquence) : refus de l'écraser")
		case noeud.Tag != "!!null" && noeud.Value == e.Valeur && (noeud.Style&(yaml.DoubleQuotedStyle|yaml.SingleQuotedStyle) != 0 || noeud.ShortTag() == "!!str"):
			return b, false, nil
		}
		if sortie, ok := remplacerEnLigne(b, noeud, e.Valeur); ok {
			return sortie, true, nil
		}
		noeud.Tag, noeud.Value = "!!str", e.Valeur
		noeud.Style &= yaml.DoubleQuotedStyle | yaml.SingleQuotedStyle
	} else if err := creer(noeud, reste, e.Valeur); err != nil {
		return nil, false, err
	}
	rendu, err := encoder(&doc, indentation(b))
	if err != nil {
		return nil, false, err
	}
	return rendu, true, nil
}

// descendre suit le chemin tant qu'il existe ; renvoie le dernier nœud atteint et les segments restants à créer.
func descendre(n *yaml.Node, segs []crons.SegmentYAML) (*yaml.Node, []crons.SegmentYAML, error) {
	for i, s := range segs {
		if n.Kind == yaml.AliasNode {
			return nil, nil, errors.New("alias YAML sur le chemin : non pris en charge")
		}
		if n.Kind == yaml.ScalarNode && n.Tag == "!!null" && i > 0 { // « a: » sans valeur : devient un mapping ou une séquence
			if s.EstIndice {
				n.Kind, n.Tag = yaml.SequenceNode, "!!seq"
			} else {
				n.Kind, n.Tag = yaml.MappingNode, "!!map"
			}
			n.Value, n.Style = "", 0
		}
		if s.EstIndice {
			if n.Kind != yaml.SequenceNode {
				return nil, nil, fmt.Errorf("[%d] : la valeur n'est pas une séquence", s.Indice)
			}
			switch {
			case s.Indice < len(n.Content):
				n = n.Content[s.Indice]
			case s.Indice == len(n.Content):
				return n, segs[i:], nil
			default:
				return nil, nil, fmt.Errorf("indice [%d] hors de la séquence (%d éléments)", s.Indice, len(n.Content))
			}
			continue
		}
		if n.Kind != yaml.MappingNode {
			return nil, nil, fmt.Errorf("%q : la valeur parente n'est pas un mapping", s.Cle)
		}
		trouve := (*yaml.Node)(nil)
		for j := 0; j+1 < len(n.Content); j += 2 {
			if n.Content[j].Value == s.Cle {
				trouve = n.Content[j+1]
			}
		}
		if trouve == nil {
			return n, segs[i:], nil
		}
		n = trouve
	}
	return n, nil, nil
}

// creer ajoute les segments manquants sous n (mapping ou séquence) jusqu'à la valeur.
func creer(n *yaml.Node, segs []crons.SegmentYAML, valeur string) error {
	for i, s := range segs {
		enfant := &yaml.Node{}
		switch {
		case s.EstIndice && n.Kind == yaml.SequenceNode:
			n.Content = append(n.Content, enfant)
		case !s.EstIndice && n.Kind == yaml.MappingNode:
			n.Content = append(n.Content, &yaml.Node{Kind: yaml.ScalarNode, Tag: "!!str", Value: s.Cle}, enfant)
		default:
			return errors.New("chemin incompatible avec la structure du fichier")
		}
		if i+1 < len(segs) { // le type du nœud intermédiaire dépend du segment suivant
			if segs[i+1].EstIndice {
				enfant.Kind, enfant.Tag = yaml.SequenceNode, "!!seq"
			} else {
				enfant.Kind, enfant.Tag = yaml.MappingNode, "!!map"
			}
		}
		n = enfant
	}
	n.Kind, n.Tag, n.Value, n.Style = yaml.ScalarNode, "!!str", valeur, 0
	return nil
}

func encoder(n *yaml.Node, indent int) ([]byte, error) {
	var buf bytes.Buffer
	enc := yaml.NewEncoder(&buf)
	enc.SetIndent(indent)
	if err := enc.Encode(n); err != nil {
		return nil, fmt.Errorf("encodage YAML : %w", err)
	}
	if err := enc.Close(); err != nil {
		return nil, err
	}
	return buf.Bytes(), nil
}

func sautSiNecessaire(b []byte) []byte {
	if len(b) > 0 && b[len(b)-1] != '\n' {
		return []byte("\n")
	}
	return nil
}

// indentation : pas d'indentation du fichier (premier niveau indenté d'un mapping), 2 par défaut.
func indentation(b []byte) int {
	for _, l := range strings.Split(string(b), "\n") {
		t := strings.TrimLeft(l, " ")
		if n := len(l) - len(t); n > 0 && t != "" && t[0] != '#' && t[0] != '-' {
			if n >= 2 && n <= 8 {
				return n
			}
			break
		}
	}
	return 2
}

// remplacerEnLigne remplace le texte d'un scalaire écrit sur une seule ligne (plain, ou entre guillemets), sans toucher au reste.
// Faux si la position n'est pas fiable (valeur nulle, multiligne, bloc littéral, lignes à tabulations…).
func remplacerEnLigne(b []byte, n *yaml.Node, valeur string) ([]byte, bool) {
	if n.Kind != yaml.ScalarNode || n.Tag == "!!null" || n.Line < 1 || n.Column < 1 || n.Style&(yaml.LiteralStyle|yaml.FoldedStyle|yaml.TaggedStyle) != 0 || n.Anchor != "" {
		return nil, false
	}
	ls := lignes(b)
	if n.Line > len(ls) {
		return nil, false
	}
	texte, fin := separerFin(ls[n.Line-1])
	r := []rune(texte)
	debut := n.Column - 1
	if debut >= len(r) {
		return nil, false
	}
	var finIdx int
	var neuf string
	switch {
	case n.Style&yaml.DoubleQuotedStyle != 0:
		if r[debut] != '"' {
			return nil, false
		}
		finIdx = -1
		for i := debut + 1; i < len(r); i++ {
			if r[i] == '\\' {
				i++
			} else if r[i] == '"' {
				finIdx = i + 1
				break
			}
		}
		neuf = `"` + strings.NewReplacer(`\`, `\\`, `"`, `\"`).Replace(valeur) + `"`
	case n.Style&yaml.SingleQuotedStyle != 0:
		if r[debut] != '\'' {
			return nil, false
		}
		finIdx = -1
		for i := debut + 1; i < len(r); i++ {
			if r[i] == '\'' {
				if i+1 < len(r) && r[i+1] == '\'' {
					i++
					continue
				}
				finIdx = i + 1
				break
			}
		}
		neuf = "'" + strings.ReplaceAll(valeur, "'", "''") + "'"
	default:
		// plain : jusqu'à « # » précédé d'une espace, ou la fin de la ligne
		reste := string(r[debut:])
		brut := reste
		if i := strings.Index(reste, " #"); i >= 0 {
			brut = reste[:i]
		}
		brut = strings.TrimRight(brut, " \t")
		if brut != n.Value || strings.ContainsAny(brut, ",]}") && strings.ContainsAny(string(r[:debut]), "[{") {
			return nil, false
		}
		finIdx = debut + len([]rune(brut))
		out, err := yaml.Marshal(valeur)
		if err != nil {
			return nil, false
		}
		neuf = strings.TrimRight(string(out), "\n")
		if strings.Contains(neuf, "\n") {
			return nil, false
		}
	}
	if finIdx < 0 {
		return nil, false
	}
	if n.Style&(yaml.DoubleQuotedStyle|yaml.SingleQuotedStyle) != 0 && string(r[debut:finIdx]) != "" {
		// vérification : le texte repéré est bien la valeur actuelle du nœud
		if lu := lireGuillemets(string(r[debut:finIdx])); lu != n.Value {
			return nil, false
		}
	}
	ls[n.Line-1] = string(r[:debut]) + neuf + string(r[finIdx:]) + fin
	return []byte(strings.Join(ls, "")), true
}

// lireGuillemets décode un scalaire entre guillemets d'une ligne (le même que celui de yaml.v3 pour les cas courants).
func lireGuillemets(s string) string {
	var v string
	if err := yaml.Unmarshal([]byte(s), &v); err != nil {
		return "\x00"
	}
	return v
}
