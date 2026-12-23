package sauvegardes

import (
	"fmt"
	"os"
	"path/filepath"
	"regexp"
	"strings"

	"gopkg.in/yaml.v3"
)

// Lecture minimale d'un compose.yaml : seulement ce qui sert à résoudre une source (image, réseaux et alias,
// network_mode, ports publiés, environnement, env_file, hostname). Aucune interprétation de ce qui n'est pas listé.

type reseauService struct {
	Aliases []string
}

type reseaux map[string]reseauService

func (r *reseaux) UnmarshalYAML(n *yaml.Node) error {
	*r = reseaux{}
	switch n.Kind {
	case yaml.SequenceNode:
		for _, c := range n.Content {
			(*r)[c.Value] = reseauService{}
		}
	case yaml.MappingNode:
		for i := 0; i+1 < len(n.Content); i += 2 {
			var v struct {
				Aliases []string `yaml:"aliases"`
			}
			if n.Content[i+1].Kind == yaml.MappingNode {
				if err := n.Content[i+1].Decode(&v); err != nil {
					return err
				}
			}
			(*r)[n.Content[i].Value] = reseauService{Aliases: v.Aliases}
		}
	default:
		return fmt.Errorf("networks : liste ou table attendue")
	}
	return nil
}

type variables map[string]string

// environment : liste « K=V » (ou « K » seul) ou table.
func (v *variables) UnmarshalYAML(n *yaml.Node) error {
	*v = variables{}
	switch n.Kind {
	case yaml.SequenceNode:
		for _, c := range n.Content {
			k, val, _ := strings.Cut(c.Value, "=")
			(*v)[k] = val
		}
	case yaml.MappingNode:
		for i := 0; i+1 < len(n.Content); i += 2 {
			(*v)[n.Content[i].Value] = n.Content[i+1].Value
		}
	default:
		return fmt.Errorf("environment : liste ou table attendue")
	}
	return nil
}

type listeTexte []string

// env_file : texte, liste de textes ou liste de {path:}.
func (l *listeTexte) UnmarshalYAML(n *yaml.Node) error {
	switch n.Kind {
	case yaml.ScalarNode:
		*l = listeTexte{n.Value}
	case yaml.SequenceNode:
		for _, c := range n.Content {
			if c.Kind == yaml.MappingNode {
				var m struct {
					Path string `yaml:"path"`
				}
				if err := c.Decode(&m); err != nil {
					return err
				}
				*l = append(*l, m.Path)
			} else {
				*l = append(*l, c.Value)
			}
		}
	default:
		return fmt.Errorf("liste attendue")
	}
	return nil
}

// ports : « 5432 », « 54930:5432 », « 127.0.0.1:54930:5432/tcp » ou forme longue {target, published}.
type listePorts []portPublie

type portPublie struct{ Hote, Conteneur int }

func (l *listePorts) UnmarshalYAML(n *yaml.Node) error {
	for _, c := range n.Content {
		var p portPublie
		if c.Kind == yaml.MappingNode {
			var m struct {
				Target    int `yaml:"target"`
				Published int `yaml:"published"`
			}
			if err := c.Decode(&m); err != nil {
				return err
			}
			p = portPublie{Hote: m.Published, Conteneur: m.Target}
		} else {
			s, _, _ := strings.Cut(c.Value, "/")
			parts := strings.Split(s, ":")
			var hote, cont string
			switch len(parts) {
			case 1:
				cont = parts[0]
			case 2:
				hote, cont = parts[0], parts[1]
			default:
				hote, cont = parts[len(parts)-2], parts[len(parts)-1]
			}
			fmt.Sscanf(cont, "%d", &p.Conteneur)
			fmt.Sscanf(hote, "%d", &p.Hote)
		}
		if p.Hote > 0 {
			*l = append(*l, p)
		}
	}
	return nil
}

type ServiceCompose struct {
	Image       string     `yaml:"image"`
	NetworkMode string     `yaml:"network_mode"`
	Networks    reseaux    `yaml:"networks"`
	Ports       listePorts `yaml:"ports"`
	Environment variables  `yaml:"environment"`
	EnvFile     listeTexte `yaml:"env_file"`
	Hostname    string     `yaml:"hostname"`
	Volumes     []any      `yaml:"volumes"`
	Labels      variables  `yaml:"labels"`
}

type Compose struct {
	Services map[string]*ServiceCompose `yaml:"services"`
	Dossier  string                     `yaml:"-"`
	Chemin   string                     `yaml:"-"`
}

// LireCompose charge <dossier>/compose.yaml (ou .yml).
func LireCompose(dossier string) (*Compose, error) {
	for _, nom := range []string{"compose.yaml", "compose.yml", "docker-compose.yaml", "docker-compose.yml"} {
		chemin := filepath.Join(dossier, nom)
		b, err := os.ReadFile(chemin)
		if err != nil {
			continue
		}
		var c Compose
		if err := yaml.Unmarshal(b, &c); err != nil {
			return nil, fmt.Errorf("%s : %w", chemin, err)
		}
		c.Dossier, c.Chemin = dossier, chemin
		return &c, nil
	}
	return nil, fmt.Errorf("aucun compose.yaml dans %s", dossier)
}

// ---- environnement résolu ----

var reInterp = regexp.MustCompile(`\$\{([A-Za-z_][A-Za-z0-9_]*)(?:(:?[-?])([^}]*))?\}`)

// Env construit l'environnement d'un service : env_file (dans l'ordre), puis « environment ». Les références
// ${VAR}, ${VAR:-def} sont résolues avec les fichiers .env et env_file du dossier (jamais .env.example : valeurs d'exemple), sans jamais lire le
// processus. ${VAR:?} sans valeur laisse la variable non résolue (ok=false pour la clé concernée).
func (c *Compose) Env(s *ServiceCompose) map[string]string {
	base := map[string]string{}
	lireEnvFile(filepath.Join(c.Dossier, ".env"), base)
	env := map[string]string{}
	for _, f := range s.EnvFile {
		lireEnvFile(filepath.Join(c.Dossier, f), env)
		lireEnvFile(filepath.Join(c.Dossier, f), base) // stack.env sert aussi aux ${...}
	}
	for k, v := range s.Environment {
		env[k] = v
	}
	out := map[string]string{}
	for k, v := range env {
		r, ok := interpoler(v, base)
		if ok {
			out[k] = r
		}
	}
	return out
}

// base : variables servant aux interpolations ${X} (fichier .env du dossier, puis env_file du service ; jamais .env.example).
func (c *Compose) base(s *ServiceCompose) map[string]string {
	base := map[string]string{}
	lireEnvFile(filepath.Join(c.Dossier, ".env"), base)
	for _, f := range s.EnvFile {
		lireEnvFile(filepath.Join(c.Dossier, f), base)
	}
	return base
}

// EnvBrut : variables du service sans interpolation (env_file puis environment), pour retrouver les références ${X}.
func (c *Compose) EnvBrut(s *ServiceCompose) map[string]string {
	env := map[string]string{}
	for _, f := range s.EnvFile {
		lireEnvFile(filepath.Join(c.Dossier, f), env)
	}
	for k, v := range s.Environment {
		env[k] = v
	}
	return env
}

func interpoler(v string, base map[string]string) (string, bool) {
	ok := true
	r := reInterp.ReplaceAllStringFunc(v, func(m string) string {
		g := reInterp.FindStringSubmatch(m)
		val := base[g[1]]
		switch {
		case val != "":
			return val
		case g[2] == ":-" || g[2] == "-":
			return g[3]
		default:
			ok = false
			return ""
		}
	})
	if strings.Contains(r, "$") && !ok {
		return "", false
	}
	return r, ok && r != ""
}

func lireEnvFile(chemin string, dst map[string]string) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return
	}
	for _, l := range strings.Split(string(b), "\n") {
		l = strings.TrimSpace(strings.TrimSuffix(l, "\r"))
		if l == "" || strings.HasPrefix(l, "#") {
			continue
		}
		l = strings.TrimPrefix(l, "export ")
		k, v, ok := strings.Cut(l, "=")
		if !ok {
			continue
		}
		v = strings.TrimSpace(v)
		if len(v) >= 2 && (v[0] == '"' || v[0] == '\'') && v[len(v)-1] == v[0] {
			v = v[1 : len(v)-1]
		}
		if v != "" {
			dst[strings.TrimSpace(k)] = v
		}
	}
}

// Proprietaire renvoie le service dont l'espace réseau est utilisé (network_mode: service:X, éventuellement en chaîne).
func (c *Compose) Proprietaire(nom string) (string, *ServiceCompose, error) {
	for i := 0; i < 5; i++ {
		s := c.Services[nom]
		if s == nil {
			return "", nil, fmt.Errorf("service %q absent de %s", nom, c.Chemin)
		}
		suite, ok := strings.CutPrefix(s.NetworkMode, "service:")
		if !ok {
			return nom, s, nil
		}
		nom = suite
	}
	return "", nil, fmt.Errorf("network_mode : chaîne trop longue pour %q", nom)
}

// NomReseauSauvegarde est le réseau Docker externe partagé par Databasus et les bases sauvegardables.
const NomReseauSauvegarde = "db-backup"

// Moteurs : type de job → image reconnue et port par défaut.
type Moteur struct {
	Type string
	Port int
}

var moteurs = map[string]Moteur{
	"postgres": {"postgres", 5432},
	"mongodb":  {"mongodb", 27017},
}

// MoteurDeImage déduit le moteur de l'image ; "" si inconnue.
func MoteurDeImage(image string) string {
	nom := strings.ToLower(image)
	if i := strings.LastIndex(nom, "/"); i >= 0 {
		nom = nom[i+1:]
	}
	switch {
	case strings.HasPrefix(nom, "postgres"), strings.HasPrefix(nom, "pgvecto"), strings.HasPrefix(nom, "pgvector"), strings.HasPrefix(nom, "timescaledb"):
		return "postgres"
	case strings.HasPrefix(nom, "mongo"):
		return "mongodb"
	}
	return ""
}
