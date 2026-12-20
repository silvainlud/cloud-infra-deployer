// Commande deploy-gateway : proxy de déploiement filtré devant Coolify.
//
//	deploy-gateway serve            démarre le proxy (configuration par variables d'environnement)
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
		err = cmdServe()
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
	fmt.Fprintln(os.Stderr, "usage: deploy-gateway serve | valider <ressources.yaml> | sante | version")
}
