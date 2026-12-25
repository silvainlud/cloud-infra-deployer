package fakedatabasus

import (
	_ "embed"
	"fmt"
	"sort"
	"strings"

	"gopkg.in/yaml.v3"
)

//go:embed openapi-v3.67.1-extrait.yaml
var extrait []byte

type contrat struct {
	Components struct {
		Schemas map[string]map[string]any `yaml:"schemas"`
	} `yaml:"components"`
}

func chargerContrat() *contrat {
	var c contrat
	if err := yaml.Unmarshal(extrait, &c); err != nil {
		panic(err)
	}
	return &c
}

// Validateur d'un sous-ensemble d'OpenAPI 3 : type, required, enum, bornes, oneOf avec discriminateur, readOnly refusé
// dans une requête, propriétés inconnues refusées (le serveur réel décode en mode strict : choix conservateur).
type validateur struct{ c *contrat }

func (v validateur) schema(nom string) map[string]any { return v.c.Components.Schemas[nom] }

func (v validateur) resoudre(s map[string]any) map[string]any {
	if ref, ok := s["$ref"].(string); ok {
		n := strings.TrimPrefix(ref, "#/components/schemas/")
		r := v.schema(n)
		if r == nil {
			panic("schéma absent de l'extrait : " + n)
		}
		return r
	}
	return s
}

func asMap(x any) map[string]any {
	m, _ := x.(map[string]any)
	return m
}

func asSlice(x any) []any {
	s, _ := x.([]any)
	return s
}

// Valider renvoie les erreurs de la requête (chemin → détail), triées.
func (v validateur) Valider(nomSchema string, corps any) []string {
	var e []string
	v.val(v.schema(nomSchema), corps, "", &e)
	sort.Strings(e)
	return e
}

func (v validateur) val(s map[string]any, x any, chemin string, e *[]string) {
	s = v.resoudre(s)
	add := func(f string, a ...any) { *e = append(*e, chemin+" : "+fmt.Sprintf(f, a...)) }
	if x == nil {
		if n, _ := s["nullable"].(bool); n {
			return
		}
		add("null interdit")
		return
	}
	if all := asSlice(s["allOf"]); all != nil {
		for _, a := range all {
			v.val(asMap(a), x, chemin, e)
		}
		return
	}
	if one := asSlice(s["oneOf"]); one != nil {
		obj, ok := x.(map[string]any)
		if !ok {
			add("objet attendu")
			return
		}
		d := asMap(s["discriminator"])
		prop, _ := d["propertyName"].(string)
		val, _ := obj[prop].(string)
		cible, ok := asMap(d["mapping"])[val].(string)
		if !ok {
			add("%s=%q inconnu (attendu : %v)", prop, val, cles(asMap(d["mapping"])))
			return
		}
		v.val(map[string]any{"$ref": cible}, x, chemin, e)
		return
	}
	switch s["type"] {
	case "object":
		obj, ok := x.(map[string]any)
		if !ok {
			add("objet attendu")
			return
		}
		props := asMap(s["properties"])
		for _, r := range asSlice(s["required"]) {
			if _, ok := obj[r.(string)]; !ok {
				add("propriété requise absente : %s", r)
			}
		}
		for k, val := range obj {
			p, connu := props[k]
			if !connu {
				add("propriété inconnue : %s", k)
				continue
			}
			pm := v.resoudre(asMap(p))
			if ro, _ := pm["readOnly"].(bool); ro {
				add("propriété en lecture seule envoyée : %s", k)
				continue
			}
			v.val(asMap(p), val, chemin+"."+k, e)
		}
	case "array":
		a, ok := x.([]any)
		if !ok {
			add("tableau attendu")
			return
		}
		for i, it := range a {
			v.val(asMap(s["items"]), it, fmt.Sprintf("%s[%d]", chemin, i), e)
		}
	case "string":
		str, ok := x.(string)
		if !ok {
			add("chaîne attendue")
			return
		}
		if en := asSlice(s["enum"]); en != nil {
			trouve := false
			for _, m := range en {
				if fmt.Sprint(m) == str {
					trouve = true
				}
			}
			if !trouve {
				add("valeur %q hors énumération %v", str, en)
			}
		}
		if n, ok := s["minLength"].(int); ok && len(str) < n {
			add("trop court")
		}
		if n, ok := s["maxLength"].(int); ok && len(str) > n {
			add("trop long")
		}
	case "integer", "number":
		f, ok := x.(float64)
		if !ok {
			add("nombre attendu")
			return
		}
		if s["type"] == "integer" && f != float64(int64(f)) {
			add("entier attendu")
		}
		if n, ok := s["minimum"].(int); ok && f < float64(n) {
			add("inférieur à %d", n)
		}
		if n, ok := s["maximum"].(int); ok && f > float64(n) {
			add("supérieur à %d", n)
		}
	case "boolean":
		if _, ok := x.(bool); !ok {
			add("booléen attendu")
		}
	}
}

func cles(m map[string]any) []string {
	var o []string
	for k := range m {
		o = append(o, k)
	}
	sort.Strings(o)
	return o
}
