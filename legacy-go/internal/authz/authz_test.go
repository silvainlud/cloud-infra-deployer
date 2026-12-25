package authz

import (
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
)

func cfg(t *testing.T) *config.Config {
	t.Helper()
	c, err := config.Parse([]byte(`
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  riftbound-api:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
  site-web:
    serveur: project
    uuid: "bbbbbbbbbbbbbbbbbbbbbbbb"
    depots: [silvainlud/site, silvainlud/site-bis]
    refs: [refs/tags/v*]
    environnements: [production, staging]
    variable: { nom: TAG, valeur: '^[0-9.]+$' }
`))
	if err != nil {
		t.Fatal(err)
	}
	return c
}

func cl(repo, ref, env string) *oidc.Claims {
	return &oidc.Claims{Repository: repo, Ref: ref, Environment: env, RepositoryOwnerID: "1",
		JobWorkflowRef: repo + "/.github/workflows/d.yml@" + ref}
}

func TestAutoriser(t *testing.T) {
	c := cfg(t)
	cas := []struct {
		nom    string
		alias  string
		claims *oidc.Claims
		ok     bool
	}{
		{"nominal", "riftbound-api", cl("silvainlud/riftbound-api", "refs/heads/main", "production"), true},
		{"master par défaut", "riftbound-api", cl("silvainlud/riftbound-api", "refs/heads/master", "production"), true},
		{"casse du dépôt", "riftbound-api", cl("SilvainLud/Riftbound-API", "refs/heads/main", "production"), true},
		{"ref hors liste", "riftbound-api", cl("silvainlud/riftbound-api", "refs/heads/dev", "production"), false},
		{"ref de PR", "riftbound-api", cl("silvainlud/riftbound-api", "refs/pull/3/merge", "production"), false},
		{"tag non prévu par défaut", "riftbound-api", cl("silvainlud/riftbound-api", "refs/tags/v1", "production"), false},
		{"mauvais environnement", "riftbound-api", cl("silvainlud/riftbound-api", "refs/heads/main", "staging"), false},
		{"sans environnement", "riftbound-api", cl("silvainlud/riftbound-api", "refs/heads/main", ""), false},
		{"dépôt d'une autre ressource", "riftbound-api", cl("silvainlud/site", "refs/heads/main", "production"), false},
		{"dépôt tiers", "riftbound-api", cl("evil/riftbound-api", "refs/heads/main", "production"), false},
		{"fork homonyme", "riftbound-api", cl("silvainlud/riftbound-api-fork", "refs/heads/main", "production"), false},
		{"alias inconnu", "inconnu", cl("silvainlud/riftbound-api", "refs/heads/main", "production"), false},
		{"alias vide", "", cl("silvainlud/riftbound-api", "refs/heads/main", "production"), false},
		{"refs explicites : tag", "site-web", cl("silvainlud/site", "refs/tags/v1.2.0", "staging"), true},
		{"refs explicites : main refusée", "site-web", cl("silvainlud/site", "refs/heads/main", "staging"), false},
		{"second dépôt", "site-web", cl("silvainlud/site-bis", "refs/tags/v2", "production"), true},
		{"workflow d'un autre propriétaire", "riftbound-api", &oidc.Claims{Repository: "silvainlud/riftbound-api", Ref: "refs/heads/main", Environment: "production", JobWorkflowRef: "evil/x/.github/workflows/d.yml@refs/heads/main"}, false},
		{"workflow absent", "riftbound-api", &oidc.Claims{Repository: "silvainlud/riftbound-api", Ref: "refs/heads/main", Environment: "production"}, false},
	}
	for _, k := range cas {
		r, err := Autoriser(c, k.claims, k.alias)
		if (err == nil) != k.ok {
			t.Errorf("%s: err=%v attendu ok=%v", k.nom, err, k.ok)
		}
		if k.ok && r == nil {
			t.Errorf("%s: ressource nil", k.nom)
		}
		if !k.ok && err != ErrNonAutorise {
			t.Errorf("%s: l'erreur doit être uniforme, reçu %v", k.nom, err)
		}
	}
}

func TestRaisonsDuRefus(t *testing.T) {
	c := cfg(t)
	for nom, k := range map[string]struct {
		alias  string
		claims *oidc.Claims
		want   string
	}{
		"alias": {"inconnu", cl("silvainlud/riftbound-api", "refs/heads/main", "production"), "alias inconnu"},
		"dépôt": {"riftbound-api", cl("evil/x", "refs/heads/main", "production"), "dépôt non listé pour cette ressource : evil/x"},
		"ref":   {"riftbound-api", cl("silvainlud/riftbound-api", "refs/heads/dev", "production"), "ref non autorisée : refs/heads/dev (autorisées : refs/heads/main, refs/heads/master)"},
		"env":   {"riftbound-api", cl("silvainlud/riftbound-api", "refs/heads/main", "staging"), "environnement non autorisé : staging (autorisés : production)"},
		"wf":    {"riftbound-api", &oidc.Claims{Repository: "silvainlud/riftbound-api", Ref: "refs/heads/main", Environment: "production", JobWorkflowRef: "evil/x/.github/workflows/d.yml@r"}, "job_workflow_ref d'un autre propriétaire"},
	} {
		_, raison, err := AutoriserDetail(c, k.claims, k.alias)
		if err != ErrNonAutorise || !strings.Contains(raison, k.want) {
			t.Errorf("%s: %q %v", nom, raison, err)
		}
	}
}

func TestAutoriserCrons(t *testing.T) {
	c, err := config.Parse([]byte(`
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  riftbound-batch:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/riftbound-tracker-batch]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
    crons:
      namespace: riftbound
      workflows: [".github/workflows/deploy.yml@refs/heads/main"]
  riftbound-api:
    serveur: project
    uuid: "bbbbbbbbbbbbbbbbbbbbbbbb"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra]
  workflows: [".github/workflows/s.yml@refs/heads/main"]
  namespaces: [riftbound]
  databasus_url: https://d.example.test
  healthchecks_url: https://h.example.test
  healthchecks_ping_url: https://h.example.test/ping
`))
	if err != nil {
		t.Fatal(err)
	}
	bon := cl("silvainlud/riftbound-tracker-batch", "refs/heads/main", "production")
	bon.JobWorkflowRef = "silvainlud/riftbound-tracker-batch/.github/workflows/deploy.yml@refs/heads/main"
	if r, raison, err := AutoriserCrons(c, bon, "riftbound-batch"); err != nil || r == nil || r.Crons.Namespace != "riftbound" {
		t.Fatalf("nominal : %v %s", err, raison)
	}
	autre := *bon
	autre.JobWorkflowRef = "silvainlud/riftbound-tracker-batch/.github/workflows/build.yml@refs/heads/main"
	if _, raison, err := AutoriserCrons(c, &autre, "riftbound-batch"); err == nil || !strings.Contains(raison, "workflow") {
		t.Errorf("workflow non listé : %v %s", err, raison)
	}
	// ressource sans bloc crons, même pour un appelant légitime
	api := cl("silvainlud/riftbound-api", "refs/heads/main", "production")
	if _, raison, err := AutoriserCrons(c, api, "riftbound-api"); err == nil || !strings.Contains(raison, "sans bloc crons") {
		t.Errorf("sans bloc : %v %s", err, raison)
	}
	// un dépôt ne peut pas viser la ressource d'un autre
	if _, _, err := AutoriserCrons(c, api, "riftbound-batch"); err == nil {
		t.Error("dépôt d'une autre ressource")
	}
	if _, _, err := AutoriserCrons(c, bon, "inconnue"); err == nil {
		t.Error("alias inconnu")
	}
	mauvaiseRef := *bon
	mauvaiseRef.Ref = "refs/heads/dev"
	if _, _, err := AutoriserCrons(c, &mauvaiseRef, "riftbound-batch"); err == nil {
		t.Error("ref non autorisée")
	}
}
