// Commande traefik-writer : écrit la configuration dynamique de Traefik (image minimale du service éphémère).
//
//	traefik-writer appliquer        lit FICHIERS_B64 (base64 d'un JSON {"commit","fichiers":{nom:base64}}), sauvegarde puis écrit
//	traefik-writer restaurer <id>   remet l'état d'une entrée d'historique
//	traefik-writer lister           liste l'historique
//
// Variables : CIBLE (dossier surveillé), HISTORIQUE (hors CIBLE), HISTORIQUE_MAX (1 à 50, défaut 10).
// La dernière ligne de la sortie standard est un JSON de résultat ; code de sortie 0 si ok, 1 sinon.
package main

import (
	"bytes"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"os"
	"strconv"

	"github.com/silvainlud/cloud-infra-deployer/internal/writer"
)

var version = "dev"

func main() {
	os.Exit(run(os.Args[1:]))
}

func run(args []string) int {
	if len(args) < 1 {
		fmt.Fprintln(os.Stderr, "usage: traefik-writer appliquer | restaurer <id> | lister | version")
		return 2
	}
	if args[0] == "version" {
		fmt.Println(version)
		return 0
	}
	max := 10
	if v := os.Getenv("HISTORIQUE_MAX"); v != "" {
		n, err := strconv.Atoi(v)
		if err != nil {
			return fin(writer.Resultat{}, fmt.Errorf("HISTORIQUE_MAX invalide"))
		}
		max = n
	}
	cfg := &writer.Config{Cible: os.Getenv("CIBLE"), Historique: os.Getenv("HISTORIQUE"), HistoriqueMax: max}
	switch args[0] {
	case "appliquer":
		lot, err := lireLot(os.Getenv("FICHIERS_B64"))
		if err != nil {
			return fin(writer.Resultat{}, err)
		}
		res, err := cfg.Appliquer(lot)
		return fin(res, err)
	case "restaurer":
		if len(args) != 2 {
			return fin(writer.Resultat{}, fmt.Errorf("restaurer <id>"))
		}
		res, err := cfg.Restaurer(args[1])
		return fin(res, err)
	case "lister":
		ids, err := cfg.Lister()
		if err != nil {
			return fin(writer.Resultat{}, err)
		}
		b, _ := json.Marshal(map[string]any{"ok": true, "historique": ids})
		fmt.Println(string(b))
		return 0
	}
	fmt.Fprintln(os.Stderr, "commande inconnue")
	return 2
}

func lireLot(b64 string) (writer.Lot, error) {
	var l writer.Lot
	if b64 == "" {
		return l, fmt.Errorf("FICHIERS_B64 absent")
	}
	raw, err := base64.StdEncoding.DecodeString(b64)
	if err != nil {
		return l, fmt.Errorf("FICHIERS_B64 : %w", err)
	}
	dec := json.NewDecoder(bytesReader(raw))
	dec.DisallowUnknownFields()
	if err := dec.Decode(&l); err != nil {
		return l, fmt.Errorf("lot illisible : %w", err)
	}
	return l, nil
}

func fin(res writer.Resultat, err error) int {
	if err != nil {
		res.OK = false
		res.Erreur = err.Error()
	}
	b, _ := json.Marshal(res)
	fmt.Println(string(b))
	if res.OK {
		return 0
	}
	return 1
}

func bytesReader(b []byte) *bytes.Reader { return bytes.NewReader(b) }
