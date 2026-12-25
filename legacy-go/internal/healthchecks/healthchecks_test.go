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

func TestPeriodeTimeoutExclusiveDuPlanning(t *testing.T) {
	f := fakehc.New("k")
	srv := httptest.NewServer(f)
	defer srv.Close()
	c := New(srv.URL, "k")
	ctx := context.Background()
	s := Spec{Name: "Prix", Slug: "batch-prix", Tags: "cloud-infra-crons", TimeoutSec: 6 * 3600, GraceSec: 3600}
	ck, cree, err := c.Upsert(ctx, s)
	if err != nil || !cree || ck.Timeout != 6*3600 || ck.Schedule != "" {
		t.Fatalf("création : %+v %v %v", ck, cree, err)
	}
	if d := s.Differences(ck); len(d) != 0 {
		t.Errorf("aucune différence attendue : %v", d)
	}
	s.TimeoutSec = 3600
	if d := s.Differences(ck); strings.Join(d, ",") != "timeout" {
		t.Errorf("différences : %v", d)
	}
	// passage à un planning cron puis retour à une période : le planning disparaît
	cron := Spec{Name: "Prix", Slug: "batch-prix", Tags: "cloud-infra-crons", Schedule: "0 6 * * *", Tz: "UTC", GraceSec: 3600}
	ck, _, err = c.Upsert(ctx, cron)
	if err != nil || ck.Schedule != "0 6 * * *" {
		t.Fatalf("passage au cron : %+v %v", ck, err)
	}
	if d := s.Differences(ck); !strings.Contains(strings.Join(d, ","), "timeout") {
		t.Errorf("le retour à la période doit être détecté : %v", d)
	}
	ck, _, err = c.Upsert(ctx, s)
	if err != nil || ck.Schedule != "" || ck.Timeout != 3600 {
		t.Fatalf("retour à la période : %+v %v", ck, err)
	}
}

func TestAdoptionParUUIDEtPause(t *testing.T) {
	f := fakehc.New("k")
	srv := httptest.NewServer(f)
	defer srv.Close()
	c := New(srv.URL, "k")
	ctx := context.Background()
	// check créé à la main : sans slug ni tags
	manuel, _, err := c.Upsert(ctx, Spec{Name: "à la main", Schedule: "0 1 * * *", Tz: "UTC", GraceSec: 600})
	if err != nil {
		t.Fatal(err)
	}
	if ck, err := c.LireUUID(ctx, "inconnu"); err != nil || ck != nil {
		t.Fatalf("uuid inconnu : %v %v", ck, err)
	}
	lu, err := c.LireUUID(ctx, manuel.UUID)
	if err != nil || lu == nil || lu.Name != "à la main" {
		t.Fatalf("lecture par uuid : %+v %v", lu, err)
	}
	ad, err := c.MettreAJour(ctx, manuel.UUID, Spec{Name: "Prix", Slug: "batch-prix", Tags: "cloud-infra-crons cron-source:batch", Schedule: "0 6 * * *", Tz: "UTC", GraceSec: 7200})
	if err != nil || ad.UUID != manuel.UUID || ad.Slug != "batch-prix" || !ad.APourTag("cron-source:batch") || ad.APourTag("cron-source") {
		t.Fatalf("adoption : %+v %v", ad, err)
	}
	if err := c.Pause(ctx, manuel.UUID); err != nil {
		t.Fatal(err)
	}
	if lu, _ := c.LireUUID(ctx, manuel.UUID); lu.Status != "paused" {
		t.Errorf("statut : %s", lu.Status)
	}
	if err := c.Pause(ctx, "inconnu"); err == nil {
		t.Error("pause d'un check inconnu : erreur attendue")
	}
}
