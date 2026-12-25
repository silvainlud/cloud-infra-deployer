package config

import (
	"errors"
	"fmt"
	"gopkg.in/yaml.v3"
	"net/url"
	"regexp"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
)

// Sauvegardes est la liste blanche du volet de synchronisation des sauvegardes (section « sauvegardes » de ressources.yaml).
// Les URL des deux outils viennent d'ici et jamais de la requête : la gateway y envoie des identifiants.
type Sauvegardes struct {
	Depots         []string `yaml:"depots"`
	Refs           []string `yaml:"refs"`
	Environnements []string `yaml:"environnements"`
	Workflows      []string `yaml:"workflows"`
	Namespaces     []string `yaml:"namespaces"` // seuls ces namespaces (donc ces variables d'environnement) peuvent être traités
	DatabasusURL   string   `yaml:"databasus_url"`
	HCURL          string   `yaml:"healthchecks_url"`
	HCSiteURL      string   `yaml:"healthchecks_site_url"` // facultatif : interface web de Healthchecks, pour les liens du rapport
	HCPingURL      string   `yaml:"healthchecks_ping_url"` // domaine de ping vu par Databasus (le webhook appelle <domaine>/<uuid du check>)
	// ZerobyteURL : URL de l'API Zerobyte (facultatif tant qu'aucun job `files` n'existe) ; la clé d'API ZEROBYTE_API_KEY vient de l'environnement.
	ZerobyteURL  string `yaml:"zerobyte_url"`
	DelaiMinutes int    `yaml:"delai_minutes"`
	// Ressources : liste blanche des ressources Coolify dont la gateway peut lire des variables, par alias libre. Le plan fournit l'uuid
	// (issu de .coolify.yaml de la stack) ; il doit figurer ici avec le même type, et seules les variables listées sont lues.
	// Chaque ressource désigne son ÉQUIPE Coolify (« equipe: INFRA » ou « PROJECT ») : c'est l'équipe, donc le jeton, qui compte, pas le serveur.
	Ressources map[string]RessourceCoolify `yaml:"ressources"`
}

// RessourceCoolify : une application ou un service Docker Compose de Coolify.
type RessourceCoolify struct {
	// Serveur : facultatif, purement informatif ; s'il est renseigné, il doit correspondre à celui du .coolify.yaml de la stack.
	// Il ne choisit jamais le jeton.
	Serveur string `yaml:"serveur"`
	// Equipe : équipe Coolify qui possède la ressource = nom de la paire COOLIFY_<NOM>_URL / COOLIFY_<NOM>_TOKEN (INFRA, PROJECT…).
	// Obligatoire. L'ancien nom « coolify » est accepté.
	Equipe    string   `yaml:"equipe"`
	UUID      string   `yaml:"uuid"`
	Type      string   `yaml:"type"` // application | service
	Variables []string `yaml:"variables"`
	// Projet et Environnement (uuid, ou nom pour l'environnement) : portées des variables partagées {{project.X}} et {{environment.X}}
	// référencées par les variables ci-dessus (lus dans le .coolify.yaml de la stack). Inutiles si aucune référence n'est utilisée.
	Projet        string `yaml:"projet"`
	Environnement string `yaml:"environnement"`
	// VariablesPartagees : noms de variables partagées que la gateway peut lire en plus de `variables` (par défaut : les mêmes noms).
	VariablesPartagees []string `yaml:"variables_partagees"`
}

// UnmarshalYAML accepte « coolify » comme ancien nom de « equipe ».
func (r *RessourceCoolify) UnmarshalYAML(n *yaml.Node) error {
	var aux struct {
		Serveur            string   `yaml:"serveur"`
		Equipe             string   `yaml:"equipe"`
		Coolify            string   `yaml:"coolify"`
		UUID               string   `yaml:"uuid"`
		Type               string   `yaml:"type"`
		Variables          []string `yaml:"variables"`
		Projet             string   `yaml:"projet"`
		Environnement      string   `yaml:"environnement"`
		VariablesPartagees []string `yaml:"variables_partagees"`
	}
	if err := n.Decode(&aux); err != nil {
		return err
	}
	if aux.Equipe != "" && aux.Coolify != "" && aux.Equipe != aux.Coolify {
		return errors.New("equipe et coolify (ancien nom) divergent : gardez equipe")
	}
	if aux.Equipe == "" {
		aux.Equipe = aux.Coolify
	}
	*r = RessourceCoolify{Serveur: aux.Serveur, Equipe: NormaliserEquipe(aux.Equipe), UUID: aux.UUID, Type: aux.Type, Variables: aux.Variables,
		Projet: aux.Projet, Environnement: aux.Environnement, VariablesPartagees: aux.VariablesPartagees}
	return nil
}

var reVarNom = regexp.MustCompile(`^[A-Z_][A-Z0-9_]{0,99}$`)

var reNamespace = regexp.MustCompile(`^[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?$`)

func urlHTTPS(u string) bool {
	p, err := url.Parse(u)
	return err == nil && (p.Scheme == "https" || p.Scheme == "http") && p.Host != "" && p.User == nil && p.RawQuery == ""
}

func (s *Sauvegardes) valider() []string {
	var e []string
	add := func(f string, a ...any) { e = append(e, "sauvegardes : "+fmt.Sprintf(f, a...)) }
	if len(s.Depots) == 0 || len(s.Refs) == 0 || len(s.Environnements) == 0 || len(s.Workflows) == 0 || len(s.Namespaces) == 0 {
		add("depots, refs, environnements, workflows et namespaces sont obligatoires")
	}
	for _, d := range s.Depots {
		if !reDepot.MatchString(d) || strings.Contains(d, "*") {
			add("dépôt %q : nom exact proprietaire/depot attendu", d)
		}
	}
	for _, r := range s.Refs {
		if strings.Contains(r, "*") || !reRef.MatchString(r) {
			add("ref %q : ref exacte attendue (pas de joker)", r)
		}
	}
	for _, n := range s.Namespaces {
		if !reNamespace.MatchString(n) {
			add("namespace %q invalide", n)
		}
	}
	for nom, u := range map[string]string{"databasus_url": s.DatabasusURL, "healthchecks_url": s.HCURL, "healthchecks_ping_url": s.HCPingURL} {
		if !urlHTTPS(u) {
			add("%s : URL http(s) sans identifiants attendue", nom)
		}
	}
	if s.ZerobyteURL != "" && !urlHTTPS(s.ZerobyteURL) {
		add("zerobyte_url : URL http(s) sans identifiants attendue")
	}
	if s.HCSiteURL != "" && !urlHTTPS(s.HCSiteURL) {
		add("healthchecks_site_url : URL http(s) sans identifiants attendue")
	}
	for alias, r := range s.Ressources {
		if !reNamespace.MatchString(alias) {
			add("coolify %q : alias invalide", alias)
		}
		if !reUUID.MatchString(r.UUID) {
			add("coolify %q : uuid mal formé", alias)
		}
		if r.Type != "application" && r.Type != "service" {
			add("coolify %q : type application ou service attendu", alias)
		}
		if !reCoolify.MatchString(r.Equipe) {
			add("coolify %q : « equipe » (paire COOLIFY_<NOM> de l'équipe Coolify, ex. INFRA ou PROJECT) obligatoire", alias)
		}
		if len(r.Variables) == 0 {
			add("coolify %q : liste blanche de variables obligatoire", alias)
		}

		for _, v := range r.Variables {
			if !reVarNom.MatchString(v) {
				add("coolify %q : nom de variable %q invalide", alias, v)
			}
		}
	}
	if s.DelaiMinutes == 0 {
		s.DelaiMinutes = 20
	}
	if s.DelaiMinutes < 1 || s.DelaiMinutes > 120 {
		add("delai_minutes : 1 à 120")
	}
	return e
}

// ErrNonAutorise est unique : aucune indication sur le critère en cause côté client.
var ErrNonAutorise = errors.New("non autorisé")

// Autoriser applique les claims épinglés (dépôt, ref, environnement, workflow exact). La raison n'est pour le journal d'audit.
func (s *Sauvegardes) Autoriser(cl *oidc.Claims) (string, error) {
	in := func(l []string, v string) bool {
		for _, x := range l {
			if x == v {
				return true
			}
		}
		return false
	}
	switch {
	case cl == nil:
		return "claims absents", ErrNonAutorise
	case !in(s.Depots, cl.Repository):
		return "dépôt non autorisé : " + cl.Repository, ErrNonAutorise
	case !in(s.Refs, cl.Ref):
		return "ref non autorisée : " + cl.Ref, ErrNonAutorise
	case !in(s.Environnements, cl.Environment):
		return "environnement non autorisé : " + cl.Environment, ErrNonAutorise
	}
	suite, ok := strings.CutPrefix(strings.ToLower(cl.JobWorkflowRef), strings.ToLower(cl.Repository)+"/")
	if !ok {
		return "job_workflow_ref d'un autre dépôt : " + cl.JobWorkflowRef, ErrNonAutorise
	}
	for _, w := range s.Workflows {
		if strings.ToLower(w) == suite {
			return "", nil
		}
	}
	return "workflow non autorisé : " + cl.JobWorkflowRef, ErrNonAutorise
}

// NamespaceAutorise indique si le namespace figure dans la liste blanche.
func (s *Sauvegardes) NamespaceAutorise(ns string) bool {
	for _, n := range s.Namespaces {
		if n == ns {
			return true
		}
	}
	return false
}

// NormaliserEquipe : nom d'équipe en majuscules, insensible à la casse (infra, Infra → INFRA) ; l'alias « projet » des .coolify.yaml
// désigne l'équipe PROJECT.
func NormaliserEquipe(s string) string {
	s = strings.ToUpper(strings.TrimSpace(s))
	if s == "PROJET" {
		return "PROJECT"
	}
	return s
}
