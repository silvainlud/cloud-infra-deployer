package main

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"net/http"
	"os"
	"os/signal"
	"path/filepath"
	"strconv"
	"strings"
	"syscall"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/server"
	"github.com/silvainlud/cloud-infra-deployer/internal/synccrons"
	"github.com/silvainlud/cloud-infra-deployer/internal/syncsauv"
	"github.com/silvainlud/cloud-infra-deployer/internal/traefik"
)

func getenv(k, def string) string {
	if v := os.Getenv(k); v != "" {
		return v
	}
	return def
}

func getenvInt(k string, def int) (int, error) {
	v := os.Getenv(k)
	if v == "" {
		return def, nil
	}
	n, err := strconv.Atoi(v)
	if err != nil || n <= 0 {
		return 0, fmt.Errorf("%s: entier positif attendu", k)
	}
	return n, nil
}

// cheminRessources : l'argument de la ligne de commande est prioritaire sur DEPLOY_RESSOURCES_FILE.
func cheminRessources(args []string) string {
	if len(args) == 1 {
		return args[0]
	}
	return getenv("DEPLOY_RESSOURCES_FILE", "/config/ressources.yaml")
}

// Variables : DEPLOY_LISTEN, DEPLOY_RESSOURCES_FILE, DEPLOY_STATE_DIR, DEPLOY_OIDC_ISSUER, DEPLOY_OIDC_JWKS_URL,
// DEPLOY_OIDC_AUDIENCE, DEPLOY_OWNER_ID (obligatoire, liste d'ids séparés par des virgules), DEPLOY_COOLIFY_ENVS_PATH, DEPLOY_RATE_REPO, DEPLOY_RATE_RESSOURCE, DEPLOY_SANTE_GRACE (s, défaut 30),
// et COOLIFY_<NOM>_URL / COOLIFY_<NOM>_TOKEN pour chaque serveur déclaré dans ressources.yaml.
func cmdServe(args []string) error {
	if len(args) > 1 {
		return errors.New("usage: deploy-gateway serve [ressources.yaml]")
	}
	log := slog.New(slog.NewJSONHandler(os.Stdout, nil))
	fichier := cheminRessources(args)
	cfg, err := config.Charger(fichier)
	if err != nil {
		return fmt.Errorf("fichier d'autorisation invalide ou absent (refus de démarrer): %w", err)
	}
	owners, err := proprietaires(os.Getenv("DEPLOY_OWNER_ID"), os.Getenv("DEPLOY_OWNER_IDS"))
	if err != nil {
		return fmt.Errorf("%w (en local : make dev-gateway puis make run)", err)
	}
	issuer := getenv("DEPLOY_OIDC_ISSUER", oidc.Issuer)
	jwksURL := getenv("DEPLOY_OIDC_JWKS_URL", strings.TrimRight(issuer, "/")+"/.well-known/jwks")
	jwks := oidc.NewJWKS(jwksURL, nil)
	ver := &oidc.Verifier{Issuer: issuer, Audience: getenv("DEPLOY_OIDC_AUDIENCE", "deploy-gateway"), OwnerIDs: owners, Keys: jwks}
	log.Info("configuration OIDC", "emetteur", ver.Issuer, "audience", ver.Audience, "repository_owner_ids_acceptes", strings.Join(owners, ","), "jwks", jwksURL)
	clients := map[string]server.Coolify{}
	lecteurs := map[string]syncsauv.LecteurCoolify{}
	for nom, s := range cfg.Serveurs {
		if !cfg.ServeurUtilise(nom) {
			continue // un serveur déclaré mais sans ressource n'exige pas de jeton
		}
		u, t := os.Getenv("COOLIFY_"+s.Coolify+"_URL"), os.Getenv("COOLIFY_"+s.Coolify+"_TOKEN")
		if u == "" || t == "" {
			return fmt.Errorf("COOLIFY_%s_URL et COOLIFY_%s_TOKEN sont obligatoires (serveur %s)", s.Coolify, s.Coolify, nom)
		}
		c := coolify.New(u, t)
		c.CheminEnv = getenv("DEPLOY_COOLIFY_ENVS_PATH", coolify.CheminEnvsDefaut)
		clients[nom] = c
		lecteurs[nom] = c
	}
	eq, err := lecteursEquipes(cfg, os.Getenv)
	if err != nil {
		return err
	}
	for k, c := range eq {
		lecteurs[k] = c
		log.Info("équipe Coolify disponible pour la lecture des variables de sauvegardes", "equipe", k, "hote", c.Hote())
	}
	rd, err := getenvInt("DEPLOY_RATE_REPO", 20)
	if err != nil {
		return err
	}
	rr, err := getenvInt("DEPLOY_RATE_RESSOURCE", 10)
	if err != nil {
		return err
	}
	gi, err := getenvInt("DEPLOY_SANTE_GRACE", 30)
	if err != nil {
		return err
	}
	etat := ""
	if d := os.Getenv("DEPLOY_STATE_DIR"); d != "" {
		etat = filepath.Join(d, "etat.json")
	}
	gestionnaire, err := gestionnaireTraefik(log)
	if err != nil {
		return err
	}
	var sauv *syncsauv.Manager
	if cfg.Sauvegardes != nil {
		// Secrets (DATABASUS_EMAIL, DATABASUS_PASSWORD, HC_API_KEY_<NS>, S3_<STOCKAGE>_ACCESS_KEY / _SECRET_KEY,
		// DBADMIN_<JOB>_USER / _PASSWORD) : variables d'environnement de la gateway, vérifiées à chaque demande.
		sauv = &syncsauv.Manager{Cfg: cfg.Sauvegardes, Log: log, Coolify: lecteurs}
		log.Info("synchronisation des sauvegardes activée", "namespaces", len(cfg.Sauvegardes.Namespaces), "databasus", cfg.Sauvegardes.DatabasusURL)
	}
	var crs *synccrons.Manager
	if n := ressourcesAvecCrons(cfg); n > 0 {
		// Clé d'API du projet Healthchecks : HC_API_KEY_<NAMESPACE> (celle des sauvegardes), vérifiée à chaque demande.
		crs = &synccrons.Manager{Cfg: cfg, Log: log}
		log.Info("synchronisation des crons Healthchecks activée", "ressources", n)
	}
	srv, err := server.New(server.Options{Version: version, Cfg: cfg, Auth: ver, Coolify: clients, Etat: etat, Log: log, LimiteDepot: rd, LimiteRessource: rr, DelaiInconnu: time.Duration(gi) * time.Second, Traefik: gestionnaire, Sauvegardes: sauv, Crons: crs})
	if err != nil {
		return err
	}
	hs := &http.Server{Addr: getenv("DEPLOY_LISTEN", ":8080"), Handler: srv,
		ReadHeaderTimeout: 5 * time.Second, ReadTimeout: 10 * time.Second, WriteTimeout: 60 * time.Second, IdleTimeout: 60 * time.Second,
		MaxHeaderBytes: 16 << 10}
	log.Info("démarrage", "version", version, "ressources", len(cfg.Ressources), "ressources_sha256", cfg.SHA256, "ecoute", hs.Addr)

	ctx, stop := signal.NotifyContext(context.Background(), syscall.SIGINT, syscall.SIGTERM)
	defer stop()
	go sondeJWKS(ctx, jwks, log)
	go sondeRessources(ctx, cfg, clients, log)
	errc := make(chan error, 1)
	go func() { errc <- hs.ListenAndServe() }()
	select {
	case err := <-errc:
		return err
	case <-ctx.Done():
		sctx, cancel := context.WithTimeout(context.Background(), 10*time.Second)
		defer cancel()
		return hs.Shutdown(sctx)
	}
}

// cmdSante interroge /healthz en local (HEALTHCHECK du conteneur, l'image n'ayant ni shell ni curl).
func cmdSante() error {
	addr := getenv("DEPLOY_LISTEN", ":8080")
	_, port, err := net.SplitHostPort(addr)
	if err != nil {
		return err
	}
	c := http.Client{Timeout: 4 * time.Second}
	resp, err := c.Get("http://127.0.0.1:" + port + "/healthz")
	if err != nil {
		return err
	}
	defer resp.Body.Close()
	if resp.StatusCode != 200 {
		return fmt.Errorf("healthz: HTTP %d", resp.StatusCode)
	}
	return nil
}

// sondeJWKS vérifie au démarrage que le conteneur joint le JWKS de l'émetteur (réseau, DNS, certificats CA de l'image).
// Informatif : un échec est journalisé en avertissement avec l'erreur réseau, sans bloquer le démarrage.
func sondeJWKS(ctx context.Context, j *oidc.JWKS, log *slog.Logger) {
	cctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	n, err := j.Sonder(cctx)
	if err != nil {
		log.Warn("sonde au démarrage : JWKS injoignable, aucun jeton ne pourra être vérifié", "erreur", err.Error())
		return
	}
	log.Info("sonde au démarrage : JWKS joint", "cles", n)
}

// proprietaires fusionne DEPLOY_OWNER_ID et DEPLOY_OWNER_IDS (liste séparée par des virgules), sans doublon.
// Au moins un identifiant numérique est obligatoire : jamais d'ouverture par défaut.
func proprietaires(un, liste string) ([]string, error) {
	var out []string
	vus := map[string]bool{}
	for _, brut := range append([]string{un}, strings.Split(liste, ",")...) {
		id := strings.TrimSpace(brut)
		if id == "" || vus[id] {
			continue
		}
		if _, err := strconv.ParseUint(id, 10, 64); err != nil {
			return nil, fmt.Errorf("propriétaire %q invalide : un identifiant GitHub numérique est attendu (DEPLOY_OWNER_ID / DEPLOY_OWNER_IDS)", id)
		}
		vus[id] = true
		out = append(out, id)
	}
	if len(out) == 0 {
		return nil, errors.New("DEPLOY_OWNER_ID ou DEPLOY_OWNER_IDS est obligatoire (identifiants GitHub numériques)")
	}
	return out, nil
}

// gestionnaireTraefik active la synchronisation Traefik si DEPLOY_TRAEFIK_FILE est défini.
// DEPLOY_TRAEFIK_COOLIFY désigne la paire COOLIFY_<NOM>_URL / COOLIFY_<NOM>_TOKEN (jeton de l'équipe qui porte les deux serveurs).
func gestionnaireTraefik(log *slog.Logger) (*traefik.Manager, error) {
	fichier := os.Getenv("DEPLOY_TRAEFIK_FILE")
	if fichier == "" {
		return nil, nil
	}
	cfg, err := traefik.Charger(fichier)
	if err != nil {
		return nil, fmt.Errorf("traefik.yaml invalide (refus de démarrer): %w", err)
	}
	nom := os.Getenv("DEPLOY_TRAEFIK_COOLIFY")
	if nom == "" {
		return nil, errors.New("DEPLOY_TRAEFIK_COOLIFY est obligatoire avec DEPLOY_TRAEFIK_FILE")
	}
	u, t := os.Getenv("COOLIFY_"+nom+"_URL"), os.Getenv("COOLIFY_"+nom+"_TOKEN")
	if u == "" || t == "" {
		return nil, fmt.Errorf("COOLIFY_%s_URL et COOLIFY_%s_TOKEN sont obligatoires (synchronisation Traefik)", nom, nom)
	}
	etat := ""
	if d := os.Getenv("DEPLOY_STATE_DIR"); d != "" {
		etat = d
	}
	m := traefik.NewManager(cfg, coolify.New(u, t), etat, log)
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	if err := m.Recuperer(ctx); err != nil {
		log.Warn("balayage des services Traefik orphelins impossible", "erreur", err.Error())
	}
	log.Info("synchronisation Traefik activée", "cibles", len(cfg.Cibles), "historique", cfg.Historique)
	return m, nil
}

// lecteursEquipes : un client Coolify par équipe désignée dans sauvegardes.ressources (INFRA, PROJECT). Clé = nom de l'équipe,
// exactement syncsauv.CleClient (régression : la clé « coolify:INFRA » ne correspondait pas et donnait « pas de client Coolify »).
func lecteursEquipes(cfg *config.Config, env func(string) string) (map[string]*coolify.Client, error) {
	res := map[string]*coolify.Client{}
	for _, nom := range cfg.PairesSauvegardes() {
		u, t := env("COOLIFY_"+nom+"_URL"), env("COOLIFY_"+nom+"_TOKEN")
		if u == "" || t == "" {
			return nil, fmt.Errorf("COOLIFY_%s_URL et COOLIFY_%s_TOKEN sont obligatoires (sauvegardes.ressources, champ equipe)", nom, nom)
		}
		c := coolify.New(u, t)
		c.CheminEnv = getenv("DEPLOY_COOLIFY_ENVS_PATH", coolify.CheminEnvsDefaut)
		res[nom] = c
	}
	return res, nil
}

// ressourcesAvecCrons : nombre de ressources dotées d'un bloc crons (avec la section sauvegardes qui porte les URL de Healthchecks).
func ressourcesAvecCrons(cfg *config.Config) int {
	n := 0
	if cfg.Sauvegardes != nil {
		for _, r := range cfg.Ressources {
			if r.Crons != nil {
				n++
			}
		}
	}
	return n
}
