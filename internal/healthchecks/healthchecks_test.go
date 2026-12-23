package healthchecks

import (
	"context"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/fakehc"
)

func specTest() Spec {
	return Spec{Name: "Sauvegarde keycloak", Slug: "db-keycloak", Tags: TagGere + " infra", Desc: "Géré par cloud-infra-deployer",
		Schedule: "0 2 * * *", Tz: "UTC", GraceSec: 7200, Methods: "POST", FilterHTTPBody: true, SuccessKw: MotSucces, FailureKw: MotEchec}
}

func TestUpsertCreeMetAJourEtIdempotent(t *testing.T) {
	f := fakehc.New("cle-infra")
	srv := httptest.NewServer(f)
	defer srv.Close()
	c := New(srv.URL, "cle-infra")
	ctx := context.Background()

	ck, cree, err := c.Upsert(ctx, specTest())
	if err != nil || !cree || ck.UUID == "" {
		t.Fatalf("création : %+v %v %v", ck, cree, err)
	}
	lu, err := c.Lire(ctx, "db-keycloak")
	if err != nil || lu == nil {
		t.Fatalf("lecture : %v %v", lu, err)
	}
	if d := specTest().Differences(*lu); len(d) != 0 {
		t.Errorf("après création, aucune différence attendue : %v", d)
	}
	// modification de la grâce et du planning
	s := specTest()
	s.GraceSec, s.Schedule = 3600, "30 2 * * *"
	if d := s.Differences(*lu); strings.Join(d, ",") != "schedule,grace" {
		t.Errorf("différences : %v", d)
	}
	ck2, cree, err := c.Upsert(ctx, s)
	if err != nil || cree || ck2.UUID != ck.UUID {
		t.Errorf("mise à jour : %+v cree=%v err=%v", ck2, cree, err)
	}
	if n := len(f.Checks("cle-infra")); n != 1 {
		t.Errorf("un seul check attendu, %d", n)
	}
	if lu, _ := c.Lire(ctx, "absent"); lu != nil {
		t.Errorf("slug absent : %+v", lu)
	}
}

func TestCleInvalideEtErreurSansSecret(t *testing.T) {
	f := fakehc.New("bonne")
	srv := httptest.NewServer(f)
	defer srv.Close()
	_, err := New(srv.URL, "mauvaise-cle-secrete").Lister(context.Background())
	if err == nil || strings.Contains(err.Error(), "mauvaise-cle-secrete") || !strings.Contains(err.Error(), "401") {
		t.Errorf("erreur attendue sans la clé : %v", err)
	}
	s := specTest()
	s.GraceSec = 10
	_, _, err = New(srv.URL, "bonne").Upsert(context.Background(), s)
	if err == nil || !strings.Contains(err.Error(), "grace") {
		t.Errorf("la validation du serveur doit remonter : %v", err)
	}
}

func TestSupprimerEtMarque(t *testing.T) {
	f := fakehc.New("k")
	srv := httptest.NewServer(f)
	defer srv.Close()
	c := New(srv.URL, "k")
	ck, _, _ := c.Upsert(context.Background(), specTest())
	if !ck.Gere() {
		t.Error("le check porte la marque")
	}
	if err := c.Supprimer(context.Background(), ck.UUID); err != nil {
		t.Fatal(err)
	}
	if l, _ := c.Lister(context.Background()); len(l) != 0 {
		t.Errorf("%v", l)
	}
	if (Check{Tags: "autre"}).Gere() {
		t.Error("sans marque")
	}
}
