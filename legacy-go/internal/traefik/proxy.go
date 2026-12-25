package traefik

import (
	"bytes"
	"errors"
	"fmt"
	"regexp"
	"strings"

	"gopkg.in/yaml.v3"
)

// Proxy décrit le volet « compose du proxy Coolify » (spécification §12).
type Proxy struct {
	Workflows         []string              `yaml:"workflows"`
	Environnements    []string              `yaml:"environnements"`
	Ordre             []string              `yaml:"ordre"` // cibles dans l'ordre d'application (canari en premier)
	Cibles            map[string]ProxyCible `yaml:"cibles"`
	DelaiSecondes     int                   `yaml:"delai"`     // attente maximale du retour à « running » après redémarrage
	StabiliteSecondes int                   `yaml:"stabilite"` // durée pendant laquelle « running » doit se maintenir
}

// ProxyCible : exceptions propres à un serveur.
type ProxyCible struct {
	// BindsHote : sources hôte supplémentaires autorisées (lecture seule), en plus du socket Docker et de /data/coolify/proxy.
	BindsHote []string `yaml:"binds_hote"`
	// Ports autorisés en plus de 80, 443 et 443/udp (ex. « 8080:8080 » sur project).
	Ports []string `yaml:"ports"`
}

var (
	reImageTraefik = regexp.MustCompile(`^traefik:v3\.[0-9]+(\.[0-9]+)?$`)
	reSecret       = regexp.MustCompile(`(?i)(token|secret|passw|apikey|api_key|private|credential)`)
	portsBase      = []string{"80:80", "443:443", "443:443/udp"}
)

const (
	socketDocker = "/var/run/docker.sock:/var/run/docker.sock:ro"
	montageProxy = "/data/coolify/proxy:/traefik"
)

// ValiderProxy contrôle un compose de proxy pour une cible. Le texte exact est ensuite envoyé tel quel à Coolify.
func (p *Proxy) ValiderProxy(cible, compose string) error {
	pc, ok := p.Cibles[cible]
	if !ok {
		return fmt.Errorf("cible de proxy inconnue : %s", cible)
	}
	var doc struct {
		Name     string `yaml:"name"`
		Networks map[string]struct {
			External bool `yaml:"external"`
		} `yaml:"networks"`
		Services map[string]struct {
			ContainerName string   `yaml:"container_name"`
			Image         string   `yaml:"image"`
			Restart       string   `yaml:"restart"`
			Networks      []string `yaml:"networks"`
			Ports         []string `yaml:"ports"`
			Volumes       []string `yaml:"volumes"`
			Command       []string `yaml:"command"`
			Labels        []string `yaml:"labels"`
			ExtraHosts    []string `yaml:"extra_hosts"`
		} `yaml:"services"`
	}
	dec := yaml.NewDecoder(bytes.NewReader([]byte(compose)))
	dec.KnownFields(false)
	if err := dec.Decode(&doc); err != nil {
		return fmt.Errorf("compose invalide : %w", err)
	}
	// clés interdites au premier niveau d'un service, repérées sur le texte structuré
	var brut map[string]any
	_ = yaml.Unmarshal([]byte(compose), &brut)
	if svcs, ok := brut["services"].(map[string]any); ok {
		for nom, v := range svcs {
			if m, ok := v.(map[string]any); ok {
				for _, interdit := range []string{"privileged", "cap_add", "pid", "network_mode", "devices", "security_opt", "user", "environment", "env_file", "build", "secrets", "configs"} {
					if _, present := m[interdit]; present {
						return fmt.Errorf("service %s : clé %q interdite", nom, interdit)
					}
				}
			}
		}
	}
	if doc.Name != "coolify-proxy" {
		return errors.New("name: coolify-proxy attendu")
	}
	if n, ok := doc.Networks["coolify"]; !ok || !n.External {
		return errors.New("réseau externe « coolify » attendu")
	}
	if len(doc.Services) != 1 {
		return errors.New("un seul service « traefik » attendu")
	}
	s, ok := doc.Services["traefik"]
	if !ok {
		return errors.New("service « traefik » absent")
	}
	if s.ContainerName != "coolify-proxy" {
		return errors.New("container_name: coolify-proxy attendu")
	}
	if !reImageTraefik.MatchString(s.Image) {
		return fmt.Errorf("image %q : traefik:v3.<mineur> exact attendu (pas de latest)", s.Image)
	}
	if len(s.Networks) != 1 || s.Networks[0] != "coolify" {
		return errors.New("le service doit être sur le seul réseau coolify")
	}
	autorises := map[string]bool{}
	for _, x := range append(append([]string{}, portsBase...), pc.Ports...) {
		autorises[x] = true
	}
	for _, port := range s.Ports {
		if !autorises[port] {
			return fmt.Errorf("port %q non autorisé pour la cible %s", port, cible)
		}
	}
	vus := map[string]bool{}
	hotes := map[string]bool{}
	for _, h := range pc.BindsHote {
		hotes[h] = true
	}
	for _, v := range s.Volumes {
		norm := strings.Replace(v, "/data/coolify/proxy/:", "/data/coolify/proxy:", 1)
		switch {
		case v == socketDocker:
			vus["socket"] = true
		case norm == montageProxy:
			vus["proxy"] = true
		default:
			parts := strings.Split(v, ":")
			if len(parts) != 3 || parts[2] != "ro" || !hotes[parts[0]] {
				return fmt.Errorf("volume %q non autorisé pour la cible %s (lecture seule et source déclarée dans binds_hote)", v, cible)
			}
		}
	}
	if !vus["socket"] || !vus["proxy"] {
		return errors.New("volumes obligatoires : le socket Docker en lecture seule et /data/coolify/proxy:/traefik")
	}
	cmd := strings.Join(s.Command, "\n")
	for _, requis := range []string{
		"--providers.file.directory=/traefik/dynamic/", "--providers.file.watch=true",
		"--entrypoints.http.address=:80", "--entrypoints.https.address=:443",
		"--certificatesresolvers.letsencrypt.acme.storage=/traefik/acme.json", "--api.insecure=false", "--ping=true"} {
		if !strings.Contains(cmd, requis) {
			return fmt.Errorf("option obligatoire absente : %s", requis)
		}
	}
	for _, option := range s.Command {
		if strings.Contains(option, "api.insecure=true") {
			return errors.New("option interdite : " + option)
		}
	}
	for _, l := range s.Labels {
		if strings.HasPrefix(l, "traefik.") && l != "traefik.enable=false" {
			return fmt.Errorf("label %q refusé (le proxy ne se publie pas lui-même)", l)
		}
	}
	for _, l := range []string{"coolify.managed=true", "coolify.proxy=true"} {
		if !contient(s.Labels, l) {
			return fmt.Errorf("label obligatoire absent : %s", l)
		}
	}
	if reSecret.MatchString(compose) {
		return errors.New("motif de secret détecté (jeton, mot de passe…) : à fournir par variable Coolify, jamais dans le compose")
	}
	return nil
}

// ordreProxy renvoie les cibles demandées dans l'ordre de la configuration (canari d'abord).
func (p *Proxy) ordreProxy(demandees []string) []string {
	var out []string
	for _, n := range p.Ordre {
		if contient(demandees, n) {
			out = append(out, n)
		}
	}
	return out
}

func (p *Proxy) valider(cibles map[string]Cible) error {
	var e []string
	if len(p.Workflows) == 0 || len(p.Environnements) == 0 {
		e = append(e, "proxy : workflows et environnements obligatoires")
	}
	if len(p.Ordre) == 0 {
		e = append(e, "proxy.ordre obligatoire")
	}
	for _, n := range p.Ordre {
		if _, ok := cibles[n]; !ok {
			e = append(e, "proxy.ordre : cible inconnue "+n)
		}
		if _, ok := p.Cibles[n]; !ok {
			e = append(e, "proxy.cibles : "+n+" absente")
		}
	}
	for n, c := range p.Cibles {
		if !contient(p.Ordre, n) {
			e = append(e, "proxy.cibles : "+n+" absente de l'ordre")
		}
		for _, h := range c.BindsHote {
			if !strings.HasPrefix(h, "/") || strings.Contains(h, "..") || strings.HasPrefix(h, "/var/run") || strings.HasPrefix(h, "/etc") {
				e = append(e, "proxy.cibles."+n+" : source hôte refusée "+h)
			}
		}
	}
	if p.DelaiSecondes == 0 {
		p.DelaiSecondes = 120
	}
	if p.StabiliteSecondes == 0 {
		p.StabiliteSecondes = 15
	}
	if p.DelaiSecondes < 30 || p.DelaiSecondes > 600 || p.StabiliteSecondes < 5 || p.StabiliteSecondes > 120 {
		e = append(e, "proxy : delai 30 à 600, stabilite 5 à 120")
	}
	if len(e) > 0 {
		return errors.New(strings.Join(e, " ; "))
	}
	return nil
}
