package zerobyte_test

import (
	"context"
	"errors"
	"net/http"
	"net/http/httptest"
	"os"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/fakezerobyte"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

const cle = "zb_cle_de_test"

func montage(t *testing.T) (*zerobyte.Client, *fakezerobyte.Fake) {
	f := fakezerobyte.New(cle, "https://ping.hc.example.test")
	f.Machines = []map[string]any{{"id": "agent-1", "name": "project", "status": "online",
		"trustedRoots": []map[string]any{{"id": "root-app", "label": "app-data", "canBackup": true}}}}
	s := httptest.NewServer(f)
	t.Cleanup(s.Close)
	return zerobyte.New(s.URL, cle), f
}

func TestAuthentification(t *testing.T) {
	c, _ := montage(t)
	mauvais := zerobyte.New(c.Base, "mauvaise-cle")
	_, err := mauvais.Depots(context.Background())
	var e *zerobyte.ErreurAPI
	if !errors.As(err, &e) || e.Status != 401 {
		t.Fatalf("401 attendu : %v", err)
	}
	if strings.Contains(err.Error(), "mauvaise-cle") {
		t.Errorf("la clé ne doit jamais apparaître dans une erreur : %v", err)
	}
	if _, err := c.Depots(context.Background()); err != nil {
		t.Fatal(err)
	}
}

func TestDepotSecretsMasques(t *testing.T) {
	c, f := montage(t)
	ctx := context.Background()
	d, err := c.CreerDepot(ctx, zerobyte.CreationDepot{Name: "s3-test", Config: zerobyte.ConfigDepot{
		Backend: "s3", Endpoint: "https://s3.example.test", Bucket: "b", AccessKeyID: "AK", SecretAccessKey: "SK", CustomPassword: "mdp-restic"}})
	if err != nil || d.ShortID == "" {
		t.Fatalf("%+v %v", d, err)
	}
	l, _ := c.Depots(ctx)
	if len(l) != 1 || l[0].Config.AccessKeyID != zerobyte.SecretMasque || l[0].Config.SecretAccessKey != zerobyte.SecretMasque || l[0].Config.CustomPassword != "" {
		t.Errorf("secrets masqués en lecture : %+v", l)
	}
	if len(f.SecretsRecus) != 1 {
		t.Errorf("création non reçue")
	}
	_, err = c.CreerDepot(ctx, zerobyte.CreationDepot{Name: "s3-test", Config: zerobyte.ConfigDepot{Backend: "s3", Endpoint: "e", Bucket: "b", AccessKeyID: "a", SecretAccessKey: "s"}})
	var e *zerobyte.ErreurAPI
	if !errors.As(err, &e) || e.Status != 409 {
		t.Errorf("409 attendu sur un nom déjà pris : %v", err)
	}
}

func TestVolumesPlanningsEtNotifications(t *testing.T) {
	c, f := montage(t)
	ctx := context.Background()
	dep, _ := c.CreerDepot(ctx, zerobyte.CreationDepot{Name: "d", Config: zerobyte.ConfigDepot{Backend: "s3", Endpoint: "e", Bucket: "b", AccessKeyID: "a", SecretAccessKey: "s"}})
	vol, err := c.CreerVolume(ctx, zerobyte.CreationVolume{SourceKind: "managed", Name: "cloud-infra/local/hdd", Config: &zerobyte.ConfigVolume{Backend: "directory", Path: "/mnt/hdd"}})
	if err != nil || vol.Config.Path != "/mnt/hdd" {
		t.Fatalf("%+v %v", vol, err)
	}
	vr, err := c.CreerVolume(ctx, zerobyte.CreationVolume{SourceKind: "filesystem", Name: "cloud-infra/project/app", AgentID: "agent-1", TrustedRootID: "root-app", RelativePath: "/"})
	if err != nil || vr.SourceLocation == nil || vr.SourceLocation.Machine != "project" {
		t.Fatalf("%+v %v", vr, err)
	}
	if m, _ := c.Machines(ctx); len(m) != 1 || !m[0].TrustedRoots[0].CanBackup {
		t.Errorf("machines : %+v", m)
	}
	// planning : rétention à zéro partout → null côté Zerobyte (piège) ; le client n'envoie rien.
	pl, err := c.CreerPlanning(ctx, zerobyte.CorpsPlanning{Name: "infra/x", VolumeID: vol.ShortID, RepositoryID: dep.ShortID, Enabled: true,
		CronExpression: "0 3 * * *", Retention: &zerobyte.Retention{KeepDaily: 7, KeepWeekly: 4}, IncludePaths: []string{"app-data/x"}})
	if err != nil {
		t.Fatal(err)
	}
	liste, _ := c.Plannings(ctx)
	if len(liste) != 1 || liste[0].Retention == nil || liste[0].Retention.KeepDaily != 7 || liste[0].Volume.Name != "cloud-infra/local/hdd" || liste[0].MaxRetries != 2 {
		t.Errorf("planning relu : %+v", liste)
	}
	if _, err := c.MajPlanning(ctx, pl.ShortID, zerobyte.CorpsPlanning{Name: "infra/x", VolumeID: 99, RepositoryID: dep.ShortID, Enabled: true, CronExpression: "5 3 * * *",
		Retention: &zerobyte.Retention{KeepMonthly: 3}}); err != nil {
		t.Fatal(err)
	}
	liste, _ = c.Plannings(ctx)
	if liste[0].CronExpression != "5 3 * * *" || liste[0].Retention.KeepDaily != 0 || liste[0].Retention.KeepMonthly != 3 || liste[0].VolumeID != vol.ID {
		t.Errorf("mise à jour : %+v", liste[0])
	}
	if _, err := c.MajPlanning(ctx, pl.ShortID, zerobyte.CorpsPlanning{Name: "infra/x"}); err == nil {
		t.Error("PATCH sans repositoryId ni cron doit être refusé")
	}
	// Destinations generic : l'origine doit être autorisée.
	if _, err := c.CreerDestination(ctx, "cloud-infra/ping/ok", zerobyte.ConfigDestination{Type: "generic", URL: "https://autre.example/x", Method: "POST"}); err == nil {
		t.Error("origine non autorisée doit être refusée")
	}
	d, err := c.CreerDestination(ctx, "cloud-infra/ping/ok", zerobyte.ConfigDestination{Type: "generic", URL: "https://ping.hc.example.test/ping/uuid", Method: "POST"})
	if err != nil {
		t.Fatal(err)
	}
	if err := c.DefinirAffectations(ctx, pl.ShortID, []zerobyte.Affectation{{DestinationID: d.ID, NotifierSucces: true, NotifierAlerte: true}}); err != nil {
		t.Fatal(err)
	}
	liste, _ = c.Plannings(ctx)
	if len(liste[0].Notifications) != 1 || liste[0].Notifications[0].Name != "cloud-infra/ping/ok" {
		t.Errorf("notifications du planning : %+v", liste[0].Notifications)
	}
	a, _ := c.Affectations(ctx, pl.ShortID)
	if len(a) != 1 || a[0].NotifierDebut || !a[0].NotifierSucces {
		t.Errorf("rattachements : %+v", a)
	}
	// suppression : le volume utilisé est refusé tant que le planning existe.
	if err := c.SupprimerVolume(ctx, vol.ShortID); err == nil {
		t.Error("volume utilisé : 409 attendu")
	}
	if err := c.SupprimerPlanning(ctx, pl.ShortID); err != nil {
		t.Fatal(err)
	}
	if err := c.SupprimerVolume(ctx, vol.ShortID); err != nil {
		t.Fatal(err)
	}
	if err := c.SupprimerDestination(ctx, d.ID); err != nil {
		t.Fatal(err)
	}
	dp, dv, dd, dpl := f.Compteurs()
	if dp != 1 || dv != 1 || dd != 0 || dpl != 0 {
		t.Errorf("états finaux : %d %d %d %d", dp, dv, dd, dpl)
	}
}

func TestRetentionVide(t *testing.T) {
	if !(zerobyte.Retention{}).Vide() || (zerobyte.Retention{KeepDaily: 1}).Vide() {
		t.Error("Vide")
	}
}

func TestDecodageReponseReelle(t *testing.T) {
	b, err := os.ReadFile("testdata/backups-liste.json")
	if err != nil {
		t.Fatal(err)
	}
	s := httptest.NewServer(http.HandlerFunc(func(w http.ResponseWriter, r *http.Request) { w.Write(b) }))
	defer s.Close()
	l, err := zerobyte.New(s.URL, cle).Plannings(context.Background())
	if err != nil || len(l) != 1 {
		t.Fatalf("%v %v", l, err)
	}
	p := l[0]
	if p.ShortID != "k3m9x2ab" || p.VolumeID != 2 || p.RepositoryID != "p8q1w5zt" || p.Retention.KeepDaily != 14 || len(p.IncludePaths) != 2 ||
		p.Volume.Name != "cloud-infra/local/hdd" || p.Notifications[0].DestinationID != 7 {
		t.Errorf("%+v", p)
	}
}
