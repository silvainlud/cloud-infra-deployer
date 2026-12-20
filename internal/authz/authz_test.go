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
