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

// Buckets : bucket de Databasus (database) et bucket de Zerobyte (files).
type Buckets struct {
	Database string `yaml:"database"`
	Files    string `yaml:"files"`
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
	// Buckets : un bucket PAR OUTIL. Databasus et Zerobyte (restic) ne partagent jamais un bucket : Zerobyte n'a pas de préfixe S3 et occupe la
	// racine du sien. L'ancien champ `bucket` à plat est refusé.
	Buckets Buckets `yaml:"buckets"`
	Prefix  string  `yaml:"prefix"`
	// PathStyle : style « path » (https://endpoint/bucket/clé). Absent = true : on n'utilise PAS le style virtual-hosted
	// (isVirtualHostedStyle=false côté Databasus). `path_style: false` l'active explicitement.
	PathStyle *bool `yaml:"path_style"`
	// Compression : mode de compression du dépôt restic de Zerobyte (off, auto ou max ; défaut auto). Sans effet sur Databasus.
	Compression string `yaml:"compression"`
}

// CompressionZerobyte : mode effectif (défaut auto).
func (s Stockage) CompressionZerobyte() string {
	if s.Compression == "" {
		return "auto"
	}
	return s.Compression
}

// StylePath : style path voulu (défaut : oui).
func (s Stockage) StylePath() bool { return s.PathStyle == nil || *s.PathStyle }

type CheckDefaut struct {
	Grace Duree `yaml:"grace"`
}

// PingDefaut : réglages du ping Healthchecks des jobs `files`. `debut` (défaut : true) envoie aussi un ping /start, par une destination de
// notification Zerobyte « generic » (événement start). Ce n'est jamais un webhook « pre » (un pre en échec annulerait la sauvegarde) ; dans
// Zerobyte 0.47.1, l'échec d'envoi d'une notification est seulement journalisé et n'affecte pas la sauvegarde.
type PingDefaut struct {
	Debut *bool `yaml:"debut"`
}

// PingDebut : le ping /start est-il voulu pour ce job ? Job, puis défauts, puis oui.
func PingDebut(j JobFichiers, d DefautsFichiers) bool {
	if j.Ping != nil && j.Ping.Debut != nil {
		return *j.Ping.Debut
	}
	if d.Ping != nil && d.Ping.Debut != nil {
		return *d.Ping.Debut
	}
	return true
}

// DefautsDatabase : valeurs par défaut de `jobs.database` (Databasus), sous `defauts.database`.
type DefautsDatabase struct {
	Mode               string       `yaml:"mode"`
	CompteLectureSeule string       `yaml:"compte_lecture_seule"`
	Retention          *Retention   `yaml:"retention"`
	Check              *CheckDefaut `yaml:"check"`
}

// DefautsFichiers : valeurs par défaut de `jobs.files` (Zerobyte), sous `defauts.files`.
type DefautsFichiers struct {
	Retention *Retention   `yaml:"retention"`
	Check     *CheckDefaut `yaml:"check"`
	Ping      *PingDefaut  `yaml:"ping"`
}

// Defauts : à la racine, seul ce qui est commun aux deux types (un seul stockage S3 partagé, un seul fuseau) ; le reste est sous
// `database` (Databasus) ou `files` (Zerobyte), comme `jobs`.
type Defauts struct {
	Stockage string          `yaml:"stockage"`
	Fuseau   string          `yaml:"fuseau"`
	Database DefautsDatabase `yaml:"database"`
	Files    DefautsFichiers `yaml:"files"`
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

// Job : job `database` (Databasus).
type Job struct {
	// Nom : libellé lisible, obligatoire (nom du job Databasus et du check Healthchecks) ; la clé du job reste l'identifiant stable.
	Nom       string     `yaml:"nom"`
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

// JobFichiers : job `files` (Zerobyte). Une tâche = un planning Zerobyte (un cron, une rétention, un check) pouvant avoir plusieurs sources.
type JobFichiers struct {
	// Nom : libellé lisible, obligatoire (nom du planning Zerobyte, préfixé du namespace, et du check Healthchecks).
	Nom       string `yaml:"nom"`
	Namespace string `yaml:"namespace"`
	// Sources : « <serveur>/<stack>#<service>:<chemin dans le conteneur> ». Le chemin hôte est déduit du bind mount du compose, jamais saisi.
	Sources   []string   `yaml:"sources"`
	Cron      string     `yaml:"cron"` // évalué dans le fuseau du conteneur Zerobyte (TZ), pas converti en UTC
	Retention *Retention `yaml:"retention"`
	Check     CheckJob   `yaml:"check"`
	Stockage  string     `yaml:"stockage"`
	// Agent : nom d'une entrée de `agents` (machine distante) ; absent = agent local de data2.
	Agent string `yaml:"agent"`
	// Avant : instantané cohérent requis avant la copie (`sqlite` ou `garage-meta`) : le compose de la stack doit porter le sidecar.
	Avant string `yaml:"avant"`
	// AChaud : accepte qu'un répertoire de données de base (PostgreSQL, MongoDB) soit copié en marche (cohérence « après crash » seulement).
	AChaud bool `yaml:"a_chaud"`
	// Exclure : motifs d'exclusion restic (excludePatterns de Zerobyte).
	Exclure []string `yaml:"exclure"`
	// Actif : false = job décrit mais ni validé en profondeur ni synchronisé (par exemple en attendant un sidecar d'instantané). Défaut : true.
	Actif *bool `yaml:"actif"`
	// Ping : surcharge de defauts.fichiers.ping (ping /start).
	Ping *PingDefaut `yaml:"ping"`
}

// EstActif : le job est synchronisé (défaut : oui).
func (j JobFichiers) EstActif() bool { return j.Actif == nil || *j.Actif }

// Jobs : deux sous-sections, `database` (Databasus) et `files` (Zerobyte).
type Jobs struct {
	Database map[string]Job         `yaml:"database"`
	Files    map[string]JobFichiers `yaml:"files"`
}

// Agent : machine distante (agent Zerobyte) pour les jobs `files` avec `agent:`.
type Agent struct {
	Stack   string `yaml:"stack"`   // stack du dépôt qui porte l'agent (peut ne pas exister encore : avertissement)
	Service string `yaml:"service"` // service de l'agent dans cette stack
	// Machine : nom de la machine dans Zerobyte (Settings → machines) ; défaut = la clé de `agents`.
	Machine string `yaml:"machine"`
}

type Fichier struct {
	Version      int                  `yaml:"version"`
	Namespaces   map[string]Namespace `yaml:"namespaces"`
	Databasus    Outil                `yaml:"databasus"`
	Healthchecks Outil                `yaml:"healthchecks"`
	// Deployer : service de la gateway dont l'environnement doit déclarer les variables secrètes (défaut : project/deploy-gateway, service deploy-gateway).
	Deployer Outil `yaml:"deployer"`
	// Zerobyte : service de l'instance Zerobyte (jobs `files`). L'URL de l'API est déduite de endpoint.md de la stack.
	Zerobyte    Outil                  `yaml:"zerobyte"`
	Agents      map[string]Agent       `yaml:"agents"`
	Passerelles map[string]Passerelle  `yaml:"passerelles"`
	Serveurs    map[string]ServeurHote `yaml:"serveurs"`
	Stockages   map[string]Stockage    `yaml:"stockages"`
	Defauts     Defauts                `yaml:"defauts"`
	Jobs        Jobs                   `yaml:"jobs"`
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
	// La v1 est reconnue avant le décodage strict (ses jobs à plat ne rentrent pas dans le format v2) : message de migration explicite.
	var entete struct {
		Version int `yaml:"version"`
	}
	if err := yaml.Unmarshal(b, &entete); err == nil && entete.Version == 1 {
		return nil, errors.New(MessageMigrationV1)
	}
	if err := verifierAnciensDefauts(b); err != nil {
		return nil, err
	}
	if err := verifierAncienBucket(b); err != nil {
		return nil, err
	}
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
	if f.Version != VersionFichier {
		return nil, fmt.Errorf("jobs.yaml : version %d non prise en charge (attendu %d)", f.Version, VersionFichier)
	}
	return &f, nil
}

// VersionFichier : version du format de jobs.yaml. La v1 (jobs à plat, sans `nom`) est refusée : voir MessageMigrationV1.
const VersionFichier = 2

// MessageMigrationV1 : explication affichée quand jobs.yaml est encore au format v1.
const MessageMigrationV1 = "jobs.yaml : version 1 (jobs à plat) non prise en charge, la version 2 est obligatoire. Migration : mettez « version: 2 » ; " +
	"déplacez les jobs actuels sous « jobs.database » (contenu inchangé) ; ajoutez un attribut « nom » (libellé lisible) à chaque job ; " +
	"ajoutez les sections « zerobyte », « agents » (facultative) et « defauts.fichiers » et les jobs de fichiers sous « jobs.files » (voir docs/specs/sauvegardes.md de cloud-infra)"

// Noms triés des jobs `database` (ordre stable pour les rapports et l'attribution des ports).
func (f *Fichier) NomsJobs() []string {
	n := make([]string, 0, len(f.Jobs.Database))
	for k := range f.Jobs.Database {
		n = append(n, k)
	}
	sort.Strings(n)
	return n
}

// NomsFichiers : noms triés des jobs `files`.
func (f *Fichier) NomsFichiers() []string {
	n := make([]string, 0, len(f.Jobs.Files))
	for k := range f.Jobs.Files {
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
func VarAPIHC(ns string) string { return "HC_API_KEY_" + MajusculesEnv(ns) }

// Outils pour les variables S3 propres à un outil : S3_<STOCKAGE>_<OUTIL>_ACCESS_KEY / _SECRET_KEY, avec repli sur les variables communes.
const (
	OutilDatabase = "DATABASE"
	OutilFiles    = "FILES"
)

func VarS3AccesOutil(st, outil string) string {
	return "S3_" + MajusculesEnv(st) + "_" + outil + "_ACCESS_KEY"
}
func VarS3SecretOutil(st, outil string) string {
	return "S3_" + MajusculesEnv(st) + "_" + outil + "_SECRET_KEY"
}

// S3Valeur : valeur de la clé S3 d'un outil (variable propre à l'outil, sinon variable commune du stockage).
func S3Valeur(env func(string) (string, bool), st, outil string, secret bool) string {
	if env == nil {
		env = os.LookupEnv
	}
	propre, commune := VarS3AccesOutil(st, outil), VarS3Acces(st)
	if secret {
		propre, commune = VarS3SecretOutil(st, outil), VarS3Secret(st)
	}
	if v, _ := env(propre); v != "" {
		return v
	}
	v, _ := env(commune)
	return v
}

// S3Manquantes : variables communes à signaler quand ni la variable de l'outil ni la commune n'est renseignée.
func S3Manquantes(env func(string) (string, bool), st, outil string) []string {
	var m []string
	if S3Valeur(env, st, outil, false) == "" {
		m = append(m, VarS3Acces(st))
	}
	if S3Valeur(env, st, outil, true) == "" {
		m = append(m, VarS3Secret(st))
	}
	return m
}

func VarS3Acces(st string) string    { return "S3_" + MajusculesEnv(st) + "_ACCESS_KEY" }
func VarS3Secret(st string) string   { return "S3_" + MajusculesEnv(st) + "_SECRET_KEY" }
func VarAdminUser(job string) string { return "DBADMIN_" + MajusculesEnv(job) + "_USER" }
func VarAdminMdp(job string) string  { return "DBADMIN_" + MajusculesEnv(job) + "_PASSWORD" }

// VarResticMdp : mot de passe du dépôt restic de Zerobyte pour un stockage (à conserver hors machine : sans lui, les snapshots sont illisibles).
func VarResticMdp(st string) string { return "RESTIC_" + MajusculesEnv(st) + "_PASSWORD" }

const (
	VarDatabasusEmail = "DATABASUS_EMAIL"
	VarDatabasusMdp   = "DATABASUS_PASSWORD"
	VarZerobyteAPI    = "ZEROBYTE_API_KEY"
	// VarCreerPlannings : interrupteur « première étape » de la gateway. Absent ou false : la synchronisation des jobs `files` ne crée que le
	// dépôt restic et les checks Healthchecks (ni volume, ni planning, ni destination, aucune suppression côté Zerobyte). true : tout.
	VarCreerPlannings = "ZEROBYTE_CREER_PLANNINGS"
	// VarRetirerAnciens : interrupteur de migration. À true ET à l'application (pas en simulation), les plannings Zerobyte qui ne sont pas
	// gérés par le deployer sont désactivés, privés de leurs notifications puis renommés « [OLD] … ». Défaut false.
	VarRetirerAnciens = "ZEROBYTE_RETIRER_ANCIENS"
	// VarAdopterDepot : si le bucket contient déjà un dépôt restic (« already initialized »), l'enregistrer dans Zerobyte (isExistingRepository)
	// avec le MÊME mot de passe au lieu de l'initialiser. Défaut false : sinon la création échoue avec les issues possibles.
	VarAdopterDepot = "ZEROBYTE_ADOPTER_DEPOT_EXISTANT"
)

// CreerPlannings lit l'interrupteur : absent ou vide = false ; true/false (1/0 aussi, casse libre) ; toute autre valeur est une erreur.
func CreerPlannings(env func(string) (string, bool)) (bool, error) {
	return interrupteur(env, VarCreerPlannings)
}

// AdopterDepotExistant lit ZEROBYTE_ADOPTER_DEPOT_EXISTANT (mêmes valeurs que CreerPlannings).
func AdopterDepotExistant(env func(string) (string, bool)) (bool, error) {
	return interrupteur(env, VarAdopterDepot)
}

// RetirerAnciens lit ZEROBYTE_RETIRER_ANCIENS (mêmes valeurs que CreerPlannings).
func RetirerAnciens(env func(string) (string, bool)) (bool, error) {
	return interrupteur(env, VarRetirerAnciens)
}

func interrupteur(env func(string) (string, bool), nom string) (bool, error) {
	if env == nil {
		env = os.LookupEnv
	}
	v, _ := env(nom)
	switch strings.ToLower(strings.TrimSpace(v)) {
	case "", "false", "0":
		return false, nil
	case "true", "1":
		return true, nil
	}
	return false, fmt.Errorf("%s : valeur %q invalide (attendu true ou false ; absente = false)", nom, v)
}

// verifierAnciensDefauts refuse, avec la correction à faire, les clés de l'ancien agencement de `defauts` (database à plat à la racine,
// `fichiers`) : sans cela un ancien fichier serait lu avec de mauvaises valeurs, ou échouerait sur un message peu parlant.
func verifierAnciensDefauts(b []byte) error {
	var d struct {
		Defauts map[string]yaml.Node `yaml:"defauts"`
	}
	if err := yaml.Unmarshal(b, &d); err != nil {
		return nil // l'erreur de forme sera rapportée par le décodage strict
	}
	var m []string
	for _, k := range []string{"mode", "compte_lecture_seule", "retention", "check"} {
		if _, ok := d.Defauts[k]; ok {
			m = append(m, fmt.Sprintf("defauts.%s : clé de `jobs.database`, à déplacer dans defauts.database.%s", k, k))
		}
	}
	if _, ok := d.Defauts["fichiers"]; ok {
		m = append(m, "defauts.fichiers : renommé defauts.files (comme jobs.files)")
	}
	for _, t := range []string{"database", "files"} {
		var sous struct {
			Stockage string `yaml:"stockage"`
		}
		if n, ok := d.Defauts[t]; ok && n.Decode(&sous) == nil && sous.Stockage != "" {
			m = append(m, fmt.Sprintf("defauts.%s.stockage : le stockage par défaut est unique, à placer à la racine de defauts (defauts.stockage)", t))
		}
	}
	if len(m) == 0 {
		return nil
	}
	return fmt.Errorf("jobs.yaml : ancien agencement de `defauts` refusé (la racine ne garde que stockage et fuseau, communs aux deux types ; le reste est sous defauts.database et defauts.files) :\n  - %s", strings.Join(m, "\n  - "))
}

// verifierAncienBucket refuse le champ `bucket` à plat des stockages (un seul bucket partagé) avec la correction à faire.
func verifierAncienBucket(b []byte) error {
	var d struct {
		Stockages map[string]struct {
			Bucket string `yaml:"bucket"`
		} `yaml:"stockages"`
	}
	if err := yaml.Unmarshal(b, &d); err != nil {
		return nil
	}
	var m []string
	for k, s := range d.Stockages {
		if s.Bucket != "" {
			m = append(m, fmt.Sprintf("stockages.%s.bucket : remplacer par « buckets: { database: %s, files: <bucket propre à Zerobyte> } » (Databasus et Zerobyte ont chacun leur bucket)", k, s.Bucket))
		}
	}
	if len(m) == 0 {
		return nil
	}
	sort.Strings(m)
	return fmt.Errorf("jobs.yaml : ancien champ `bucket` refusé :\n  - %s", strings.Join(m, "\n  - "))
}
