package main

import (
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/syncsauv"
)

// La gateway doit trouver, pour chaque ressource de la liste blanche, le client enregistré sous le nom de son équipe.
func TestLecteursEquipesCorrespondentACleClient(t *testing.T) {
	cfg := &config.Config{Sauvegardes: &config.Sauvegardes{Ressources: map[string]config.RessourceCoolify{
		"a": {Equipe: "INFRA", UUID: "u-aaaaaa", Type: "application", Variables: []string{"X"}},
		"b": {Equipe: "PROJECT", UUID: "u-bbbbbb", Type: "application", Variables: []string{"X"}},
	}}}
	env := func(k string) string {
		if strings.HasPrefix(k, "COOLIFY_") {
			return "https://x.test"
		}
		return ""
	}
	l, err := lecteursEquipes(cfg, env)
	if err != nil {
		t.Fatal(err)
	}
	for nom, r := range cfg.Sauvegardes.Ressources {
		if _, ok := l[syncsauv.CleClient(r)]; !ok {
			t.Errorf("ressource %s : pas de client sous la clé %q (clés : %v)", nom, syncsauv.CleClient(r), l)
		}
	}
	if _, err := lecteursEquipes(cfg, func(string) string { return "" }); err == nil {
		t.Error("jeton absent accepté")
	}
}

// Cas réel de production : ressources.yaml de cloud-infra (copie dans testdata), aucun serveur « data2 », seules COOLIFY_INFRA_* et
// COOLIFY_PROJECT_* existent. Chaque ressource de sauvegarde doit trouver son client ; « infra » en minuscules est accepté.
func TestEquipesRessourcesReellesEtCasse(t *testing.T) {
	cfg, err := config.Charger("testdata/ressources-reel.yaml")
	if err != nil {
		t.Fatal(err)
	}
	env := func(k string) string {
		switch k {
		case "COOLIFY_INFRA_URL", "COOLIFY_INFRA_TOKEN", "COOLIFY_PROJECT_URL", "COOLIFY_PROJECT_TOKEN":
			return "https://" + strings.ToLower(k) + ".test"
		}
		return ""
	}
	l, err := lecteursEquipes(cfg, env)
	if err != nil {
		t.Fatal(err)
	}
	for nom, r := range cfg.Sauvegardes.Ressources {
		if _, ok := l[syncsauv.CleClient(r)]; !ok {
			t.Errorf("ressource %s (équipe %q) : aucun client", nom, r.Equipe)
		}
	}
	if len(l) != 2 {
		t.Errorf("deux équipes attendues : %v", l)
	}
	y := "equipe: infra"
	if n := config.NormaliserEquipe("infra"); n != "INFRA" || config.NormaliserEquipe("projet") != "PROJECT" || y == "" {
		t.Errorf("casse : %s", n)
	}
}
