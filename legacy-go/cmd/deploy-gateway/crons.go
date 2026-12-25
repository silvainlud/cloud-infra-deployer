package main

import (
	"encoding/json"
	"errors"
	"flag"
	"fmt"
	"os"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
	"github.com/silvainlud/cloud-infra-deployer/internal/editeur"
)

// chargerCrons lit crons.yaml (chemin relatif à la racine, confiné : pas de « .. », pas de lien sortant).
func chargerCrons(racine, fichier string) (*crons.Fichier, error) {
	chemin, err := crons.Confiner(racine, fichier)
	if err != nil {
		return nil, fmt.Errorf("%s : %w", fichier, err)
	}
	f, err := crons.Charger(chemin)
	if err != nil {
		return nil, fmt.Errorf("%s : %w", fichier, err)
	}
	return f, nil
}

// cmdValiderCrons : valider-crons <crons.yaml> [--racine dir] [--ressource alias] [--maximum n] [--plan plan.json]
// Valide crons.yaml (schéma strict, fuseaux, chemins, fichiers de destination existants) et écrit le plan résolu, sans secret.
// Utilisée aussi par la CI du dépôt applicatif (aucun secret, aucune écriture).
func cmdValiderCrons(args []string) error {
	fs := flag.NewFlagSet("valider-crons", flag.ContinueOnError)
	racine := fs.String("racine", ".", "racine du dépôt applicatif (les chemins du fichier y sont relatifs)")
	ressource := fs.String("ressource", "", "alias de ressources.yaml attendu (facultatif)")
	maximum := fs.Int("maximum", 0, "nombre maximal de crons (0 = plafond absolu)")
	planOut := fs.String("plan", "", "écrit le plan résolu (JSON, sans secret) dans ce fichier")
	pos, err := parserArgs(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 {
		return errors.New("usage: deploy-gateway valider-crons <crons.yaml> [--racine dir] [--ressource alias] [--maximum n] [--plan plan.json]")
	}
	f, err := chargerCrons(*racine, pos[0])
	if err != nil {
		return err
	}
	r := crons.Valider(f, crons.Options{Racine: *racine, Ressource: *ressource, Maximum: *maximum})
	for _, d := range r.Diagnostics {
		fmt.Println("  " + d.String())
	}
	if !r.OK() {
		return fmt.Errorf("%d erreur(s) de validation", len(r.Erreurs()))
	}
	if *planOut != "" {
		b, _ := json.MarshalIndent(r.Plan, "", "  ")
		if err := os.WriteFile(*planOut, append(b, '\n'), 0o600); err != nil {
			return err
		}
	}
	fmt.Printf("OK: %d cron(s), %d destination(s), ressource %s, plan sha256=%s\n", len(r.Plan.Crons), len(f.Destinations), r.Plan.Ressource, r.Plan.SHA256)
	return nil
}

// reponseCrons : ce que l'action garde de la réponse de la gateway (GET /v1/crons/syncs/{id}) ; elle contient les URL de ping.
type reponseCrons struct {
	Etat    string `json:"etat"`
	DryRun  bool   `json:"dry_run"`
	Rapport struct {
		Elements []struct {
			Type    string `json:"type"`
			Cle     string `json:"cle"`
			Etat    string `json:"etat"`
			URLPing string `json:"url_ping"`
		} `json:"elements"`
	} `json:"rapport"`
}

// sortieEcriture : résultat écrit pour l'action. Aucune valeur écrite n'y figure.
type sortieEcriture struct {
	Modifie  bool     `json:"modifie"`  // au moins un fichier a changé dans le workspace
	Fichiers []string `json:"fichiers"` // fichiers de destination alimentés (modifiés ou non)
	Modifies []string `json:"modifies"` // fichiers réellement modifiés
}

// cmdEcrireCrons : ecrire-crons <crons.yaml> --reponse reponse.json [--racine dir] [--sortie sortie.json]
// Écrit les URL (ou UUID) de ping de la réponse de la gateway dans les fichiers de destination de crons.yaml. Les valeurs ne sont
// jamais affichées.
func cmdEcrireCrons(args []string) error {
	fs := flag.NewFlagSet("ecrire-crons", flag.ContinueOnError)
	racine := fs.String("racine", ".", "racine du dépôt applicatif")
	reponse := fs.String("reponse", "", "réponse JSON de la gateway (GET /v1/crons/syncs/<id>, avec les URL de ping)")
	sortie := fs.String("sortie", "", "écrit le résultat (modifie, fichiers) en JSON dans ce fichier")
	pos, err := parserArgs(fs, args)
	if err != nil {
		return err
	}
	if len(pos) != 1 || *reponse == "" {
		return errors.New("usage: deploy-gateway ecrire-crons <crons.yaml> --reponse reponse.json [--racine dir] [--sortie sortie.json]")
	}
	f, err := chargerCrons(*racine, pos[0])
	if err != nil {
		return err
	}
	if r := crons.Valider(f, crons.Options{Racine: *racine}); !r.OK() {
		return fmt.Errorf("crons.yaml invalide (%d erreur(s)) : relancez valider-crons", len(r.Erreurs()))
	}
	b, err := os.ReadFile(*reponse)
	if err != nil {
		return err
	}
	var rep reponseCrons
	if err := json.Unmarshal(b, &rep); err != nil {
		return errors.New("réponse de la gateway illisible")
	}
	if rep.Etat != "reussi" || rep.DryRun {
		return fmt.Errorf("aucune écriture : la synchronisation n'est pas une application réussie (état %q, simulation : %v)", rep.Etat, rep.DryRun)
	}
	urls := map[string]string{}
	for _, e := range rep.Rapport.Elements {
		if e.Type == "cron" && e.Etat != "echec" && e.URLPing != "" {
			if _, ok := f.Crons[e.Cle]; ok {
				urls[e.Cle] = e.URLPing
			}
		}
	}
	for cle, c := range f.Crons {
		if len(c.Chemins) > 0 && urls[cle] == "" {
			return fmt.Errorf("la gateway n'a pas renvoyé d'URL de ping pour le cron %q", cle)
		}
	}
	res := sortieEcriture{Fichiers: []string{}, Modifies: []string{}}
	for _, c := range crons.Cibles(f, urls) {
		m, err := editeur.Ecrire(*racine, c.Fichier, c.Format, c.Ecritures)
		if err != nil {
			return fmt.Errorf("destination %s : %w", c.ID, err)
		}
		res.Fichiers = append(res.Fichiers, c.Fichier)
		etat := "⏭️ inchangé"
		if m {
			res.Modifie = true
			res.Modifies = append(res.Modifies, c.Fichier)
			etat = "✅ écrit"
		}
		fmt.Printf("%s : %s (%s, %d valeur(s))\n", etat, c.Fichier, c.Format, len(c.Ecritures))
	}
	if len(res.Fichiers) == 0 {
		fmt.Println("aucune destination à alimenter")
	}
	if *sortie != "" {
		j, _ := json.Marshal(res)
		if err := os.WriteFile(*sortie, append(j, '\n'), 0o600); err != nil {
			return err
		}
	}
	return nil
}
