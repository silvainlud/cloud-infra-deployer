package sauvegardes

import (
	"encoding/json"
	"fmt"
	"gopkg.in/yaml.v3"
	"net/netip"
	"os"
	"path/filepath"
	"regexp"
	"sort"
	"strconv"
	"strings"
	"time"
	_ "time/tzdata" // fuseaux embarqués : l'image du proxy n'a pas de base tzdata
)

// Niveaux des diagnostics.
const (
	Erreur        = "erreur"
	Avertissement = "avertissement"
	Info          = "info"
)

type Diagnostic struct {
	Niveau  string `json:"niveau"`
	Job     string `json:"job,omitempty"`
	Message string `json:"message"`
}

func (d Diagnostic) String() string {
	p := d.Niveau
	if d.Job != "" {
		p += " [" + d.Job + "]"
	}
	return p + " : " + d.Message
}

// ---- plan résolu (sérialisable, sans secret) ----

type NamespacePlan struct {
	Cle         string `json:"cle"`
	Nom         string `json:"nom"`
	Description string `json:"description,omitempty"`
	Workspace   string `json:"workspace,omitempty"` // workspace Databasus (défaut : Nom)
	ProjetHCID  string `json:"projet_healthchecks_id,omitempty"`
	ProjetHC    string `json:"projet_healthchecks,omitempty"` // documentation seulement
}

type StockagePlan struct {
	Cle      string `json:"cle"`
	Type     string `json:"type"`
	Endpoint string `json:"endpoint"`
	Region   string `json:"region"`
	// Bucket : bucket de Databasus ; BucketFiles : bucket de Zerobyte (jamais le même).
	Bucket      string `json:"bucket,omitempty"`
	BucketFiles string `json:"bucket_files,omitempty"`
	Prefix      string `json:"prefix"`
	PathStyle   bool   `json:"path_style"` // true = style path ; Databasus : isVirtualHostedStyle = !path_style
	// Compression : mode de compression du dépôt restic de Zerobyte (off, auto, max).
	Compression string `json:"compression,omitempty"`
}

type JobPlan struct {
	Cle              string           `json:"cle"`
	Nom              string           `json:"nom"` // libellé : nom du job Databasus et du check Healthchecks
	Namespace        string           `json:"namespace"`
	Stockage         string           `json:"stockage"`
	Slug             string           `json:"slug"`
	Type             string           `json:"type"` // postgres | mongodb
	Source           string           `json:"source"`
	Chemin           string           `json:"chemin"` // reseau | passerelle | direct
	Passerelle       string           `json:"passerelle,omitempty"`
	Hote             string           `json:"hote"`
	Port             int              `json:"port"`
	Base             string           `json:"base"`
	AuthDatabase     string           `json:"auth_database,omitempty"`     // MongoDB : authSource (défaut admin)
	ConnexionDirecte bool             `json:"connexion_directe,omitempty"` // MongoDB : « Connexion directe » (défaut false)
	Cron             string           `json:"cron"`                        // cron en UTC (lu par Databasus)
	CronLocal        string           `json:"cron_local"`                  // cron tel qu'écrit, dans Fuseau (lu par Healthchecks)
	Fuseau           string           `json:"fuseau"`
	GraceSec         int              `json:"grace_secondes"`
	Identifiants     IdentifiantsPlan `json:"identifiants"` // noms de variables candidats seulement, jamais de valeur
	// CanauxDefinis : la clé « canaux » est présente (job ou namespace). Absente : les canaux d'un check existant ne sont pas touchés ;
	// présente et vide : ses canaux sont retirés ; sinon appariement par nom exact et type.
	CanauxDefinis      bool          `json:"canaux_definis"`
	Canaux             []CanalAlerte `json:"canaux"` // intégrations Healthchecks (nom exact et type)
	Retention          Retention     `json:"retention"`
	CompteLectureSeule string        `json:"compte_lecture_seule"` // creer | utiliser_existant (anciennement aucun)
}

// IdentifiantsPlan : noms de variables candidats, par ordre de préférence, pour lire le compte administrateur dans la ressource
// Coolify de la stack de la source (jamais de valeur). UtilisateurDeclare : utilisateur écrit en clair dans le compose ou stack.env
// du dépôt (non secret), utilisé si aucune variable candidate n'existe dans Coolify.
type IdentifiantsPlan struct {
	Utilisateur        []string `json:"utilisateur"`
	MotDePasse         []string `json:"mot_de_passe"`
	UtilisateurDeclare string   `json:"utilisateur_declare,omitempty"`
	// Ressources : ressources Coolify (uuid lus dans coolify.yaml) de la stack de la source puis des stacks associées.
	Ressources []RessourceLien `json:"ressources"`
}

var reVarCoolify = regexp.MustCompile(`^[A-Z_][A-Z0-9_]{0,99}$`)

type Redirection struct {
	Port  int    `json:"port"`
	Cible string `json:"cible"` // alias:port dans le réseau de la passerelle
	Job   string `json:"job"`
}

type PasserellePlan struct {
	Cle          string        `json:"cle"`
	Serveur      string        `json:"serveur"`
	Hote         string        `json:"hote"`
	FichierServe string        `json:"fichier_serve,omitempty"` // chemin relatif au dépôt
	Redirections []Redirection `json:"redirections"`
}

type Plan struct {
	Version      int    `json:"version"`
	SHA256       string `json:"sha256"`
	DatabasusURL string `json:"databasus_url,omitempty"`
	HCURL        string `json:"healthchecks_url,omitempty"`
	HCPingURL    string `json:"healthchecks_ping_url,omitempty"`
	HCSiteURL    string `json:"-"` // interface web de Healthchecks (liens du rapport) : jamais lue de la requête
	// ZerobyteURL : URL de l'API Zerobyte, déduite de endpoint.md ; la gateway la remplace par sa propre configuration.
	ZerobyteURL string           `json:"zerobyte_url,omitempty"`
	Namespaces  []NamespacePlan  `json:"namespaces"`
	Stockages   []StockagePlan   `json:"stockages"`
	Passerelles []PasserellePlan `json:"passerelles,omitempty"`
	Jobs        []JobPlan        `json:"jobs"` // jobs `database` (Databasus)
	// Fichiers : jobs `files` (Zerobyte), actifs seulement.
	Fichiers []FichierPlan `json:"fichiers,omitempty"`
	// Volumes : volumes Zerobyte (un par machine et racine de disque) référencés par les jobs `files`.
	Volumes []VolumePlan `json:"volumes,omitempty"`
}

// Verrou (jobs.lock.yaml) : ports de passerelle attribués, conservés d'une exécution à l'autre.
type Verrou struct {
	Version     int                       `yaml:"version"`
	Passerelles map[string]map[string]int `yaml:"passerelles"` // passerelle → job → port
}

const PortPasserelleMin = 5440

// Options de l'analyse.
type Options struct {
	Depot string // racine de cloud-infra (contient src/)
	// Verrou existant (nil = aucun) ; l'analyse en renvoie un nouveau dans Resultat.
	Verrou *Verrou
	// Env : lecture de l'environnement (tests) ; nil = os.LookupEnv.
	Env func(string) (string, bool)
	// VerifierSecrets : exige la présence des variables d'environnement secrètes.
	VerifierSecrets bool
	// Maintenant : instant de référence pour le décalage horaire du fuseau (tests) ; nil = time.Now.
	Maintenant func() time.Time
}

type Resultat struct {
	Plan        *Plan
	Verrou      *Verrou
	Diagnostics []Diagnostic
}

func (r *Resultat) Erreurs() []Diagnostic { return r.filtrer(Erreur) }
func (r *Resultat) filtrer(n string) []Diagnostic {
	var o []Diagnostic
	for _, d := range r.Diagnostics {
		if d.Niveau == n {
			o = append(o, d)
		}
	}
	return o
}
func (r *Resultat) OK() bool { return len(r.Erreurs()) == 0 }

func (r *Resultat) add(n, job, f string, a ...any) {
	r.Diagnostics = append(r.Diagnostics, Diagnostic{Niveau: n, Job: job, Message: fmt.Sprintf(f, a...)})
}

// RacineStacks renvoie <depot>/src si présent, sinon <depot>.
func RacineStacks(depot string) string {
	if st, err := os.Stat(filepath.Join(depot, "src")); err == nil && st.IsDir() {
		return filepath.Join(depot, "src")
	}
	return depot
}

func dossierStack(depot, serveur, stack string) string {
	return filepath.Join(RacineStacks(depot), serveur, filepath.FromSlash(stack))
}

// charge un compose de stack et le service demandé.
func chargerService(depot, serveur, stack, service string) (*Compose, *ServiceCompose, error) {
	c, err := LireCompose(dossierStack(depot, serveur, stack))
	if err != nil {
		return nil, nil, err
	}
	s := c.Services[service]
	if s == nil {
		return c, nil, fmt.Errorf("service %q absent de %s", service, c.Chemin)
	}
	return c, s, nil
}

var reTypeCanal = regexp.MustCompile(`^[a-z0-9_]{1,30}$`)

var reUUID = regexp.MustCompile(`^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$`)

var reCron = regexp.MustCompile(`^\S+(\s+\S+){4}$`)

// ValiderCron : expression à cinq champs (minute heure jour-du-mois mois jour-de-semaine), formes *, N, A-B, */S, A-B/S, listes.
func ValiderCron(expr string) error {
	expr = strings.TrimSpace(expr)
	if !reCron.MatchString(expr) {
		return fmt.Errorf("cron %q : cinq champs attendus", expr)
	}
	bornes := [5][2]int{{0, 59}, {0, 23}, {1, 31}, {1, 12}, {0, 7}}
	for i, champ := range strings.Fields(expr) {
		for _, part := range strings.Split(champ, ",") {
			plage, pas, aPas := strings.Cut(part, "/")
			if aPas {
				if n, err := strconv.Atoi(pas); err != nil || n < 1 {
					return fmt.Errorf("cron %q : pas invalide dans %q", expr, champ)
				}
			}
			if plage == "*" {
				continue
			}
			lo, hi, aPlage := strings.Cut(plage, "-")
			a, err := strconv.Atoi(lo)
			if err != nil {
				return fmt.Errorf("cron %q : valeur invalide dans %q", expr, champ)
			}
			b := a
			if aPlage {
				if b, err = strconv.Atoi(hi); err != nil {
					return fmt.Errorf("cron %q : valeur invalide dans %q", expr, champ)
				}
			}
			if a < bornes[i][0] || b > bornes[i][1] || a > b {
				return fmt.Errorf("cron %q : %q hors des bornes (%d-%d)", expr, champ, bornes[i][0], bornes[i][1])
			}
		}
	}
	return nil
}

// checkResolu : réglages du check Healthchecks d'un job (communs aux jobs `database` et `files`).
type checkResolu struct {
	Slug     string
	GraceSec int
	Canaux   []CanalAlerte
	Definis  bool // la clé « canaux » est présente (job ou namespace)
}

// resoudreCheck valide et résout le check d'un job : slug unique dans TOUT le fichier (database et files), grâce, canaux d'alerte.
func (r *Resultat) resoudreCheck(f *Fichier, cle, ns string, c CheckJob, defaut *CheckDefaut, slugs, canalNS map[string]string) checkResolu {
	var out checkResolu
	out.Slug = c.Slug
	if !reSlug.MatchString(out.Slug) {
		r.add(Erreur, cle, "check.slug %q invalide (^[a-z0-9_-]{1,100}$)", out.Slug)
	} else if autre, dup := slugs[out.Slug]; dup {
		r.add(Erreur, cle, "check.slug %q déjà utilisé par le job %s", out.Slug, autre)
	} else {
		slugs[out.Slug] = cle
	}
	grace := time.Duration(0)
	if c.Grace != nil {
		grace = c.Grace.Duration
	} else if defaut != nil {
		grace = defaut.Grace.Duration
	}
	out.GraceSec = int(grace.Seconds())
	out.Canaux, out.Definis = append([]CanalAlerte(nil), c.Canaux...), c.Canaux != nil
	if !out.Definis {
		out.Canaux = append([]CanalAlerte(nil), f.Namespaces[ns].Healthchecks.Canaux...)
		out.Definis = f.Namespaces[ns].Healthchecks.Canaux != nil
	}
	if len(out.Canaux) == 0 {
		r.add(Avertissement, cle, "aucun canal d'alerte : les échecs ne seront pas notifiés (healthchecks.canaux du namespace %q ou check.canaux ; %s)", ns,
			map[bool]string{true: "liste vide : les canaux du check seront retirés", false: "clé absente : les canaux d'un check existant ne sont pas modifiés"}[out.Definis])
	}
	for i, c := range out.Canaux {
		c.Nom, c.Type = strings.TrimSpace(c.Nom), strings.ToLower(strings.TrimSpace(c.Type))
		if c.Type == "" {
			c.Type = "email"
		}
		c.ID = strings.ToLower(strings.TrimSpace(c.ID))
		out.Canaux[i] = c
		if autre, ok := canalNS[c.ID]; c.ID != "" && ok && autre != ns {
			r.add(Erreur, cle, "canal %s déjà utilisé par le namespace %q : un canal Healthchecks appartient à un seul projet (clé d'API du mauvais projet ?)", c.ID, autre)
		} else if c.ID != "" {
			canalNS[c.ID] = ns
		}
		switch {
		case c.ID != "" && !reUUID.MatchString(c.ID):
			r.add(Erreur, cle, "canal id %q : UUID attendu (champ « id » de GET /api/v3/channels/)", c.ID)
		case c.ID != "" && !reTypeCanal.MatchString(c.Type):
			r.add(Erreur, cle, "canal %s : type %q invalide (ex. email)", c.ID, c.Type)
		case c.ID != "":
			// identifié par id : le nom est facultatif
		case strings.Contains(c.Nom, "A_FOURNIR"):
			r.add(Erreur, cle, "canal : nom exact de l'intégration à fournir (A_FOURNIR) : page Integrations du projet Healthchecks")
		case c.Nom == "" || strings.Contains(c.Nom, ","):
			r.add(Erreur, cle, "canal : nom d'intégration vide ou contenant une virgule (%q)", c.Nom)
		case !reTypeCanal.MatchString(c.Type):
			r.add(Erreur, cle, "canal %q : type %q invalide (ex. email)", c.Nom, c.Type)
		}
	}
	switch {
	case grace < time.Minute:
		r.add(Erreur, cle, "grâce absente ou inférieure à 1 minute (minimum de Healthchecks.io)")
	case grace < 15*time.Minute:
		r.add(Avertissement, cle, "grâce de %s : courte pour une sauvegarde (une durée de dump plus longue déclenchera une fausse alerte)", grace)
	}
	return out
}

// verifierNom : `nom` obligatoire (libellé lisible), sans caractère de contrôle, unique par namespace dans tout le fichier (database et files).
func verifierNom(r *Resultat, cle, section, nom, ns string, vus map[string]string) {
	switch {
	case nom == "":
		r.add(Erreur, cle, "nom: obligatoire (libellé lisible du job : nom du job Databasus, du planning Zerobyte et du check Healthchecks)")
		return
	case !reTexte.MatchString(nom) || len([]rune(nom)) > 100:
		r.add(Erreur, cle, "nom %q invalide (100 caractères au plus, sans caractère de contrôle)", nom)
		return
	}
	k := ns + "\x00" + nom
	if autre, dup := vus[k]; dup {
		r.add(Erreur, cle, "nom %q déjà utilisé dans le namespace %q par le job %s : les libellés sont uniques", nom, ns, autre)
		return
	}
	vus[k] = section + "/" + cle
}

// Analyser valide jobs.yaml contre le dépôt et produit le plan résolu. Les erreurs sont dans Diagnostics (niveau erreur).
func Analyser(f *Fichier, o Options) *Resultat {
	r := &Resultat{Verrou: &Verrou{Version: 1, Passerelles: map[string]map[string]int{}}}
	env := o.Env
	if env == nil {
		env = os.LookupEnv
	}
	plan := &Plan{Version: VersionPlan, SHA256: f.SHA256}
	r.Plan = plan

	// ---- sections globales ----
	for _, k := range sortedKeys(f.Namespaces) {
		n := f.Namespaces[k]
		if !reCle.MatchString(k) {
			r.add(Erreur, "", "namespace %q : identifiant invalide (minuscules, chiffres, tirets)", k)
		}
		if strings.TrimSpace(n.Nom) == "" {
			r.add(Erreur, "", "namespace %q : nom affiché manquant", k)
		}
		ws := strings.TrimSpace(n.Databasus.Workspace)
		if ws == "" {
			ws = n.Nom
		}
		if id := strings.TrimSpace(n.Healthchecks.ProjetID); id != "" && !reUUID.MatchString(id) {
			r.add(Erreur, k, "healthchecks.projet_id %q : UUID attendu (identifiant du projet dans l'URL /projects/<uuid>/)", id)
		}
		plan.Namespaces = append(plan.Namespaces, NamespacePlan{Cle: k, Nom: n.Nom, Description: n.Description, Workspace: ws, ProjetHC: strings.TrimSpace(n.Healthchecks.Projet), ProjetHCID: strings.TrimSpace(n.Healthchecks.ProjetID)})
	}
	controlerVariablesGateway(f, o, r, env)
	utiliseDB, utiliseFiles := map[string]bool{}, map[string]bool{}
	for _, j := range f.Jobs.Database {
		utiliseDB[firstNonVide(j.Stockage, f.Defauts.Stockage)] = true
	}
	for _, j := range f.Jobs.Files {
		if j.EstActif() {
			utiliseFiles[firstNonVide(j.Stockage, f.Defauts.Stockage)] = true
		}
	}
	for _, k := range sortedKeys(f.Stockages) {
		s := f.Stockages[k]
		if s.Type != "s3" {
			r.add(Erreur, "", "stockage %q : seul le type s3 est pris en charge", k)
		}
		if s.Endpoint == "" {
			r.add(Erreur, "", "stockage %q : endpoint obligatoire", k)
		}
		if utiliseDB[k] && s.Buckets.Database == "" {
			r.add(Erreur, "", "stockage %q : buckets.database obligatoire (bucket de Databasus)", k)
		}
		if utiliseFiles[k] && s.Buckets.Files == "" {
			r.add(Erreur, "", "stockage %q : buckets.files obligatoire (bucket propre à Zerobyte) : aucun dépôt Zerobyte n'est créé tant qu'il n'est pas défini", k)
		}
		if s.Buckets.Database != "" && s.Buckets.Database == s.Buckets.Files {
			r.add(Erreur, "", "stockage %q : Databasus et Zerobyte doivent avoir chacun leur bucket (%q est donné aux deux ; Zerobyte n'a pas de préfixe S3 et occupe la racine du sien)", k, s.Buckets.Files)
		}
		for nom, v := range map[string]string{"buckets.database": s.Buckets.Database, "buckets.files": s.Buckets.Files} {
			if strings.Contains(v, "A_FOURNIR") || strings.Contains(v, "A_CONFIRMER") {
				r.add(Erreur, "", "stockage %q : %s = %q : valeur à fournir (nom réel du bucket)", k, nom, v)
			}
		}
		if c := s.CompressionZerobyte(); c != "off" && c != "auto" && c != "max" {
			r.add(Erreur, "", "stockage %q : compression %q invalide (off, auto ou max)", k, s.Compression)
		}
		for _, v := range []string{s.Endpoint, s.Region} {
			if strings.Contains(v, "A_FOURNIR") {
				r.add(Erreur, "", "stockage %q : valeur à fournir (A_FOURNIR)", k)
			}
		}
		plan.Stockages = append(plan.Stockages, StockagePlan{Cle: k, Type: s.Type, Endpoint: s.Endpoint, Region: s.Region,
			Bucket: s.Buckets.Database, BucketFiles: s.Buckets.Files, Prefix: strings.Trim(s.Prefix, "/"), PathStyle: s.StylePath(), Compression: s.CompressionZerobyte()})
	}
	if f.Defauts.Stockage != "" {
		if _, ok := f.Stockages[f.Defauts.Stockage]; !ok {
			r.add(Erreur, "", "defauts.stockage %q non défini dans stockages", f.Defauts.Stockage)
		}
	}
	fuseau := f.Defauts.Fuseau
	if fuseau == "" {
		fuseau = "UTC"
	}
	if _, err := time.LoadLocation(fuseau); err != nil {
		r.add(Erreur, "", "defauts.fuseau %q inconnu", fuseau)
	}
	if fuseau != "UTC" {
		r.add(Avertissement, "", "fuseau %q : Databasus évalue ses cron en UTC (le TZ du conteneur est sans effet) : le cron de jobs.yaml est converti en UTC avec le décalage actuel, et Healthchecks reçoit le cron d'origine avec tz=%s. Au changement d'heure (mars, octobre) la sauvegarde glisse d'une heure tant que la synchronisation n'a pas été relancée : la relancer après chaque changement d'heure", fuseau, fuseau)
	}
	switch m := f.Defauts.Database.Mode; m {
	case "", "logique":
	default:
		r.add(Erreur, "", "defauts.database.mode %q non pris en charge (seul « logique » l'est)", m)
	}
	compte := f.Defauts.Database.CompteLectureSeule
	switch compte {
	case "":
		compte = "creer"
	case "creer":
	case "utiliser_existant", "aucun":
		compte = "utiliser_existant"
	default:
		r.add(Erreur, "", "defauts.database.compte_lecture_seule %q : « creer » ou « utiliser_existant » attendu", compte)
	}
	if f.Defauts.Database.Retention != nil && (f.Defauts.Database.Retention.Vide() || f.Defauts.Database.Retention.negatif()) {
		r.add(Erreur, "", "defauts.database.retention : au moins un niveau positif est obligatoire")
	}

	// ---- outils ----
	dbSrv, dbStack, err := ParserStack(f.Databasus.Stack)
	if err != nil {
		r.add(Erreur, "", "databasus.stack : %v", err)
	} else {
		_, svc, e := chargerService(o.Depot, dbSrv, dbStack, f.Databasus.Service)
		if e != nil {
			r.add(Erreur, "", "databasus : %v", e)
		} else {
			if _, ok := svc.Networks[NomReseauSauvegarde]; !ok {
				r.add(Erreur, "", "databasus : le service %s n'est pas sur le réseau %s", f.Databasus.Service, NomReseauSauvegarde)
			}
		}
		plan.DatabasusURL = f.Databasus.URL
		if plan.DatabasusURL == "" {
			plan.DatabasusURL = DeduireURL(dossierStack(o.Depot, dbSrv, dbStack), f.Databasus.Service)
		}
	}
	if hcSrv, hcStack, e := ParserStack(f.Healthchecks.Stack); e != nil {
		r.add(Erreur, "", "healthchecks.stack : %v", e)
	} else if c, svc, e := chargerService(o.Depot, hcSrv, hcStack, f.Healthchecks.Service); e != nil {
		r.add(Erreur, "", "healthchecks : %v", e)
	} else {
		ping := f.Healthchecks.PingURL
		if ping == "" {
			ping = c.Env(svc)["PING_ENDPOINT"]
		}
		if ping == "" {
			r.add(Erreur, "", "healthchecks : URL de ping introuvable (PING_ENDPOINT absent du compose et healthchecks.ping_url non défini)")
		}
		plan.HCPingURL = strings.TrimRight(ping, "/")
		plan.HCURL = f.Healthchecks.URL
		if plan.HCURL == "" && ping != "" {
			plan.HCURL = origine(ping)
		}
	}

	// ---- passerelles ----
	type passerelleRes struct {
		serveur string
		compose *Compose
		svc     *ServiceCompose
		hote    string
		ok      bool
	}
	pass := map[string]*passerelleRes{}
	for _, k := range sortedKeys(f.Passerelles) {
		p := f.Passerelles[k]
		res := &passerelleRes{serveur: p.Serveur}
		pass[k] = res
		srv, stack, e := ParserStack(p.Stack)
		if e != nil {
			r.add(Erreur, "", "passerelle %q : %v", k, e)
			continue
		}
		if p.Serveur != srv {
			r.add(Erreur, "", "passerelle %q : serveur %q différent de celui de la stack (%s)", k, p.Serveur, srv)
			continue
		}
		c, svc, e := chargerService(o.Depot, srv, stack, p.Service)
		if e != nil {
			r.add(Erreur, "", "passerelle %q : %v", k, e)
			continue
		}
		if !strings.Contains(strings.ToLower(svc.Image), "tailscale/tailscale") {
			r.add(Erreur, "", "passerelle %q : le service %s n'est pas un nœud Tailscale (image %q)", k, p.Service, svc.Image)
			continue
		}
		res.compose, res.svc, res.ok = c, svc, true
		res.hote = p.Hote
		if res.hote == "" {
			res.hote = svc.Hostname
		}
		if res.hote == "" {
			r.add(Erreur, "", "passerelle %q : aucun nom d'hôte (hostname du service ou passerelles.%s.hote)", k, k)
		}
		if p.IPCle != "" {
			ip, e := ipNoeudTailnet(o.Depot, p.IPCle)
			if e != nil {
				r.add(Erreur, "", "passerelle %q : %v", k, e)
				res.ok = false
				continue
			}
			res.hote = ip.String()
			r.add(Info, "", "passerelle %q : Databasus joint le nœud %s par son IP tailnet %s (commun/headscale/ips-tailnet.yaml)", k, res.svc.Hostname, res.hote)
		} else {
			r.add(Avertissement, "", "passerelle %q : sans ip_cle, Databasus joint le nœud par son nom %q, que le DNS Docker ne résout pas (database_connection_failed) : déclarez le nœud dans commun/headscale/ips-tailnet.yaml (noeuds) et ip_cle", k, res.hote)
		}
	}

	// ---- jobs ----
	slugs := map[string]string{}
	type forward struct {
		job, cible string
		seed       int
	}
	forwards := map[string][]forward{}
	canalNS := map[string]string{} // id de canal Healthchecks → namespace : un canal appartient à un seul projet
	noms := map[string]string{}    // « <namespace>\x00<nom> » → clé du job : un libellé par namespace
	for _, cle := range f.NomsJobs() {
		j := f.Jobs.Database[cle]
		jp := JobPlan{Cle: cle, Nom: strings.TrimSpace(j.Nom), Namespace: j.Namespace, Type: j.Type, Source: j.Source, Cron: j.Cron, CronLocal: j.Cron, Fuseau: fuseauDefaut(f), CompteLectureSeule: compte}
		switch j.CompteLectureSeule {
		case "":
		case "creer":
			jp.CompteLectureSeule = "creer"
		case "utiliser_existant", "aucun":
			jp.CompteLectureSeule = "utiliser_existant"
		default:
			r.add(Erreur, cle, "compte_lecture_seule %q : « creer » ou « utiliser_existant » attendu", j.CompteLectureSeule)
		}
		if jp.CompteLectureSeule == "utiliser_existant" {
			r.add(Avertissement, cle, "compte_lecture_seule: utiliser_existant : les identifiants lus dans Coolify (privilèges plus larges que nécessaire, mot de passe réutilisé) sont enregistrés tels quels dans Databasus ; à réserver aux bases où un compte en lecture seule ne peut pas être créé (réplique)")
		}
		if !reCle.MatchString(cle) {
			r.add(Erreur, cle, "nom de job invalide (minuscules, chiffres, tirets)")
		}
		verifierNom(r, cle, "database", jp.Nom, j.Namespace, noms)
		if _, ok := f.Namespaces[j.Namespace]; !ok {
			r.add(Erreur, cle, "namespace %q non défini", j.Namespace)
		}
		// stockage
		jp.Stockage = j.Stockage
		if jp.Stockage == "" {
			jp.Stockage = f.Defauts.Stockage
		}
		if _, ok := f.Stockages[jp.Stockage]; !ok {
			r.add(Erreur, cle, "stockage %q non défini", jp.Stockage)
		}
		// rétention (toujours présente)
		switch {
		case j.Retention != nil:
			jp.Retention = *j.Retention
		case f.Defauts.Database.Retention != nil:
			jp.Retention = *f.Defauts.Database.Retention
		}
		if jp.Retention.Vide() || jp.Retention.negatif() {
			r.add(Erreur, cle, "rétention absente ou vide : définissez retention ou defauts.database.retention (au moins un niveau positif)")
		}
		// planning et check
		if err := ValiderCron(j.Cron); err != nil {
			r.add(Erreur, cle, "%v", err)
		} else if utc, err := ConvertirCronEnUTC(j.Cron, jp.Fuseau, maintenant(o)); err != nil {
			r.add(Erreur, cle, "%v", err)
		} else {
			jp.Cron = utc // cron lu par Databasus (UTC) ; CronLocal : cron d'origine, lu par Healthchecks avec tz=Fuseau
			if utc != j.Cron {
				r.add(Info, cle, "cron %q (%s) → %q UTC pour Databasus", j.Cron, jp.Fuseau, utc)
			}
		}
		ck := r.resoudreCheck(f, cle, j.Namespace, j.Check, f.Defauts.Database.Check, slugs, canalNS)
		jp.Slug, jp.GraceSec, jp.Canaux, jp.CanauxDefinis = ck.Slug, ck.GraceSec, ck.Canaux, ck.Definis
		// source
		src, err := ParserSource(j.Source)
		if err != nil {
			r.add(Erreur, cle, "%v", err)
			plan.Jobs = append(plan.Jobs, jp)
			continue
		}
		c, svc, err := chargerService(o.Depot, src.Serveur, src.Stack, src.Service)
		if err != nil {
			r.add(Erreur, cle, "source %s : %v", src, err)
			plan.Jobs = append(plan.Jobs, jp)
			continue
		}
		moteur, okm := moteurs[j.Type]
		if !okm {
			r.add(Erreur, cle, "type %q inconnu (postgres ou mongodb)", j.Type)
		} else if img := MoteurDeImage(svc.Image); img != j.Type {
			r.add(Erreur, cle, "type %q incohérent avec l'image %q du service %s", j.Type, svc.Image, src.Service)
		}
		jp.Port = moteur.Port
		ownerNom, owner, err := c.Proprietaire(src.Service)
		if err != nil {
			r.add(Erreur, cle, "%v", err)
		}
		// base à sauvegarder : toujours précisée dans jobs.yaml ; comparée à ce que dit le compose
		jp.Base = j.Base
		if j.Type == "mongodb" {
			jp.AuthDatabase = j.AuthDatabase
			jp.ConnexionDirecte = j.ConnexionDirecte
			if jp.AuthDatabase == "" {
				jp.AuthDatabase = "admin"
			}
		}
		if jp.Base == "" {
			if j.Type == "postgres" {
				jp.Base = "postgres" // base par défaut de PostgreSQL quand rien n'est précisé
			} else {
				r.add(Erreur, cle, "base: obligatoire pour MongoDB dans jobs.yaml (nom de la base à sauvegarder)")
			}
		}
		if trouvee, sur := deduireBase(c.Env(svc), j.Type); jp.Base != "" && trouvee != "" && trouvee != jp.Base {
			if sur {
				r.add(Avertissement, cle, "base: %q diffère du nom trouvé dans le compose (%q) : à vérifier (normal pour une réplique ou une base créée à part)", jp.Base, trouvee)
			} else {
				r.add(Avertissement, cle, "base: %q diffère du nom déduit de POSTGRES_USER (%q, POSTGRES_DB absent du compose) : à vérifier", jp.Base, trouvee)
			}
		}
		jp.Identifiants = deduireIdentifiants(r, cle, j, c, svc, o.Depot)
		r.add(Info, cle, "identifiants (lus dans la ressource Coolify de %s) : utilisateur ∈ [%s]%s ; mot de passe ∈ [%s]", stackDe(j.Source), strings.Join(jp.Identifiants.Utilisateur, ", "),
			map[bool]string{true: " (repli : utilisateur déclaré dans le dépôt)", false: ""}[jp.Identifiants.UtilisateurDeclare != ""], strings.Join(jp.Identifiants.MotDePasse, ", "))
		aliasSauv := ""
		if owner != nil {
			if rs, ok := owner.Networks[NomReseauSauvegarde]; ok && len(rs.Aliases) > 0 {
				aliasSauv = rs.Aliases[0]
			}
		}
		switch j.Via {
		case "":
			jp.Chemin = "reseau"
			if src.Serveur != dbSrv {
				r.add(Erreur, cle, "la source est sur le serveur %q, Databasus sur %q : précisez via (une passerelle ou direct)", src.Serveur, dbSrv)
			}
			if owner != nil && aliasSauv == "" {
				r.add(Erreur, cle, "le service %s (réseau porté par %s) n'a pas d'alias sur le réseau %s", src.Service, ownerNom, NomReseauSauvegarde)
			}
			jp.Hote = aliasSauv
		case "direct":
			jp.Chemin = "direct"
			if src.Serveur == dbSrv {
				r.add(Erreur, cle, "via: direct sur le serveur de Databasus (%s) : omettez via (réseau %s)", dbSrv, NomReseauSauvegarde)
			}
			hote := f.Serveurs[src.Serveur].Hote
			if hote == "" {
				r.add(Erreur, cle, "via: direct exige serveurs.%s.hote (adresse du serveur, seule information réseau du fichier)", src.Serveur)
			}
			jp.Hote = hote
			if svc != nil {
				port := 0
				for _, p := range svc.Ports {
					if p.Conteneur == moteur.Port {
						port = p.Hote
					}
				}
				if port == 0 {
					r.add(Erreur, cle, "via: direct : le compose ne publie pas le port %d du service %s", moteur.Port, src.Service)
				}
				jp.Port = port
			}
		default:
			jp.Chemin = "passerelle"
			jp.Passerelle = j.Via
			pr, ok := pass[j.Via]
			if !ok {
				r.add(Erreur, cle, "passerelle %q absente de passerelles : on ne peut sauvegarder un serveur qui n'est pas dans l'agent Tailscale de sauvegarde", j.Via)
				break
			}
			if !pr.ok {
				r.add(Erreur, cle, "passerelle %q invalide (voir les erreurs de la passerelle)", j.Via)
				break
			}
			if pr.serveur != src.Serveur {
				r.add(Erreur, cle, "la passerelle %q est sur le serveur %q, la source sur %q : le nom réseau de la source ne serait pas résolu", j.Via, pr.serveur, src.Serveur)
			}
			if src.Serveur == dbSrv {
				r.add(Avertissement, cle, "source située sur le serveur de Databasus (%s) et passée par la passerelle %s : détour inutile, le réseau %s suffit", dbSrv, j.Via, NomReseauSauvegarde)
			}
			_, pown, _ := pr.compose.Proprietaire(f.Passerelles[j.Via].Service)
			partage := false
			if owner != nil && pown != nil {
				for rn := range owner.Networks {
					if _, ok := pown.Networks[rn]; ok {
						partage = true
					}
				}
			}
			if !partage && owner != nil {
				r.add(Erreur, cle, "le service %s ne partage aucun réseau avec la passerelle %s : il n'est pas joignable depuis son agent Tailscale", src.Service, j.Via)
			}
			if owner != nil && aliasSauv == "" {
				r.add(Erreur, cle, "le service %s n'a pas d'alias sur le réseau %s : la passerelle ne peut pas le viser", src.Service, NomReseauSauvegarde)
			}
			jp.Hote = pr.hote
			if aliasSauv != "" {
				forwards[j.Via] = append(forwards[j.Via], forward{job: cle, cible: fmt.Sprintf("%s:%d", aliasSauv, moteur.Port)})
			}
		}
		// secrets
		if o.VerifierSecrets {
			noms := []string{VarAPIHC(j.Namespace)} // DBADMIN_* : repli facultatif
			if st, ok := f.Stockages[jp.Stockage]; ok && st.Type == "s3" {
				noms = append(noms, S3Manquantes(env, jp.Stockage, OutilDatabase)...)
			}
			for _, n := range noms {
				if strings.HasPrefix(n, "S3_") {
					r.add(Erreur, cle, "variable d'environnement %s absente (ou %s / %s propres à Databasus)", n, VarS3AccesOutil(jp.Stockage, OutilDatabase), VarS3SecretOutil(jp.Stockage, OutilDatabase))
					continue
				}
				if v, ok := env(n); !ok || v == "" {
					r.add(Erreur, cle, "variable d'environnement %s absente", n)
				}
			}
		}
		plan.Jobs = append(plan.Jobs, jp)
	}
	if o.VerifierSecrets && len(f.Jobs.Database) > 0 {
		for _, n := range []string{VarDatabasusEmail, VarDatabasusMdp} {
			if v, ok := env(n); !ok || v == "" {
				r.add(Erreur, "", "variable d'environnement %s absente", n)
			}
		}
	}

	// ---- jobs `files` (Zerobyte) : mêmes namespaces, mêmes slugs de check, mêmes canaux ----
	r.analyserFichiers(f, o, plan, slugs, canalNS, noms, env)
	controlerVariablesFichiers(f, o, r, plan)

	// ---- ports des passerelles + serve.json ----
	for _, k := range sortedKeys(pass) {
		pr := pass[k]
		pp := PasserellePlan{Cle: k, Serveur: pr.serveur, Hote: pr.hote}
		if pr.ok {
			pp.FichierServe = fichierServe(pr.compose, pr.svc, RacineStacks(o.Depot), filepath.Dir(pr.compose.Chemin))
		}
		existants := lireServe(filepath.Join(o.Depot, filepath.FromSlash(pp.FichierServe)))
		ports := map[string]int{}
		if o.Verrou != nil {
			for j, p := range o.Verrou.Passerelles[k] {
				ports[j] = p
			}
		}
		utilises := map[int]bool{}
		for _, p := range ports {
			utilises[p] = true
		}
		fw := forwards[k]
		sort.Slice(fw, func(a, b int) bool { return fw[a].job < fw[b].job })
		for _, w := range fw {
			if _, ok := ports[w.job]; ok {
				continue
			}
			// reprise d'une redirection déjà présente vers la même cible
			for p, cible := range existants {
				if cible == w.cible && !utilises[p] {
					ports[w.job] = p
					utilises[p] = true
					break
				}
			}
		}
		for _, w := range fw {
			if _, ok := ports[w.job]; ok {
				continue
			}
			p := PortPasserelleMin
			for utilises[p] || existants[p] != "" {
				p++
			}
			ports[w.job] = p
			utilises[p] = true
		}
		verrou := map[string]int{}
		for _, w := range fw {
			p := ports[w.job]
			verrou[w.job] = p
			pp.Redirections = append(pp.Redirections, Redirection{Port: p, Cible: w.cible, Job: w.job})
			for i := range plan.Jobs {
				if plan.Jobs[i].Cle == w.job {
					plan.Jobs[i].Port = p
				}
			}
		}
		sort.Slice(pp.Redirections, func(a, b int) bool { return pp.Redirections[a].Port < pp.Redirections[b].Port })
		if len(verrou) > 0 {
			r.Verrou.Passerelles[k] = verrou
		}
		for p, cible := range existants {
			gere := false
			for _, w := range pp.Redirections {
				if w.Port == p {
					gere = true
				}
			}
			if !gere {
				r.add(Avertissement, "", "passerelle %s : la redirection %d → %s de serve.json n'est pas gérée par jobs.yaml (conservée telle quelle)", k, p, cible)
			}
		}
		plan.Passerelles = append(plan.Passerelles, pp)
	}
	return r
}

func sortedKeys[V any](m map[string]V) []string {
	k := make([]string, 0, len(m))
	for x := range m {
		k = append(k, x)
	}
	sort.Strings(k)
	return k
}

// deduireBase : nom de la base et certitude (POSTGRES_DB / MONGO_INITDB_DATABASE explicites = sûr ; repli sur POSTGRES_USER = incertain).
func deduireBase(env map[string]string, typ string) (string, bool) {
	switch typ {
	case "postgres":
		if v := env["POSTGRES_DB"]; v != "" {
			return v, true
		}
		if v := env["POSTGRES_USER"]; v != "" {
			return v, false
		}
		return "postgres", false
	case "mongodb":
		return env["MONGO_INITDB_DATABASE"], true
	}
	return "", true
}

func origine(u string) string {
	i := strings.Index(u, "://")
	if i < 0 {
		return u
	}
	rest := u[i+3:]
	if j := strings.Index(rest, "/"); j >= 0 {
		rest = rest[:j]
	}
	return u[:i+3] + rest
}

var reURLEndpoint = regexp.MustCompile("`(https://[^`\\s:/]+)(?::\\d+)?`")

// DeduireURL lit la première ligne de tableau d'endpoint.md qui commence par « | <service> | » et en tire le domaine https.
func DeduireURL(dossier, service string) string {
	b, err := os.ReadFile(filepath.Join(dossier, "endpoint.md"))
	if err != nil {
		return ""
	}
	for _, l := range strings.Split(string(b), "\n") {
		if strings.HasPrefix(l, "| "+service+" |") {
			if m := reURLEndpoint.FindStringSubmatch(l); m != nil {
				return m[1]
			}
		}
	}
	return ""
}

// fichierServe : chemin (relatif au dépôt) du serve.json lu par le nœud, d'après TS_SERVE_CONFIG et le volume monté.
func fichierServe(c *Compose, svc *ServiceCompose, racine, dossierStack string) string {
	cible := ""
	for k, v := range c.Env(svc) {
		if k == "TS_SERVE_CONFIG" {
			cible = v
		}
	}
	if cible == "" {
		return ""
	}
	for _, v := range svc.Volumes {
		s, ok := v.(string)
		if !ok {
			continue
		}
		parts := strings.Split(s, ":")
		if len(parts) < 2 || !strings.HasPrefix(parts[0], "./") {
			continue
		}
		if rel, ok := strings.CutPrefix(cible, parts[1]+"/"); ok {
			abs := filepath.Join(dossierStack, filepath.FromSlash(parts[0]), rel)
			depotRel, err := filepath.Rel(filepath.Dir(racine), abs)
			if err != nil {
				return ""
			}
			return filepath.ToSlash(depotRel)
		}
	}
	return ""
}

// lireServe : redirections TCP existantes (port → cible).
func lireServe(chemin string) map[int]string {
	out := map[int]string{}
	b, err := os.ReadFile(chemin)
	if err != nil {
		return out
	}
	var s struct {
		TCP map[string]struct {
			TCPForward string `json:"TCPForward"`
		} `json:"TCP"`
	}
	if json.Unmarshal(b, &s) != nil {
		return out
	}
	for p, v := range s.TCP {
		if n, err := strconv.Atoi(p); err == nil {
			out[n] = v.TCPForward
		}
	}
	return out
}

// controlerVariablesGateway : chaque namespace doit avoir sa variable HC_API_KEY_<NS> déclarée
// (clés de « environment ») dans le compose de la gateway, sinon Coolify ne les passerait pas au conteneur. Affiche aussi, une
// ligne par namespace, les variables attendues et leur présence dans l'environnement du processus (jamais les valeurs).
func controlerVariablesGateway(f *Fichier, o Options, r *Resultat, env func(string) (string, bool)) {
	d := f.Deployer
	if d.Stack == "" {
		d.Stack = "project/deploy-gateway"
	}
	if d.Service == "" {
		d.Service = "deploy-gateway"
	}
	var declarees map[string]string
	srv, stack, err := ParserStack(d.Stack)
	if err != nil {
		r.add(Erreur, "", "deployer.stack : %v", err)
	} else if _, svc, e := chargerService(o.Depot, srv, stack, d.Service); e != nil {
		r.add(Erreur, "", "deployer : %v", e)
	} else {
		declarees = svc.Environment
	}
	for _, k := range sortedKeys(f.Namespaces) {
		attendues := []string{VarAPIHC(k)}
		var etat []string
		for _, v := range attendues {
			s := v
			if declarees != nil {
				if _, ok := declarees[v]; !ok {
					r.add(Erreur, k, "variable %s non déclarée dans l'environnement du service %s (%s) : ajoutez-la à compose.yaml", v, d.Service, d.Stack)
					s += " (absente du compose)"
				}
			}
			if o.VerifierSecrets {
				if x, ok := env(v); ok && x != "" {
					s += " : définie"
				} else {
					s += " : absente"
				}
			}
			etat = append(etat, s)
		}
		canaux := "(aucun : les échecs ne seront pas notifiés)"
		if c := f.Namespaces[k].Healthchecks.Canaux; len(c) > 0 {
			var noms []string
			for _, x := range c {
				t := x.Type
				if t == "" {
					t = "email"
				}
				if len(x.ID) >= 8 {
					noms = append(noms, fmt.Sprintf("canal %s… (%s)", x.ID[:8], t))
					continue
				}
				noms = append(noms, fmt.Sprintf("« %s » (%s)", x.Nom, t))
			}
			canaux = strings.Join(noms, ", ")
		}
		r.add(Info, k, "variables attendues : %s ; canaux d'alerte : %s", strings.Join(etat, " ; "), canaux)
	}
}

// Convention par moteur : variables de l'image (ou d'applications courantes) où se trouvent le compte administrateur.
var variablesIdentifiants = map[string]struct{ utilisateur, motDePasse []string }{
	"postgres": {
		utilisateur: []string{"POSTGRES_USER", "DB_USERNAME", "KC_DB_USERNAME", "PGUSER"},
		motDePasse:  []string{"POSTGRES_PASSWORD", "DB_PASSWORD", "KC_DB_PASSWORD", "PGPASSWORD"},
	},
	"mongodb": {
		utilisateur: []string{"MONGO_INITDB_ROOT_USERNAME"},
		motDePasse:  []string{"MONGO_INITDB_ROOT_PASSWORD"},
	},
}

// deduireIdentifiants construit la liste de variables candidates d'un job : la surcharge de jobs.yaml d'abord, puis pour chaque variable
// de la convention du moteur, les références ${X} qu'elle contient dans le compose de la source (c'est X qui existe dans Coolify), puis
// son propre nom.
func deduireIdentifiants(r *Resultat, cle string, j Job, c *Compose, svc *ServiceCompose, depot string) IdentifiantsPlan {
	conv := variablesIdentifiants[j.Type]
	brut := c.EnvBrut(svc)
	resolu := c.Env(svc)
	candidats := func(surcharge string, noms []string) []string {
		var l []string
		vu := map[string]bool{}
		ajoute := func(n string) {
			if n != "" && !vu[n] {
				vu[n] = true
				l = append(l, n)
			}
		}
		if surcharge != "" {
			if !reVarCoolify.MatchString(surcharge) {
				r.add(Erreur, cle, "identifiants : nom de variable %q invalide (MAJUSCULES_ET_TIRETS_BAS)", surcharge)
			}
			ajoute(surcharge)
			return l
		}
		for _, n := range noms {
			for _, m := range reInterp.FindAllStringSubmatch(brut[n], -1) {
				ajoute(m[1])
			}
			ajoute(n)
		}
		return l
	}
	var surU, surM string
	if j.Identifiants != nil {
		surU, surM = j.Identifiants.Utilisateur, j.Identifiants.MotDePasse
	}
	p := IdentifiantsPlan{Utilisateur: candidats(surU, conv.utilisateur), MotDePasse: candidats(surM, conv.motDePasse)}
	for _, n := range conv.utilisateur {
		if v := resolu[n]; v != "" {
			p.UtilisateurDeclare = v
			break
		}
	}
	stacks := []string{stackDe(j.Source)}
	if j.Identifiants != nil {
		stacks = append(stacks, j.Identifiants.Aussi...)
	}
	vus := map[string]bool{}
	for _, st := range stacks {
		if vus[st] {
			continue
		}
		vus[st] = true
		srv, stack, err := ParserStack(st)
		if err != nil {
			r.add(Erreur, cle, "identifiants.aussi : %v", err)
			continue
		}
		rl, err := LireLien(depot, srv, stack)
		if err != nil {
			r.add(Erreur, cle, "stack %s : %v", st, err)
			continue
		}
		p.Ressources = append(p.Ressources, rl)
	}
	if p.UtilisateurDeclare == "" && j.Type == "postgres" && surU == "" {
		p.UtilisateurDeclare = "postgres" // utilisateur par défaut de l'image officielle
	}
	return p
}

// stackDe : « <serveur>/<stack> » d'une source « <serveur>/<stack>#<service> ».
func stackDe(source string) string {
	st, _, _ := strings.Cut(source, "#")
	return st
}

func fuseauDefaut(f *Fichier) string {
	if f.Defauts.Fuseau == "" {
		return "UTC"
	}
	return f.Defauts.Fuseau
}

func maintenant(o Options) time.Time {
	if o.Maintenant != nil {
		return o.Maintenant()
	}
	return time.Now()
}

const (
	fichierIPsTailnet = "commun/headscale/ips-tailnet.yaml"
	ipAFournir        = "A_FOURNIR"
)

var reseauTailnet = netip.MustParsePrefix("100.64.0.0/10")

type ipsTailnet struct {
	Serveurs map[string]string `yaml:"serveurs"`
	Noeuds   map[string]string `yaml:"noeuds"`
}

// ipNoeudTailnet lit l'IP tailnet d'un nœud dans la source unique des IP et la contrôle : présente (pas A_FOURNIR), valide,
// dans 100.64.0.0/10, distincte des IP des serveurs et des autres nœuds.
func ipNoeudTailnet(depot, cle string) (netip.Addr, error) {
	chemin := filepath.Join(depot, filepath.FromSlash(fichierIPsTailnet))
	b, err := os.ReadFile(chemin)
	if err != nil {
		return netip.Addr{}, fmt.Errorf("ip_cle %q : %s illisible : %v", cle, fichierIPsTailnet, err)
	}
	var f ipsTailnet
	if err := yaml.Unmarshal(b, &f); err != nil {
		return netip.Addr{}, fmt.Errorf("%s : %v", fichierIPsTailnet, err)
	}
	brute, ok := f.Noeuds[cle]
	if !ok || strings.TrimSpace(brute) == "" {
		return netip.Addr{}, fmt.Errorf("nœud %q absent de la section noeuds de %s : ajoutez « %s: <IP tailnet du nœud> »", cle, fichierIPsTailnet, cle)
	}
	if strings.TrimSpace(brute) == ipAFournir {
		return netip.Addr{}, fmt.Errorf("IP du nœud %q à fournir : remplacez %s par l'adresse tailnet du nœud (headscale nodes list) dans noeuds.%s de %s", cle, ipAFournir, cle, fichierIPsTailnet)
	}
	ip, err := netip.ParseAddr(strings.TrimSpace(brute))
	if err != nil || !ip.Is4() {
		return netip.Addr{}, fmt.Errorf("noeuds.%s de %s : %q n'est pas une adresse IPv4", cle, fichierIPsTailnet, brute)
	}
	if !reseauTailnet.Contains(ip) {
		return netip.Addr{}, fmt.Errorf("noeuds.%s de %s : %s n'est pas dans %s", cle, fichierIPsTailnet, ip, reseauTailnet)
	}
	for nom, v := range f.Serveurs {
		if strings.TrimSpace(v) == ip.String() {
			return netip.Addr{}, fmt.Errorf("noeuds.%s : %s est déjà l'IP du serveur %s", cle, ip, nom)
		}
	}
	for nom, v := range f.Noeuds {
		if nom != cle && strings.TrimSpace(v) == ip.String() {
			return netip.Addr{}, fmt.Errorf("noeuds.%s : %s est déjà l'IP du nœud %s", cle, ip, nom)
		}
	}
	return ip, nil
}

// HoteTailnetValide : un hôte de passerelle envoyé à la gateway doit être une IP tailnet (jamais un nom).
func HoteTailnetValide(h string) bool {
	ip, err := netip.ParseAddr(h)
	return err == nil && ip.Is4() && reseauTailnet.Contains(ip)
}

func firstNonVide(a, b string) string {
	if a != "" {
		return a
	}
	return b
}
