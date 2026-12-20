package main

import (
	"bytes"
	"context"
	"log/slog"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakecoolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/server"
)

func TestSondeRessources(t *testing.T) {
	f := fakecoolify.New("tok")
	defer f.Close()
	f.FixerSante("bonuuid12345", "running:healthy")
	cfg, err := config.Parse([]byte(`
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  bonne-app:
    serveur: project
    uuid: "bonuuid12345"
    depots: [a/b]
    environnements: [production]
    variable: { nom: T, valeur: '^[0-9]+$' }
  app-fausse:
    serveur: project
    uuid: "xxxxxxxxxxxxxxxxxxxxxxxx"
    depots: [a/c]
    environnements: [production]
    variable: { nom: T, valeur: '^[0-9]+$' }
`))
	if err != nil {
		t.Fatal(err)
	}
	// le faux Coolify répond 404 aux uuid inconnus : on le simule par un jeton refusé pour l'un d'eux
	var buf bytes.Buffer
	ko := sondeRessources(context.Background(), cfg, map[string]server.Coolify{"project": coolify.New(f.URL+"/inexistant", "tok")}, slog.New(slog.NewJSONHandler(&buf, nil)))
	if len(ko) != 2 || !strings.Contains(buf.String(), `"alias":"app-fausse"`) || strings.Contains(buf.String(), "tok") {
		t.Fatalf("ko=%v log=%s", ko, buf.String())
	}
	buf.Reset()
	ko = sondeRessources(context.Background(), cfg, map[string]server.Coolify{"project": coolify.New(f.URL, "tok")}, slog.New(slog.NewJSONHandler(&buf, nil)))
	// le faux renvoie 200 pour toute application : seul le cas « réseau/404 » est testé ici
	if len(ko) != 0 {
		t.Fatalf("ko=%v", ko)
	}
}
