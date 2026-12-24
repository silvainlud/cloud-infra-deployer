package config

import (
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
)

const sauv = base + `
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [silvain-eu-cloud-provider, multimedia]
  databasus_url: https://databasus.example.test
  healthchecks_url: https://ping.example.test
  healthchecks_ping_url: https://ping.example.test/ping
`

func TestSauvegardesValideEtAutorise(t *testing.T) {
	c, err := Parse([]byte(sauv))
	if err != nil {
		t.Fatal(err)
	}
	bon := &oidc.Claims{Repository: "silvainlud/cloud-infra", Ref: "refs/heads/main", Environment: "infra-sauvegardes",
		JobWorkflowRef: "silvainlud/cloud-infra/.github/workflows/sauvegardes.yml@refs/heads/main"}
	if raison, err := c.Sauvegardes.Autoriser(bon); err != nil {
		t.Fatalf("%v %s", err, raison)
	}
	for nom, modif := range map[string]func(c oidc.Claims) oidc.Claims{
		"dépôt":         func(c oidc.Claims) oidc.Claims { c.Repository = "autre/depot"; return c },
		"ref":           func(c oidc.Claims) oidc.Claims { c.Ref = "refs/heads/dev"; return c },
		"environnement": func(c oidc.Claims) oidc.Claims { c.Environment = "production"; return c },
		"workflow": func(c oidc.Claims) oidc.Claims {
			c.JobWorkflowRef = "silvainlud/cloud-infra/.github/workflows/autre.yml@refs/heads/main"
			return c
		},
		"workflow d'un autre dépôt": func(c oidc.Claims) oidc.Claims {
			c.JobWorkflowRef = "autre/depot/.github/workflows/sauvegardes.yml@refs/heads/main"
			return c
		},
	} {
		m := modif(*bon)
		if _, err := c.Sauvegardes.Autoriser(&m); err == nil {
			t.Errorf("%s : doit être refusé", nom)
		}
	}
	if _, err := c.Sauvegardes.Autoriser(nil); err == nil {
		t.Error("claims absents")
	}
	if !c.Sauvegardes.NamespaceAutorise("multimedia") || c.Sauvegardes.NamespaceAutorise("riftbound") {
		t.Error("liste blanche des namespaces")
	}
	if c.Sauvegardes.DelaiMinutes != 20 {
		t.Errorf("délai par défaut : %d", c.Sauvegardes.DelaiMinutes)
	}
}

func TestSauvegardesInvalides(t *testing.T) {
	cas := map[string]string{
		"sans namespaces":       strings.Replace(sauv, "  namespaces: [silvain-eu-cloud-provider, multimedia]\n", "", 1),
		"ref avec joker":        strings.Replace(sauv, "refs/heads/main]", "refs/heads/*]", 1),
		"URL avec identifiants": strings.Replace(sauv, "https://databasus.example.test", "https://u:p@databasus.example.test", 1),
		"URL absente":           strings.Replace(sauv, "  databasus_url: https://databasus.example.test\n", "", 1),
		"clé inconnue":          strings.Replace(sauv, "  namespaces:", "  truc: 1\n  namespaces:", 1),
	}
	for nom, y := range cas {
		if _, err := Parse([]byte(y)); err == nil {
			t.Errorf("%s : doit être refusé", nom)
		}
	}
	if c, err := Parse([]byte(base)); err != nil || c.Sauvegardes != nil {
		t.Errorf("section absente = volet désactivé : %v", err)
	}
}

func TestSauvegardesRessourcesCoolify(t *testing.T) {
	ok := sauv + `  ressources:
    keycloak-db: { equipe: INFRA, uuid: abcdef12, type: service, variables: [POSTGRES_PASSWORD] }
    keycloak-app: { coolify: INFRA, uuid: abcdef34, type: application, variables: [KC_DB_USERNAME] }
`
	if _, err := Parse([]byte(ok)); err != nil {
		t.Fatalf("%v", err)
	}
	if c, err := Parse([]byte(strings.Replace(ok, "equipe: INFRA, uuid: abcdef12", "equipe: infra, uuid: abcdef12", 1))); err != nil || c.Sauvegardes.Ressources["keycloak-db"].Equipe != "INFRA" {
		t.Errorf("équipe en minuscules non normalisée : %v", err)
	}
	for nom, mod := range map[string][2]string{
		"sans équipe":         {"equipe: INFRA, uuid: abcdef12", "uuid: abcdef12"},
		"équipe invalide":     {"equipe: INFRA, uuid: abcdef12", "equipe: in fra, uuid: abcdef12"},
		"équipes divergentes": {"coolify: INFRA, uuid: abcdef34", "coolify: INFRA, equipe: PROJECT, uuid: abcdef34"},
		"sans liste":          {"variables: [POSTGRES_PASSWORD]", "variables: []"},
		"variable":            {"[POSTGRES_PASSWORD]", "[postgres password]"},
		"type":                {"type: service", "type: database"},
		"uuid":                {"uuid: abcdef12", "uuid: a"},
	} {
		if _, err := Parse([]byte(strings.Replace(ok, mod[0], mod[1], 1))); err == nil {
			t.Errorf("%s : accepté", nom)
		}
	}
}

func cronsCfg(bloc string) string {
	// ressource « riftbound-api » étendue d'un bloc crons ; la section sauvegardes de `sauv` reste à la fin
	return strings.Replace(sauv, "      rollback: true\n", "      rollback: true\n    crons:\n"+bloc, 1)
}

func TestBlocCrons(t *testing.T) {
	c, err := Parse([]byte(cronsCfg("      namespace: multimedia\n      workflows: [\".github/workflows/deploy.yml@refs/heads/main\"]\n")))
	if err != nil {
		t.Fatal(err)
	}
	cr := c.Ressources["riftbound-api"].Crons
	if cr == nil || cr.Namespace != "multimedia" || cr.Maximum != CronsMaximumDefaut {
		t.Fatalf("%+v", cr)
	}
	if !cr.WorkflowAutorise("silvainlud/riftbound-api", "silvainlud/riftbound-api/.github/workflows/Deploy.yml@refs/heads/main") {
		t.Error("workflow listé refusé")
	}
	for _, w := range []string{"silvainlud/riftbound-api/.github/workflows/autre.yml@refs/heads/main", "autre/depot/.github/workflows/deploy.yml@refs/heads/main",
		"silvainlud/riftbound-api/.github/workflows/deploy.yml@refs/heads/dev", ""} {
		if cr.WorkflowAutorise("silvainlud/riftbound-api", w) {
			t.Errorf("%q devrait être refusé", w)
		}
	}
	if c.Ressources["riftbound-api"].Crons.WorkflowAutorise("silvainlud/riftbound-api", "x") && len(cr.Workflows) > 0 {
		t.Error("liste non vide : refus attendu")
	}
	// sans liste de workflows : tout workflow du dépôt
	c2, err := Parse([]byte(cronsCfg("      namespace: multimedia\n      maximum: 5\n")))
	if err != nil || c2.Ressources["riftbound-api"].Crons.Maximum != 5 || !c2.Ressources["riftbound-api"].Crons.WorkflowAutorise("a/b", "n'importe quoi") {
		t.Fatalf("%v", err)
	}
}

func TestBlocCronsInvalide(t *testing.T) {
	for nom, bloc := range map[string]string{
		"namespace absent de sauvegardes": "      namespace: riftbound\n",
		"namespace vide":                  "      maximum: 3\n",
		"maximum trop grand":              "      namespace: multimedia\n      maximum: 5000\n",
		"workflow avec joker":             "      namespace: multimedia\n      workflows: [\".github/workflows/*.yml@refs/heads/main\"]\n",
		"workflow sans ref":               "      namespace: multimedia\n      workflows: [\".github/workflows/d.yml\"]\n",
		"champ inconnu":                   "      namespace: multimedia\n      depots: [x/y]\n",
	} {
		if _, err := Parse([]byte(cronsCfg(bloc))); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
	// sans section sauvegardes
	sans := strings.Replace(base, "      rollback: true\n", "      rollback: true\n    crons:\n      namespace: multimedia\n", 1)
	if _, err := Parse([]byte(sans)); err == nil || !strings.Contains(err.Error(), "sauvegardes") {
		t.Errorf("sans sauvegardes : %v", err)
	}
}
