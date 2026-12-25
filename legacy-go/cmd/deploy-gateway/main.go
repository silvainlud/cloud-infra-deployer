// Commande deploy-gateway : proxy de déploiement filtré devant Coolify.
//
//	deploy-gateway serve [fichier]   démarre le proxy (variables d'environnement ; fichier = ressources.yaml, sinon DEPLOY_RESSOURCES_FILE)
//	deploy-gateway valider <yaml>   valide un fichier ressources.yaml (utilisé par la CI de cloud-infra)
//	deploy-gateway valider-sauvegardes <jobs.yaml> --depot <cloud-infra>   valide jobs.yaml contre le dépôt (--secrets, --generer)
//	deploy-gateway sync-sauvegardes <jobs.yaml> --depot <cloud-infra>   synchronise Databasus, Zerobyte et Healthchecks.io (simulation par défaut)
//	deploy-gateway valider-crons <crons.yaml> --racine <depot> [--ressource alias] [--plan plan.json]   valide crons.yaml d'un dépôt applicatif
//	deploy-gateway ecrire-crons <crons.yaml> --racine <depot> --reponse <reponse.json>   écrit les URL de ping dans les fichiers de destination
//	deploy-gateway diagnostic <alias> [fichier]   lecture seule de Coolify pour un alias (code HTTP, cause probable)
//	deploy-gateway sante            sonde /healthz en local (HEALTHCHECK du conteneur)
package main

import (
	"fmt"
	"os"
)

var version = "dev"

func main() {
	if len(os.Args) < 2 {
		usage()
		os.Exit(2)
	}
	var err error
	switch os.Args[1] {
	case "valider":
		err = cmdValider(os.Args[2:])
	case "valider-sauvegardes":
		err = cmdValiderSauvegardes(os.Args[2:])
	case "sync-sauvegardes":
		err = cmdSyncSauvegardes(os.Args[2:])
	case "valider-crons":
		err = cmdValiderCrons(os.Args[2:])
	case "ecrire-crons":
		err = cmdEcrireCrons(os.Args[2:])
	case "serve":
		err = cmdServe(os.Args[2:])
	case "diagnostic":
		err = cmdDiagnostic(os.Args[2:])
	case "diagnostic-sauvegardes":
		err = cmdDiagnosticSauvegardes(os.Args[2:])
	case "sante":
		err = cmdSante()
	case "version":
		fmt.Println(version)
	default:
		usage()
		os.Exit(2)
	}
	if err != nil {
		fmt.Fprintln(os.Stderr, "erreur:", err)
		os.Exit(1)
	}
}

func usage() {
	fmt.Fprintln(os.Stderr, "usage: deploy-gateway serve [ressources.yaml] | valider <ressources.yaml> | valider-sauvegardes <jobs.yaml> --depot <cloud-infra> | sync-sauvegardes <jobs.yaml> --depot <cloud-infra> | valider-crons <crons.yaml> --racine <depot> | ecrire-crons <crons.yaml> --racine <depot> --reponse <reponse.json> | diagnostic <alias> [ressources.yaml] | diagnostic-sauvegardes [ressources.yaml] | sante | version")
}
