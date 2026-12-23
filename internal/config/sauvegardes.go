package config

import (
	"errors"
	"fmt"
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
	DelaiMinutes   int      `yaml:"delai_minutes"`
	// Coolify : liste blanche des ressources Coolify dont la gateway peut lire des variables, par alias libre. Le plan fournit l'uuid
	// (issu de coolify.yaml de la stack) ; il doit figurer ici avec le même serveur et le même type, et seules les variables listées
	// sont lues.
	Coolify map[string]RessourceCoolify `yaml:"ressources"`
}

// RessourceCoolify : une application ou un service Docker Compose de Coolify.
type RessourceCoolify struct {
	Serveur string `yaml:"serveur"` // clé de « serveurs » (paire COOLIFY_<NOM>_URL / _TOKEN)
	// Coolify : facultatif, nom de la paire COOLIFY_<NOM>_URL / _TOKEN de l'instance qui gère cette ressource, quand ce n'est pas celle
	// de « serveur » (ex. la stack project/keycloak est gérée par l'instance INFRA : « coolify: infra » dans son .coolify.yaml).
	Coolify   string   `yaml:"coolify"`
	UUID      string   `yaml:"uuid"`
	Type      string   `yaml:"type"` // application | service
	Variables []string `yaml:"variables"`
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
	if s.HCSiteURL != "" && !urlHTTPS(s.HCSiteURL) {
		add("healthchecks_site_url : URL http(s) sans identifiants attendue")
	}
	for alias, r := range s.Coolify {
		if !reNamespace.MatchString(alias) {
			add("coolify %q : alias invalide", alias)
		}
		if !reUUID.MatchString(r.UUID) {
			add("coolify %q : uuid mal formé", alias)
		}
		if r.Type != "application" && r.Type != "service" {
			add("coolify %q : type application ou service attendu", alias)
		}
		if r.Coolify != "" && !reCoolify.MatchString(r.Coolify) {
			add("coolify %q : nom de paire Coolify invalide %q (majuscules, ex. INFRA)", alias, r.Coolify)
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
