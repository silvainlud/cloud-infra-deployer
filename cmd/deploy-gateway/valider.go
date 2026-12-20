package main

import (
	"errors"
	"fmt"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
)

func cmdValider(args []string) error {
	if len(args) != 1 {
		return errors.New("usage: deploy-gateway valider <ressources.yaml>")
	}
	c, err := config.Charger(args[0])
	if err != nil {
		return err
	}
	fmt.Printf("OK: %d ressource(s), sha256=%s\n", len(c.Ressources), c.SHA256)
	return nil
}
