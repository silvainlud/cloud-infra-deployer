// Package sauvegardes lit et valide jobs.yaml (source de vérité des sauvegardes de bases) puis le résout contre les
// fichiers compose du dépôt cloud-infra : alias réseau, port par défaut du moteur, passerelle Tailscale.
// Spécification : cloud-infra/docs/specs/databasus-sync.md. Aucun secret ici : les secrets viennent de l'environnement.
package sauvegardes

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
	"time"

	"gopkg.in/yaml.v3"
)

// Duree se lit « 2h », « 90m »… (time.ParseDuration).
type Duree struct{ time.Duration }

func (d *Duree) UnmarshalYAML(n *yaml.Node) error {
	var s string
	if err := n.Decode(&s); err != nil {
		return err
	}
	v, err := time.ParseDuration(s)
	if err != nil {
		return fmt.Errorf("durée %q invalide (exemple : 2h)", s)
	}
	d.Duration = v
	return nil
}

// Retention : nombre de sauvegardes conservées par niveau (GFS de Databasus).
type Retention struct {
	Horaires      int `yaml:"horaires"`
	Quotidiennes  int `yaml:"quotidiennes"`
	Hebdomadaires int `yaml:"hebdomadaires"`
	Mensuelles    int `yaml:"mensuelles"`
	Annuelles     int `yaml:"annuelles"`
}

// Vide : aucun niveau actif (Databasus refuse une rétention GFS sans niveau).
func (r Retention) Vide() bool {
	return r.Horaires <= 0 && r.Quotidiennes <= 0 && r.Hebdomadaires <= 0 && r.Mensuelles <= 0 && r.Annuelles <= 0
}

func (r Retention) negatif() bool {
	return r.Horaires < 0 || r.Quotidiennes < 0 || r.Hebdomadaires < 0 || r.Mensuelles < 0 || r.Annuelles < 0
}

type Namespace struct {
	Nom         string `yaml:"nom"`
	Description string `yaml:"description"`
	// Facultatifs : noms exacts côté outils (défaut : nom). Le workspace Databasus est créé s'il manque ; le projet
	// Healthchecks se crée à la main (une clé d'API par projet) et son nom n'est qu'une documentation (l'API ne le lit pas).
	Healthchecks NamespaceHC `yaml:"healthchecks"`
	Databasus    NamespaceDB `yaml:"databasus"`
}

// CanalAlerte : une intégration du projet Healthchecks (Integrations → Add Integration → Email, puis nom exact sur la ligne).
// ID (UUID du canal, champ « id » de GET /api/v3/channels/) est prioritaire sur le nom, qui devient facultatif et informatif.
type CanalAlerte struct {
	ID   string `yaml:"id" json:"id,omitempty"`
	Nom  string `yaml:"nom" json:"nom"`
	Type string `yaml:"type" json:"type"` // type d'intégration (« email »), défaut email
}

type NamespaceHC struct {
	Projet string `yaml:"projet"`
	// ProjetID : identifiant (UUID) du projet Healthchecks, affiché dans le rapport avec un lien. L'API v3 ne l'expose pas :
	// il ne sert qu'à l'affichage et à repérer une erreur de copie (il ne prouve pas que la clé d'API est celle de ce projet).
	ProjetID string `yaml:"projet_id"`
	// Canaux : intégrations Healthchecks du projet qui reçoivent les alertes de chaque check, désignées par nom exact ET type.
	// Obligatoire (aucun défaut implicite) pour chaque namespace, sauf si tous ses jobs ont check.canaux.
	// L'API Healthchecks ne crée pas les intégrations et ne renvoie pas l'adresse e-mail : elle reste dans Healthchecks.
	Canaux []CanalAlerte `yaml:"canaux"`
}

type NamespaceDB struct {
	Workspace string `yaml:"workspace"`
}

// Outil désigne un service du dépôt (stack = « serveur/stack »).
type Outil struct {
	Stack   string `yaml:"stack"`
	Service string `yaml:"service"`
	PingURL string `yaml:"ping_url"` // Healthchecks seulement : surcharge du domaine de ping
	URL     string `yaml:"url"`      // surcharge de l'URL de l'API (sinon fournie à l'exécution)
}

type Passerelle struct {
	Stack   string `yaml:"stack"`
	Service string `yaml:"service"`
	Serveur string `yaml:"serveur"`
	// Hote : nom ou adresse sous lequel Databasus joint le nœud Tailscale ; défaut = « hostname » du service dans le compose.
	Hote string `yaml:"hote"`
	// IPCle : clé du nœud dans commun/headscale/ips-tailnet.yaml (section « noeuds »). Databasus (réseau Docker, DNS 127.0.0.11) ne
	// résout pas les noms MagicDNS : l'hôte fourni à Databasus est cette ADRESSE IP tailnet (100.64.0.0/10). Sans ip_cle, repli par nom
	// (le conteneur doit alors le résoudre, ex. extra_hosts).
	IPCle string `yaml:"ip_cle"`
}

type ServeurHote struct {
	// Hote : adresse d'un serveur joint en direct (via: direct), seule information réseau de ce fichier.
	Hote string `yaml:"hote"`
}

type Stockage struct {
	Type     string `yaml:"type"`
	Endpoint string `yaml:"endpoint"`
	Region   string `yaml:"region"`
	Bucket   string `yaml:"bucket"`
	Prefix   string `yaml:"prefix"`
	// PathStyle : style « path » (https://endpoint/bucket/clé). Absent = true : on n'utilise PAS le style virtual-hosted
	// (isVirtualHostedStyle=false côté Databasus). `path_style: false` l'active explicitement.
	PathStyle *bool `yaml:"path_style"`
}

// StylePath : style path voulu (défaut : oui).
func (s Stockage) StylePath() bool { return s.PathStyle == nil || *s.PathStyle }

type CheckDefaut struct {
	Grace Duree `yaml:"grace"`
}

type Defauts struct {
	Stockage           string       `yaml:"stockage"`
	Fuseau             string       `yaml:"fuseau"`
	Mode               string       `yaml:"mode"`
	CompteLectureSeule string       `yaml:"compte_lecture_seule"`
	Retention          *Retention   `yaml:"retention"`
	Check              *CheckDefaut `yaml:"check"`
}

// Identifiants : noms de variables lus dans la ressource Coolify de la stack de la source (chacun facultatif).
type Identifiants struct {
	Utilisateur string `yaml:"utilisateur" json:"utilisateur"`
	MotDePasse  string `yaml:"mot_de_passe" json:"mot_de_passe"`
	// Aussi : stacks sœurs « <serveur>/<stack> » (même famille) dont la ressource Coolify est cherchée ensuite (ex. data2/keycloak/keycloak).
	Aussi []string `yaml:"aussi" json:"aussi"`
}

type CheckJob struct {
	Slug   string        `yaml:"slug"`
	Grace  *Duree        `yaml:"grace"`
	Canaux []CanalAlerte `yaml:"canaux"`
}

type Job struct {
	Namespace string     `yaml:"namespace"`
	Source    string     `yaml:"source"`
	Type      string     `yaml:"type"`
	Via       string     `yaml:"via"`
	Cron      string     `yaml:"cron"`
	Retention *Retention `yaml:"retention"`
	Check     CheckJob   `yaml:"check"`
	// Identifiants : surcharge facultative des noms de variables Coolify (la convention par moteur suffit en général) ; jamais de valeur.
	Identifiants *Identifiants `yaml:"identifiants"`
	Stockage     string        `yaml:"stockage"`
	// Base : nom de la base à sauvegarder quand le compose ne le dit pas (obligatoire pour MongoDB, défaut « postgres » pour PostgreSQL ; comparé à POSTGRES_DB, POSTGRES_USER ou MONGO_INITDB_DATABASE du compose).
	Base string `yaml:"base"`
	// CompteLectureSeule : « creer » (Databasus crée un compte en lecture seule) ou « utiliser_existant » (« aucun » accepté) : les identifiants
	// lus dans Coolify sont enregistrés tels quels, sans création de compte (réplique PostgreSQL en lecture seule). Défaut : defauts.compte_lecture_seule.
	CompteLectureSeule string `yaml:"compte_lecture_seule"`
	// AuthDatabase (MongoDB) : base d'authentification (authSource) de l'utilisateur de connexion. Défaut « admin » : l'utilisateur racine créé
	// par MONGO_INITDB_ROOT_USERNAME / _PASSWORD vit dans « admin », jamais dans la base sauvegardée.
	AuthDatabase string `yaml:"auth_database"`
	// ConnexionDirecte (MongoDB) : « Connexion directe » de Databasus (isDirectConnection). Défaut false, comme la configuration saisie à la main qui fonctionne.
	ConnexionDirecte bool `yaml:"connexion_directe"`
}

type Fichier struct {
	Version      int                  `yaml:"version"`
	Namespaces   map[string]Namespace `yaml:"namespaces"`
	Databasus    Outil                `yaml:"databasus"`
	Healthchecks Outil                `yaml:"healthchecks"`
	// Deployer : service de la gateway dont l'environnement doit déclarer les variables secrètes (défaut : project/deploy-gateway, service deploy-gateway).
	Deployer    Outil                  `yaml:"deployer"`
	Passerelles map[string]Passerelle  `yaml:"passerelles"`
	Serveurs    map[string]ServeurHote `yaml:"serveurs"`
	Stockages   map[string]Stockage    `yaml:"stockages"`
	Defauts     Defauts                `yaml:"defauts"`
	Jobs        map[string]Job         `yaml:"jobs"`
	SHA256      string                 `yaml:"-"`
}

var (
	reCle     = regexp.MustCompile(`^[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?$`)
	reSlug    = regexp.MustCompile(`^[a-z0-9_-]{1,100}$`)
	reSource  = regexp.MustCompile(`^([a-z0-9-]+)/([A-Za-z0-9._/-]+)#([A-Za-z0-9._-]+)$`)
	reServeur = regexp.MustCompile(`^[a-z0-9-]+$`)
)

// Charger lit jobs.yaml en mode strict (clés inconnues refusées) et applique les valeurs par défaut.
// Les contrôles de cohérence sont dans Valider.
func Charger(chemin string) (*Fichier, error) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return nil, err
	}
	return Decoder(b)
}

func Decoder(b []byte) (*Fichier, error) {
	dec := yaml.NewDecoder(bytes.NewReader(b))
	dec.KnownFields(true)
	var f Fichier
	if err := dec.Decode(&f); err != nil {
		if errors.Is(err, io.EOF) {
			return nil, errors.New("jobs.yaml : fichier vide")
		}
		return nil, fmt.Errorf("jobs.yaml : %w", err)
	}
	var extra yaml.Node
	if err := dec.Decode(&extra); !errors.Is(err, io.EOF) {
		return nil, errors.New("jobs.yaml : un seul document YAML est attendu")
	}
	sum := sha256.Sum256(b)
	f.SHA256 = hex.EncodeToString(sum[:])
	if f.Version != 1 {
		return nil, fmt.Errorf("jobs.yaml : version %d non prise en charge (attendu 1)", f.Version)
	}
	return &f, nil
}

// Noms triés des jobs (ordre stable pour les rapports et l'attribution des ports).
func (f *Fichier) NomsJobs() []string {
	n := make([]string, 0, len(f.Jobs))
	for k := range f.Jobs {
		n = append(n, k)
	}
	sort.Strings(n)
	return n
}

// Source décomposée de « <serveur>/<stack>#<service> ».
type Source struct{ Serveur, Stack, Service string }

func (s Source) String() string { return s.Serveur + "/" + s.Stack + "#" + s.Service }

func ParserSource(v string) (Source, error) {
	m := reSource.FindStringSubmatch(v)
	if m == nil {
		return Source{}, fmt.Errorf("source %q invalide (attendu <serveur>/<stack>#<service>)", v)
	}
	return Source{Serveur: m[1], Stack: strings.Trim(m[2], "/"), Service: m[3]}, nil
}

// ParserStack décompose « <serveur>/<stack> ».
func ParserStack(v string) (serveur, stack string, err error) {
	s, st, ok := strings.Cut(v, "/")
	if !ok || !reServeur.MatchString(s) || st == "" {
		return "", "", fmt.Errorf("stack %q invalide (attendu <serveur>/<stack>)", v)
	}
	return s, strings.Trim(st, "/"), nil
}

// Majuscules d'un identifiant pour un nom de variable d'environnement (« - » → « _ »).
func MajusculesEnv(s string) string {
	return strings.ToUpper(strings.NewReplacer("-", "_", ".", "_").Replace(s))
}

// Variables d'environnement secrètes attendues.
func VarAPIHC(ns string) string      { return "HC_API_KEY_" + MajusculesEnv(ns) }
func VarS3Acces(st string) string    { return "S3_" + MajusculesEnv(st) + "_ACCESS_KEY" }
func VarS3Secret(st string) string   { return "S3_" + MajusculesEnv(st) + "_SECRET_KEY" }
func VarAdminUser(job string) string { return "DBADMIN_" + MajusculesEnv(job) + "_USER" }
func VarAdminMdp(job string) string  { return "DBADMIN_" + MajusculesEnv(job) + "_PASSWORD" }

const (
	VarDatabasusEmail = "DATABASUS_EMAIL"
	VarDatabasusMdp   = "DATABASUS_PASSWORD"
)
