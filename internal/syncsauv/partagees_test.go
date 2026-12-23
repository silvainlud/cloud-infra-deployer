package syncsauv

import (
	"context"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
)

type faussePartagee struct {
	vars    map[string]string // « portee.NOM » → valeur
	appels  []string
	projet  string
	environ string
}

func (f *faussePartagee) LireVariable(context.Context, string, string, string) (string, bool, error) {
	return "", false, nil
}

func (f *faussePartagee) LirePartagee(_ context.Context, portee, projet, env, nom string) (string, bool, error) {
	f.appels = append(f.appels, portee+"."+nom+"@"+projet+"/"+env)
	v, ok := f.vars[portee+"."+nom]
	return v, ok, nil
}

func TestResoudreReferencesPartagees(t *testing.T) {
	r := config.RessourceCoolify{Equipe: "PROJECT", Projet: "projUUID", Environnement: "envUUID",
		Variables: []string{"MONGO_INITDB_ROOT_USERNAME", "MONGO_INITDB_ROOT_PASSWORD"}, VariablesPartagees: []string{"AUTRE"}}
	f := &faussePartagee{vars: map[string]string{
		"environment.MONGO_INITDB_ROOT_USERNAME": "admin",
		"project.MONGO_INITDB_ROOT_PASSWORD":     "{{team.AUTRE}}", // imbriquée
		"team.AUTRE":                             "s3cr3t",
		"environment.BOUCLE":                     "{{environment.BOUCLE}}",
	}}
	ctx := context.Background()
	v, portees, err := ResoudreReferences(ctx, f, r, "{{environment.MONGO_INITDB_ROOT_USERNAME}}")
	if err != nil || v != "admin" || strings.Join(portees, ",") != "environment" {
		t.Fatalf("environnement : %q %v %v", v, portees, err)
	}
	if f.appels[0] != "environment.MONGO_INITDB_ROOT_USERNAME@projUUID/envUUID" {
		t.Errorf("uuid du projet et de l'environnement transmis : %v", f.appels)
	}
	if v, portees, err = ResoudreReferences(ctx, f, r, "{{ project.MONGO_INITDB_ROOT_PASSWORD }}"); err != nil || v != "s3cr3t" || strings.Join(portees, ",") != "project,team" {
		t.Errorf("imbriquée projet → team : %q %v %v", v, portees, err)
	}
	// refus : variable non autorisée, cycle, absente, profondeur
	r.Variables = append(r.Variables, "BOUCLE")
	for nom, c := range map[string]struct{ val, attendu string }{
		"non autorisée": {"{{team.SECRET}}", "non autorisée"},
		"cycle":         {"{{environment.BOUCLE}}", "circulaire"},
		"absente":       {"{{environment.MONGO_INITDB_ROOT_PASSWORD}}", "introuvable"},
	} {
		if _, _, err := ResoudreReferences(ctx, f, r, c.val); err == nil || !strings.Contains(err.Error(), c.attendu) || strings.Contains(err.Error(), "s3cr3t") {
			t.Errorf("%s : %v", nom, err)
		}
	}
	f.vars["team.A1"], f.vars["team.A2"], f.vars["team.A3"], f.vars["team.A4"] = "{{team.A2}}", "{{team.A3}}", "{{team.A4}}", "x"
	r.VariablesPartagees = []string{"A1", "A2", "A3", "A4"}
	if _, _, err := ResoudreReferences(ctx, f, r, "{{team.A1}}"); err == nil || !strings.Contains(err.Error(), "3 niveaux") {
		t.Errorf("profondeur : %v", err)
	}
	// client sans lecture des variables partagées
	if _, _, err := ResoudreReferences(ctx, clientSansPartage{}, r, "{{team.A1}}"); err == nil {
		t.Error("client sans LirePartagee accepté")
	}
}

type clientSansPartage struct{}

func (clientSansPartage) LireVariable(context.Context, string, string, string) (string, bool, error) {
	return "", false, nil
}

type clientRef struct{ faussePartagee }

func (c *clientRef) LireVariable(_ context.Context, _, _, nom string) (string, bool, error) {
	return "{{environment." + nom + "}}", true, nil // Coolify renvoie la référence : pas de real_value
}

// De bout en bout : Lire() résout la référence via la variable partagée de l'environnement et nomme la provenance, sans valeur.
func TestLireResoutLaVariablePartagee(t *testing.T) {
	cl := &clientRef{faussePartagee{vars: map[string]string{"environment.MONGO_INITDB_ROOT_USERNAME": "admin"}}}
	cfg := &config.Sauvegardes{Ressources: map[string]config.RessourceCoolify{
		"mongo": {Equipe: "PROJECT", UUID: "uuid-mongo-1", Type: "application", Projet: "p1", Environnement: "e1", Variables: []string{"MONGO_INITDB_ROOT_USERNAME"}}}}
	l := &lecteurAlias{cfg: cfg, clients: map[string]LecteurCoolify{"PROJECT": cl}}
	lien := []sauvegardes.RessourceLien{{Stack: "project/riftbound/mongodb", Serveur: "project", Type: "application", UUID: "uuid-mongo-1"}}
	v, err := l.Lire(context.Background(), lien, []string{"MONGO_INITDB_ROOT_USERNAME"})
	if err != nil || v.Valeur != "admin" || !strings.Contains(v.Source, "variable partagée (environment)") {
		t.Fatalf("%+v %v", v, err)
	}
	// sans projet/environnement : erreur explicite, sans valeur
	r := cfg.Ressources["mongo"]
	r.Projet, r.Environnement = "", ""
	cfg.Ressources["mongo"] = r
	cl.vars = map[string]string{}
	if _, err := l.Lire(context.Background(), lien, []string{"MONGO_INITDB_ROOT_USERNAME"}); err == nil || !strings.Contains(err.Error(), "variable partagée") {
		t.Errorf("sans portée : %v", err)
	}
}
