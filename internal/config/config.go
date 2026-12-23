// Package config charge et valide le fichier d'autorisation deploy/ressources.yaml.
package config

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"errors"
	"fmt"
	"io"
	"os"
	"regexp"
	"sort"
	"strings"

	"gopkg.in/yaml.v3"
)

var (
	reAlias   = regexp.MustCompile(`^[a-z0-9-]{3,64}$`)
	reUUID    = regexp.MustCompile(`^[A-Za-z0-9-]{8,64}$`)
	reDepot   = regexp.MustCompile(`^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$`)
	reNomVar  = regexp.MustCompile(`^[A-Za-z_][A-Za-z0-9_]{0,127}$`)
	reCoolify = regexp.MustCompile(`^[A-Z][A-Z0-9_]*$`)
	reRef     = regexp.MustCompile(`^refs/[A-Za-z0-9_./*-]+$`)
)

// RefsParDefaut est la liste résolue quand « refs » est omise.
var RefsParDefaut = []string{"refs/heads/main", "refs/heads/master"}

const (
	delaiDeploiementDefaut = 1200
	delaiSanteDefaut       = 600
	delaiMax               = 7200
)

type Serveur struct {
	Coolify string `yaml:"coolify"`
}

type Variable struct {
	Nom      string `yaml:"nom"`
	Valeur   string `yaml:"valeur"`
	Rollback bool   `yaml:"rollback"`
	re       *regexp.Regexp
}

// ValeurAcceptee indique si la valeur respecte la regex déclarée.
func (v Variable) ValeurAcceptee(s string) bool {
	return v.re != nil && v.re.MatchString(s)
}

type Ressource struct {
	Serveur          string   `yaml:"serveur"`
	UUID             string   `yaml:"uuid"`
	Depots           []string `yaml:"depots"`
	Refs             []string `yaml:"refs"`
	Environnements   []string `yaml:"environnements"`
	Variable         Variable `yaml:"variable"`
	DelaiDeploiement int      `yaml:"delai_deploiement"`
	DelaiSante       int      `yaml:"delai_sante"`
	URLSante         string   `yaml:"url_sante"`
}

type Config struct {
	Version    int                  `yaml:"version"`
	Serveurs   map[string]Serveur   `yaml:"serveurs"`
	Ressources map[string]Ressource `yaml:"ressources"`
	// Sauvegardes : volet « synchronisation Databasus + Healthchecks.io » ; absent = routes /v1/sauvegardes désactivées.
	Sauvegardes *Sauvegardes `yaml:"sauvegardes"`
	SHA256      string       `yaml:"-"`
}

// Charger lit et valide le fichier ; une erreur interdit le démarrage.
func Charger(chemin string) (*Config, error) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return nil, err
	}
	return Parse(b)
}

// Parse décode en mode strict puis applique les règles de validation.
func Parse(b []byte) (*Config, error) {
	dec := yaml.NewDecoder(bytes.NewReader(b))
	dec.KnownFields(true)
	var c Config
	if err := dec.Decode(&c); err != nil {
		if errors.Is(err, io.EOF) {
			return nil, errors.New("fichier vide")
		}
		return nil, fmt.Errorf("décodage YAML: %w", err)
	}
	var extra yaml.Node
	if err := dec.Decode(&extra); !errors.Is(err, io.EOF) {
		return nil, errors.New("un seul document YAML est attendu")
	}
	sum := sha256.Sum256(b)
	c.SHA256 = hex.EncodeToString(sum[:])
	if err := c.valider(); err != nil {
		return nil, err
	}
	return &c, nil
}

func (c *Config) valider() error {
	var errs []string
	add := func(f string, a ...any) { errs = append(errs, fmt.Sprintf(f, a...)) }

	if c.Version != 1 {
		add("version %d non prise en charge (attendu 1)", c.Version)
	}
	for nom, s := range c.Serveurs {
		if !reCoolify.MatchString(s.Coolify) {
			add("serveur %q: nom de paire Coolify invalide %q", nom, s.Coolify)
		}
	}
	if len(c.Ressources) == 0 {
		add("aucune ressource déclarée")
	}
	uuids := map[string]string{}
	alias := make([]string, 0, len(c.Ressources))
	for a := range c.Ressources {
		alias = append(alias, a)
	}
	sort.Strings(alias)
	for _, a := range alias {
		r := c.Ressources[a]
		p := "ressource " + a + ": "
		if !reAlias.MatchString(a) {
			add("%salias invalide (^[a-z0-9-]{3,64}$)", p)
		}
		if _, ok := c.Serveurs[r.Serveur]; !ok {
			add("%sserveur %q non déclaré", p, r.Serveur)
		}
		if !reUUID.MatchString(r.UUID) {
			add("%suuid mal formé", p)
		} else if autre, dup := uuids[r.UUID]; dup {
			add("%suuid déjà utilisé par %s", p, autre)
		} else {
			uuids[r.UUID] = a
		}
		if len(r.Depots) == 0 {
			add("%saucun dépôt", p)
		}
		for _, d := range r.Depots {
			if strings.Contains(d, "*") || !reDepot.MatchString(d) {
				add("%sdépôt %q invalide (nom exact proprietaire/depot, pas de joker)", p, d)
			}
		}
		for _, ref := range r.Refs {
			if ref == "refs/*" || !reRef.MatchString(ref) || strings.Contains(ref, "..") {
				add("%sref %q invalide", p, ref)
			}
		}
		if len(r.Refs) == 0 {
			r.Refs = append([]string(nil), RefsParDefaut...)
		}
		if len(r.Environnements) == 0 {
			add("%saucun environnement", p)
		}
		for _, e := range r.Environnements {
			if e == "" || strings.Contains(e, "*") {
				add("%senvironnement %q invalide", p, e)
			}
		}
		if !reNomVar.MatchString(r.Variable.Nom) {
			add("%svariable: nom invalide", p)
		}
		v := r.Variable.Valeur
		switch {
		case v == "":
			add("%svariable: regex de valeur absente", p)
		case !strings.HasPrefix(v, "^") || !strings.HasSuffix(v, "$") || strings.HasSuffix(v, `\$`):
			add("%svariable: la regex doit être ancrée (^…$)", p)
		default:
			re, err := regexp.Compile(v)
			if err != nil {
				add("%svariable: regex non compilable: %v", p, err)
			}
			r.Variable.re = re
		}
		r.DelaiDeploiement, r.DelaiSante = delai(r.DelaiDeploiement, delaiDeploiementDefaut), delai(r.DelaiSante, delaiSanteDefaut)
		if r.DelaiDeploiement < 0 || r.DelaiSante < 0 || r.DelaiDeploiement > delaiMax || r.DelaiSante > delaiMax {
			add("%sdélais hors bornes (1..%d s)", p, delaiMax)
		}
		if r.URLSante != "" && !strings.HasPrefix(r.URLSante, "https://") {
			add("%surl_sante doit être en https", p)
		}
		c.Ressources[a] = r
	}
	if c.Sauvegardes != nil {
		errs = append(errs, c.Sauvegardes.valider()...)
		for alias, r := range c.Sauvegardes.Coolify {
			if _, ok := c.Serveurs[r.Serveur]; !ok {
				errs = append(errs, fmt.Sprintf("sauvegardes : coolify %q : serveur %q non déclaré", alias, r.Serveur))
			}
		}
	}
	if len(errs) > 0 {
		return errors.New(strings.Join(errs, "\n"))
	}
	return nil
}

func delai(v, defaut int) int {
	if v == 0 {
		return defaut
	}
	return v
}

// DepotAutorise: nom exact (comparaison insensible à la casse, GitHub l'étant).
func (r Ressource) DepotAutorise(depot string) bool {
	for _, d := range r.Depots {
		if strings.EqualFold(d, depot) {
			return true
		}
	}
	return false
}

func (r Ressource) EnvironnementAutorise(env string) bool {
	for _, e := range r.Environnements {
		if e == env {
			return true
		}
	}
	return false
}

// RefAutorisee: motif exact, ou avec « * » valant n'importe quelle suite de caractères.
func (r Ressource) RefAutorisee(ref string) bool {
	if ref == "" || strings.Contains(ref, "..") {
		return false
	}
	for _, m := range r.Refs {
		if glob(m, ref) {
			return true
		}
	}
	return false
}

func glob(motif, s string) bool {
	if !strings.Contains(motif, "*") {
		return motif == s
	}
	parts := strings.Split(motif, "*")
	if !strings.HasPrefix(s, parts[0]) {
		return false
	}
	s = s[len(parts[0]):]
	for _, p := range parts[1 : len(parts)-1] {
		i := strings.Index(s, p)
		if i < 0 {
			return false
		}
		s = s[i+len(p):]
	}
	return strings.HasSuffix(s, parts[len(parts)-1])
}

// ServeurUtilise indique si au moins une ressource cible ce serveur.
// PairesSauvegardes : paires COOLIFY_<NOM> demandées explicitement (champ coolify) par la liste blanche des sauvegardes.
func (c *Config) PairesSauvegardes() []string {
	var o []string
	seen := map[string]bool{}
	if c.Sauvegardes != nil {
		for _, r := range c.Sauvegardes.Coolify {
			if r.Coolify != "" && !seen[r.Coolify] {
				seen[r.Coolify] = true
				o = append(o, r.Coolify)
			}
		}
	}
	sort.Strings(o)
	return o
}

func (c *Config) ServeurUtilise(nom string) bool {
	for _, r := range c.Ressources {
		if r.Serveur == nom {
			return true
		}
	}
	if c.Sauvegardes != nil {
		for _, r := range c.Sauvegardes.Coolify {
			if r.Serveur == nom {
				return true
			}
		}
	}
	return false
}
