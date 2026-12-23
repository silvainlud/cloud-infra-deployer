package main

import (
	"context"
	"errors"
	"fmt"
	"io"
	"os"
	"sort"
	"strings"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/syncsauv"
)

// cmdDiagnostic : `deploy-gateway diagnostic <alias> [ressources.yaml]`. Lecture seule : aucune écriture, aucun
// déploiement, le jeton n'est jamais affiché. Nécessite COOLIFY_<NOM>_URL et COOLIFY_<NOM>_TOKEN (comme `serve`).
func cmdDiagnostic(args []string) error {
	if len(args) < 1 || len(args) > 2 {
		return errors.New("usage: deploy-gateway diagnostic <alias> [ressources.yaml]")
	}
	cfg, err := config.Charger(cheminRessources(args[1:]))
	if err != nil {
		return err
	}
	res, ok := cfg.Ressources[args[0]]
	if !ok {
		return fmt.Errorf("alias %q absent du fichier", args[0])
	}
	nom := cfg.Serveurs[res.Serveur].Coolify
	u, t := os.Getenv("COOLIFY_"+nom+"_URL"), os.Getenv("COOLIFY_"+nom+"_TOKEN")
	if u == "" || t == "" {
		return fmt.Errorf("COOLIFY_%s_URL et COOLIFY_%s_TOKEN sont obligatoires", nom, nom)
	}
	c := coolify.New(u, t)
	c.CheminEnv = getenv("DEPLOY_COOLIFY_ENVS_PATH", coolify.CheminEnvsDefaut)
	ctx, cancel := context.WithTimeout(context.Background(), 30*time.Second)
	defer cancel()
	if !diagnostiquer(ctx, os.Stdout, args[0], res, c) {
		return errors.New("diagnostic : problème détecté")
	}
	return nil
}

// verdict traduit une erreur Coolify en code HTTP lisible et cause probable.
func verdict(err error) string {
	var h *coolify.ErreurHTTP
	switch {
	case errors.As(err, &h):
		return fmt.Sprintf("HTTP %d%s", h.Code, h.Indice())
	case errors.Is(err, coolify.ErrIndisponible):
		return "injoignable ou erreur 5xx (" + err.Error() + "). Indice : vérifier COOLIFY_<NOM>_URL (http(s)://hôte:port ; un suffixe /api est toléré), réseau entre le proxy et Coolify"
	}
	return "erreur : " + err.Error()
}

// diagnostiquer écrit un rapport et retourne true si tout est en ordre.
func diagnostiquer(ctx context.Context, w io.Writer, alias string, res config.Ressource, c *coolify.Client) bool {
	ok := true
	fmt.Fprintf(w, "Ressource %s : serveur %s, uuid %s, variable %s\nCoolify : %s\n", alias, res.Serveur, res.UUID, res.Variable.Nom, c.Base)

	appPath := "/api/v1/applications/" + res.UUID
	envPath := strings.ReplaceAll(c.CheminEnv, "{uuid}", res.UUID)

	statut, err := c.Sante(ctx, res.UUID)
	appOK := err == nil
	if appOK {
		fmt.Fprintf(w, "1. GET %s : HTTP 200, statut %q\n", appPath, statut)
	} else {
		ok = false
		fmt.Fprintf(w, "1. GET %s : %s\n", appPath, verdict(err))
	}

	_, existe, err := c.GetEnv(ctx, res.UUID, res.Variable.Nom)
	switch {
	case err == nil && existe:
		fmt.Fprintf(w, "2. GET %s : HTTP 200, variable %s présente\n", envPath, res.Variable.Nom)
	case err == nil:
		fmt.Fprintf(w, "2. GET %s : HTTP 200, variable %s absente (elle sera créée au premier déploiement ; rollback impossible ce jour-là)\n", envPath, res.Variable.Nom)
	default:
		ok = false
		fmt.Fprintf(w, "2. GET %s : %s\n", envPath, verdict(err))
	}

	switch {
	case ok:
		fmt.Fprintln(w, "Conclusion : lecture OK. L'écriture (PATCH/POST sur la même route) et le déploiement ne sont pas testés (lecture seule).")
	case !appOK:
		fmt.Fprintln(w, "Conclusion : l'application n'est pas lisible : vérifier l'uuid dans deploy/ressources.yaml, l'URL et le jeton.")
	default:
		fmt.Fprintln(w, "Conclusion : l'application existe mais la route des variables échoue : adapter DEPLOY_COOLIFY_ENVS_PATH à cette version de Coolify.")
	}
	return ok
}

// lecteurDiag : ce dont le diagnostic des sauvegardes a besoin d'un client Coolify.
type lecteurDiag interface {
	LireVariable(ctx context.Context, typ, uuid, nom string) (string, bool, error)
}

// cmdDiagnosticSauvegardes : `deploy-gateway diagnostic-sauvegardes [ressources.yaml]`. Pour chaque ressource de
// sauvegardes.ressources, avec les variables COOLIFY_<NOM>_URL / _TOKEN locales : lecture seule, applications puis services,
// existence de chaque variable demandée, valeur masquée ou non. Aucune valeur n'est affichée, jamais le jeton.
func cmdDiagnosticSauvegardes(args []string) error {
	if len(args) > 1 {
		return errors.New("usage: deploy-gateway diagnostic-sauvegardes [ressources.yaml]")
	}
	cfg, err := config.Charger(cheminRessources(args))
	if err != nil {
		return err
	}
	if cfg.Sauvegardes == nil || len(cfg.Sauvegardes.Ressources) == 0 {
		return errors.New("aucune ressource dans sauvegardes.ressources")
	}
	clients := map[string]lecteurDiag{}
	hotes := map[string]string{}
	for alias, r := range cfg.Sauvegardes.Ressources {
		cle := syncsauv.CleClient(r)
		if _, ok := clients[cle]; ok {
			continue
		}
		nom := r.Equipe
		u, t := os.Getenv("COOLIFY_"+nom+"_URL"), os.Getenv("COOLIFY_"+nom+"_TOKEN")
		if u == "" || t == "" {
			fmt.Fprintf(os.Stdout, "⚠️ %s : COOLIFY_%s_URL / _TOKEN absents de l'environnement local : ressource %s ignorée\n", cle, nom, alias)
			continue
		}
		c := coolify.New(u, t)
		clients[cle], hotes[cle] = c, c.Hote()
	}
	ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
	defer cancel()
	if !diagnostiquerSauvegardes(ctx, os.Stdout, cfg.Sauvegardes.Ressources, clients, hotes) {
		return errors.New("diagnostic : problème détecté")
	}
	return nil
}

func diagnostiquerSauvegardes(ctx context.Context, w io.Writer, res map[string]config.RessourceCoolify, clients map[string]lecteurDiag, hotes map[string]string) bool {
	alias := make([]string, 0, len(res))
	for a := range res {
		alias = append(alias, a)
	}
	sort.Strings(alias)
	tout := true
	for _, a := range alias {
		r := res[a]
		cle := syncsauv.CleClient(r)
		c := clients[cle]
		if c == nil {
			tout = false
			continue
		}
		fmt.Fprintf(w, "Ressource %s : équipe %s (%s), uuid %s, type déclaré %s\n", a, r.Equipe, hotes[cle], r.UUID, r.Type)
		reponse := ""
		for _, typ := range []string{"application", "service"} {
			okType := true
			for _, nom := range r.Variables {
				var v string
				var existe bool
				var err error
				meta := ""
				if d, ok := c.(interface {
					LireVariableDetail(ctx context.Context, typ, uuid, nom string) (coolify.Variable, bool, error)
				}); ok {
					var det coolify.Variable
					det, existe, err = d.LireVariableDetail(ctx, typ, r.UUID, nom)
					v = det.Valeur
					nature := "littérale"
					if det.Reference && det.Source == "real_value" {
						nature = "référence partagée résolue par Coolify (real_value)"
					} else if det.Reference {
						if nv, portees, e := syncsauv.ResoudreReferences(ctx, c, r, det.Valeur); e != nil {
							nature = "référence NON résolue : " + e.Error()
						} else {
							nature = "référence partagée résolue (portée " + strings.Join(portees, ", ") + ")"
							v = nv
						}
					}
					meta = fmt.Sprintf(" (%s, source %s, longueur %d, caractères spéciaux : %s%s)", nature, det.Source, len([]rune(v)), map[bool]string{true: "oui", false: "non"}[syncsauv.CaracteresSpeciaux(v)],
						map[bool]string{true: ", guillemets englobants retirés", false: ""}[det.Entouree])
				} else {
					v, existe, err = c.LireVariable(ctx, typ, r.UUID, nom)
				}
				switch {
				case err != nil:
					okType = false
					fmt.Fprintf(w, "  %s : %s : %s\n", typ, nom, verdict(err))
				case !existe:
					fmt.Fprintf(w, "  ⚠️ %s : variable %s absente (la ressource existe sous ce type)\n", typ, nom)
					tout = false
					reponse = typ
				case syncsauv.ValeurMasquee(v):
					fmt.Fprintf(w, "  ⚠️ %s : variable %s présente mais valeur vide ou masquée (jeton sans read:sensitive ?)\n", typ, nom)
					tout = false
					reponse = typ
				case syncsauv.VariablePartagee(v):
					fmt.Fprintf(w, "  ⚠️ %s : variable %s : la valeur ressemble à une référence non résolue ({{...}} ou ${...})%s : à remplacer par la valeur réelle\n", typ, nom, meta)
					tout = false
					reponse = typ
				default:
					fmt.Fprintf(w, "  ✅ %s : variable %s lisible (valeur non affichée)%s\n", typ, nom, meta)
					reponse = typ
				}
			}
			if okType {
				break
			}
		}
		switch {
		case reponse == "":
			tout = false
			fmt.Fprintf(w, "  ❌ ni application ni service pour cet uuid dans l'équipe %s : mauvais jeton/équipe (champ equipe), uuid mal copié ou ressource de type database (non lisible)\n", r.Equipe)
		case reponse != r.Type:
			tout = false
			fmt.Fprintf(w, "  ⚠️ la ressource répond comme %s alors que le type déclaré est %s : corrigez type: dans .coolify.yaml et dans sauvegardes.ressources\n", reponse, r.Type)
		}
	}
	return tout
}
