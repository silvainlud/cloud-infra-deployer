package main

import "testing"

func TestCheminRessources(t *testing.T) {
	t.Setenv("DEPLOY_RESSOURCES_FILE", "")
	if got := cheminRessources(nil); got != "/config/ressources.yaml" {
		t.Fatalf("défaut: %q", got)
	}
	t.Setenv("DEPLOY_RESSOURCES_FILE", "/env/r.yaml")
	if got := cheminRessources(nil); got != "/env/r.yaml" {
		t.Fatalf("variable: %q", got)
	}
	if got := cheminRessources([]string{"arg.yaml"}); got != "arg.yaml" {
		t.Fatalf("l'argument doit être prioritaire: %q", got)
	}
}

func TestServeRefuseTropDArguments(t *testing.T) {
	if err := cmdServe([]string{"a", "b"}); err == nil {
		t.Fatal("deux arguments doivent être refusés")
	}
}
