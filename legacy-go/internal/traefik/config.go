// Package traefik orchestre la synchronisation de la configuration dynamique de Traefik par service Coolify éphémère
// (spécification : cloud-infra/docs/specs/traefik-synchronisation.md).
package traefik

import (
	"bytes"
	"errors"
	"fmt"
	"os"
	"regexp"
	"strings"

	"gopkg.in/yaml.v3"

	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/writer"
)

// Constantes figées dans le code : jamais fournies par un appelant ni par le fichier de configuration.
const (
	DossierHoteDynamique  = "/data/coolify/proxy/dynamic"
	DossierHoteHistorique = "/data/coolify/proxy/dynamic-historique"
	NomServiceCompose     = "traefik-writer"
	PrefixeService        = "traefik-sync-"
)

var (
	reCible = regexp.MustCompile(`^[a-z0-9-]{2,32}$`)
	reUUID  = regexp.MustCompile(`^[A-Za-z0-9]{8,64}$`)
	reImage = regexp.MustCompile(`^ghcr\.io/[a-z0-9._-]+/[a-z0-9._/-]+:v?[0-9][A-Za-z0-9._-]*$`)
)

// Cible est un serveur Coolify sur lequel on pose les fichiers.
type Cible struct {
	Serveur string `yaml:"serveur"` // uuid du serveur Coolify
}

// Limites borne les lots acceptés (plafonds de writer.Max*).
type Limites struct {
	Fichiers      int `yaml:"fichiers"`
	OctetsFichier int `yaml:"octets_par_fichier"`
	OctetsTotal   int `yaml:"octets_total"`
	DelaiSecondes int `yaml:"delai"`
}

// Config est le contenu de traefik.yaml.
type Config struct {
	Version        int              `yaml:"version"`
	Projet         string           `yaml:"projet_coolify"`
	Environnement  string           `yaml:"environnement"`
	Image          string           `yaml:"image"` // image traefik-writer, tag exact
	Cibles         map[string]Cible `yaml:"cibles"`
	Depots         []string         `yaml:"depots"`
	Refs           []string         `yaml:"refs"`
	Environnements []string         `yaml:"environnements"`
	Workflows      []string         `yaml:"workflows"`
	Historique     int              `yaml:"historique"`
	Limites        Limites          `yaml:"limites"`
	Proxy          *Proxy           `yaml:"proxy"` // volet compose du proxy ; absent = désactivé
}

// Charger lit et valide le fichier (clés inconnues refusées).
func Charger(chemin string) (*Config, error) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return nil, err
	}
	return Decoder(b)
}

func Decoder(b []byte) (*Config, error) {
	dec := yaml.NewDecoder(bytes.NewReader(b))
	dec.KnownFields(true)
	var c Config
	if err := dec.Decode(&c); err != nil {
		return nil, fmt.Errorf("traefik.yaml : %w", err)
	}
	if c.Historique == 0 {
		c.Historique = 10
	}
	if c.Limites.Fichiers == 0 {
		c.Limites.Fichiers = writer.MaxFichiers
	}
	if c.Limites.OctetsFichier == 0 {
		c.Limites.OctetsFichier = writer.MaxOctetsFichier
	}
	if c.Limites.OctetsTotal == 0 {
		c.Limites.OctetsTotal = writer.MaxOctetsTotal
	}
	if c.Limites.DelaiSecondes == 0 {
		c.Limites.DelaiSecondes = 120
	}
	return &c, c.valider()
}

func (c *Config) valider() error {
	var e []string
	add := func(f string, a ...any) { e = append(e, fmt.Sprintf(f, a...)) }
	if c.Version != 1 {
		add("version : 1 attendue")
	}
	if !reUUID.MatchString(c.Projet) {
		add("projet_coolify : uuid invalide")
	}
	if c.Environnement == "" || strings.ContainsAny(c.Environnement, " /\\") {
		add("environnement invalide")
	}
	if !reImage.MatchString(c.Image) || strings.HasSuffix(c.Image, ":latest") {
		add("image : ghcr.io/<proprietaire>/<nom>:<tag exact> attendu (pas de latest)")
	}
	if len(c.Cibles) == 0 {
		add("au moins une cible")
	}
	vus := map[string]bool{}
	for nom, ci := range c.Cibles {
		if !reCible.MatchString(nom) {
			add("cible %q : nom invalide", nom)
		}
		if !reUUID.MatchString(ci.Serveur) {
			add("cible %q : uuid de serveur invalide", nom)
		}
		if vus[ci.Serveur] {
			add("cible %q : serveur déjà utilisé par une autre cible", nom)
		}
		vus[ci.Serveur] = true
	}
	if len(c.Depots) == 0 || len(c.Refs) == 0 || len(c.Environnements) == 0 || len(c.Workflows) == 0 {
		add("depots, refs, environnements et workflows sont obligatoires")
	}
	for _, d := range c.Depots {
		if strings.Contains(d, "*") || strings.Count(d, "/") != 1 {
			add("dépôt %q : nom exact proprietaire/depot attendu", d)
		}
	}
	for _, r := range c.Refs {
		if strings.Contains(r, "*") {
			add("ref %q : joker refusé pour la synchronisation", r)
		}
	}
	if c.Historique < 1 || c.Historique > 50 {
		add("historique : 1 à 50")
	}
	if c.Limites.Fichiers < 1 || c.Limites.Fichiers > writer.MaxFichiers || c.Limites.OctetsFichier < 1 ||
		c.Limites.OctetsFichier > writer.MaxOctetsFichier || c.Limites.OctetsTotal < 1 || c.Limites.OctetsTotal > writer.MaxOctetsTotal {
		add("limites : au-delà des plafonds du writer")
	}
	if c.Limites.DelaiSecondes < 10 || c.Limites.DelaiSecondes > 600 {
		add("limites.delai : 10 à 600 secondes")
	}
	if c.Proxy != nil {
		if err := c.Proxy.valider(c.Cibles); err != nil {
			add("%v", err)
		}
	}
	if len(e) > 0 {
		return errors.New("traefik.yaml invalide : " + strings.Join(e, " ; "))
	}
	return nil
}

// ErrNonAutorise est unique : aucune indication sur le critère en cause côté client.
var ErrNonAutorise = errors.New("non autorisé")

// Autoriser applique les claims épinglés (dépôt, ref, environnement, workflow exact).
// La raison précise est renvoyée pour le journal d'audit seulement.
func (c *Config) Autoriser(cl *oidc.Claims) (string, error) {
	if cl == nil {
		return "claims absents", ErrNonAutorise
	}
	if !contient(c.Depots, cl.Repository) {
		return "dépôt non autorisé : " + cl.Repository, ErrNonAutorise
	}
	if !contient(c.Refs, cl.Ref) {
		return "ref non autorisée : " + cl.Ref, ErrNonAutorise
	}
	if !contient(c.Environnements, cl.Environment) {
		return "environnement non autorisé : " + cl.Environment, ErrNonAutorise
	}
	suite, ok := strings.CutPrefix(strings.ToLower(cl.JobWorkflowRef), strings.ToLower(cl.Repository)+"/")
	if !ok {
		return "job_workflow_ref d'un autre dépôt : " + cl.JobWorkflowRef, ErrNonAutorise
	}
	for _, w := range c.Workflows {
		if strings.ToLower(w) == suite {
			return "", nil
		}
	}
	return "workflow non autorisé : " + cl.JobWorkflowRef, ErrNonAutorise
}

func contient(l []string, v string) bool {
	for _, x := range l {
		if x == v {
			return true
		}
	}
	return false
}

// AutoriserProxy : mêmes dépôt et ref, mais workflow et environnement propres au volet proxy.
func (c *Config) AutoriserProxy(cl *oidc.Claims) (string, error) {
	if c.Proxy == nil {
		return "volet proxy désactivé", ErrNonAutorise
	}
	if cl == nil || !contient(c.Depots, cl.Repository) || !contient(c.Refs, cl.Ref) {
		return "dépôt ou ref non autorisés", ErrNonAutorise
	}
	if !contient(c.Proxy.Environnements, cl.Environment) {
		return "environnement non autorisé pour le proxy : " + cl.Environment, ErrNonAutorise
	}
	suite, ok := strings.CutPrefix(strings.ToLower(cl.JobWorkflowRef), strings.ToLower(cl.Repository)+"/")
	if !ok {
		return "job_workflow_ref d'un autre dépôt", ErrNonAutorise
	}
	for _, w := range c.Proxy.Workflows {
		if strings.ToLower(w) == suite {
			return "", nil
		}
	}
	return "workflow non autorisé pour le proxy : " + cl.JobWorkflowRef, ErrNonAutorise
}
