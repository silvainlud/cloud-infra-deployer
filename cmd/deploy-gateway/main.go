// Commande deploy-gateway : proxy de déploiement filtré devant Coolify.
//
//	deploy-gateway serve [fichier]   démarre le proxy (variables d'environnement ; fichier = ressources.yaml, sinon DEPLOY_RESSOURCES_FILE)
//	deploy-gateway valider <yaml>   valide un fichier ressources.yaml (utilisé par la CI de cloud-infra)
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
	case "serve":
		err = cmdServe(os.Args[2:])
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
	fmt.Fprintln(os.Stderr, "usage: deploy-gateway serve [ressources.yaml] | valider <ressources.yaml> | sante | version")
}
