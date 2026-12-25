package sauvegardes

import (
	"bytes"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"sort"
	"strconv"

	"gopkg.in/yaml.v3"
)

// NomVerrou : fichier des ports attribués, à côté de jobs.yaml.
const NomVerrou = "jobs.lock.yaml"

// ChargerVerrou lit jobs.lock.yaml ; un fichier absent donne un verrou vide.
func ChargerVerrou(chemin string) (*Verrou, error) {
	b, err := os.ReadFile(chemin)
	if os.IsNotExist(err) {
		return &Verrou{Version: 1, Passerelles: map[string]map[string]int{}}, nil
	}
	if err != nil {
		return nil, err
	}
	var v Verrou
	if err := yaml.Unmarshal(b, &v); err != nil {
		return nil, fmt.Errorf("%s : %w", chemin, err)
	}
	if v.Passerelles == nil {
		v.Passerelles = map[string]map[string]int{}
	}
	return &v, nil
}

// RendreVerrou sérialise le verrou (clés triées par yaml.v3).
func RendreVerrou(v *Verrou) []byte {
	b, _ := yaml.Marshal(map[string]any{
		"version":     1,
		"passerelles": v.Passerelles,
	})
	return append([]byte("# Généré par cloud-infra-deployer (valider-sauvegardes --generer) : ports de passerelle attribués. Ne pas éditer.\n"), b...)
}

// RendreServe fusionne les redirections gérées dans le serve.json existant (les autres clés et redirections sont conservées).
func RendreServe(existant []byte, p PasserellePlan) ([]byte, error) {
	doc := map[string]any{}
	if len(bytes.TrimSpace(existant)) > 0 {
		if err := json.Unmarshal(existant, &doc); err != nil {
			return nil, fmt.Errorf("serve.json existant illisible : %w", err)
		}
	}
	tcp, _ := doc["TCP"].(map[string]any)
	if tcp == nil {
		tcp = map[string]any{}
	}
	for _, r := range p.Redirections {
		tcp[strconv.Itoa(r.Port)] = map[string]any{"TCPForward": r.Cible}
	}
	doc["TCP"] = tcp
	// Rendu stable : ports triés numériquement, une redirection par ligne.
	ports := make([]int, 0, len(tcp))
	for k := range tcp {
		n, _ := strconv.Atoi(k)
		ports = append(ports, n)
	}
	sort.Ints(ports)
	var b bytes.Buffer
	b.WriteString("{\n  \"TCP\": {\n")
	for i, n := range ports {
		ligne := ligneRedirection(tcp[strconv.Itoa(n)])
		sep := ","
		if i == len(ports)-1 {
			sep = ""
		}
		fmt.Fprintf(&b, "    \"%d\": %s%s\n", n, ligne, sep)
	}
	b.WriteString("  }")
	autres := make([]string, 0)
	for k := range doc {
		if k != "TCP" {
			autres = append(autres, k)
		}
	}
	sort.Strings(autres)
	for _, k := range autres {
		v, _ := json.MarshalIndent(doc[k], "  ", "  ")
		fmt.Fprintf(&b, ",\n  %q: %s", k, v)
	}
	b.WriteString("\n}\n")
	return b.Bytes(), nil
}

// Fichier à écrire.
type FichierGenere struct {
	Chemin  string // relatif au dépôt ou absolu pour le verrou
	Contenu []byte
	Change  bool
}

// Generer calcule le verrou et les serve.json ; écrit si ecrire est vrai. Retourne les fichiers concernés.
func Generer(r *Resultat, depot, cheminVerrou string, ecrire bool) ([]FichierGenere, error) {
	var out []FichierGenere
	maj := func(chemin string, contenu []byte) error {
		ancien, _ := os.ReadFile(chemin)
		g := FichierGenere{Chemin: chemin, Contenu: contenu, Change: !bytes.Equal(ancien, contenu)}
		out = append(out, g)
		if ecrire && g.Change {
			if err := os.MkdirAll(filepath.Dir(chemin), 0o755); err != nil {
				return err
			}
			return os.WriteFile(chemin, contenu, 0o644)
		}
		return nil
	}
	if len(r.Verrou.Passerelles) > 0 {
		if err := maj(cheminVerrou, RendreVerrou(r.Verrou)); err != nil {
			return out, err
		}
	}
	for _, p := range r.Plan.Passerelles {
		if len(p.Redirections) == 0 {
			continue
		}
		if p.FichierServe == "" {
			return out, fmt.Errorf("passerelle %s : emplacement de serve.json introuvable (TS_SERVE_CONFIG et volume ./…)", p.Cle)
		}
		chemin := filepath.Join(depot, filepath.FromSlash(p.FichierServe))
		ancien, _ := os.ReadFile(chemin)
		contenu, err := RendreServe(ancien, p)
		if err != nil {
			return out, err
		}
		if err := maj(chemin, contenu); err != nil {
			return out, err
		}
	}
	return out, nil
}

// ligneRedirection : « { "TCPForward": "hote:port" } » (style du serve.json existant) ; autre forme : JSON compact.
func ligneRedirection(v any) string {
	if m, ok := v.(map[string]any); ok && len(m) == 1 {
		if f, ok := m["TCPForward"].(string); ok {
			b, _ := json.Marshal(f)
			return `{ "TCPForward": ` + string(b) + ` }`
		}
	}
	b, _ := json.Marshal(v)
	return string(b)
}
