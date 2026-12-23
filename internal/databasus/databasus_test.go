package databasus

import (
	"bytes"
	"context"
	"encoding/json"
	"net/http/httptest"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/fakedatabasus"
)

func nouveau(t *testing.T) (*Client, *fakedatabasus.Fake) {
	t.Helper()
	f := fakedatabasus.New("technique@example.test", "mdp-technique")
	srv := httptest.NewServer(f)
	t.Cleanup(srv.Close)
	c := New(srv.URL)
	if err := c.Connexion(context.Background(), "technique@example.test", "mdp-technique"); err != nil {
		t.Fatal(err)
	}
	return c, f
}

func TestConnexionRefuseeSansSecretDansErreur(t *testing.T) {
	f := fakedatabasus.New("a@example.test", "bon")
	srv := httptest.NewServer(f)
	defer srv.Close()
	err := New(srv.URL).Connexion(context.Background(), "a@example.test", "mauvais-mot-de-passe")
	if err == nil || !strings.Contains(err.Error(), "password_incorrect") || strings.Contains(err.Error(), "mauvais-mot-de-passe") {
		t.Errorf("%v", err)
	}
	// sans session, les routes protégées répondent 401
	if _, err := New(srv.URL).ListerEspaces(context.Background()); err == nil || !strings.Contains(err.Error(), "401") {
		t.Errorf("%v", err)
	}
}

func TestPaginationDesEspaces(t *testing.T) {
	c, _ := nouveau(t)
	ctx := context.Background()
	for i := 0; i < 130; i++ {
		if _, err := c.CreerEspace(ctx, "espace-"+strings.Repeat("x", i%5)+string(rune('a'+i%26))); err != nil {
			t.Fatal(err)
		}
	}
	l, err := c.ListerEspaces(ctx)
	if err != nil || len(l) != 130 {
		t.Fatalf("%d espaces, %v", len(l), err)
	}
	if v, err := c.Version(ctx); err != nil || v != VersionCiblee {
		t.Errorf("version %q %v", v, err)
	}
}

func golden(t *testing.T, nom string, v any) {
	t.Helper()
	var buf bytes.Buffer
	enc := json.NewEncoder(&buf)
	enc.SetEscapeHTML(false)
	enc.SetIndent("", "  ")
	enc.Encode(v)
	b := bytes.TrimRight(buf.Bytes(), "\n")
	chemin := filepath.Join("testdata", "contrat", nom+".json")
	if os.Getenv("MAJ_CONTRAT") != "" {
		os.WriteFile(chemin, append(b, '\n'), 0o644)
	}
	attendu, err := os.ReadFile(chemin)
	if err != nil {
		t.Fatalf("fixture absente : %v (MAJ_CONTRAT=1 pour la créer)", err)
	}
	if strings.TrimSpace(string(attendu)) != strings.TrimSpace(string(b)) {
		t.Errorf("contrat %s modifié :\n--- attendu\n%s\n--- obtenu\n%s", nom, attendu, b)
	}
}

// Parcours complet : chaque requête est validée par le faux d'après le contrat v3.67.1, et les corps sont figés.
func TestContratDesRequetes(t *testing.T) {
	c, f := nouveau(t)
	ctx := context.Background()
	ws, err := c.CreerEspace(ctx, "Silvain.EU | Cloud Provider")
	if err != nil {
		t.Fatal(err)
	}
	st, err := c.CreerStockage(ctx, ws.ID, "s3-swiss-backup", StockageS3{Type: "S3", S3Bucket: "databasus", S3Region: "us-east-1",
		S3AccessKey: "AK-SECRET", S3SecretKey: "SK-SECRET", S3Endpoint: "https://s3.example.test", S3Prefix: "infra", IsVirtualHostedStyle: true})
	if err != nil {
		t.Fatal(err)
	}
	if st.Settings.S3SecretKey != "" || st.Settings.S3Bucket != "databasus" {
		t.Errorf("la réponse ne contient pas les secrets : %+v", st)
	}
	if f.Secrets[st.ID]["s3SecretKey"] != "SK-SECRET" {
		t.Errorf("les clés d'écriture doivent atteindre le serveur : %v", f.Secrets[st.ID])
	}
	nf, err := c.CreerNotifier(ctx, ws.ID, "ping-db-keycloak", Webhook{Type: "WEBHOOK", WebhookURL: "https://ping.example.test/ping/CLEPING/db-keycloak",
		WebhookMethod: "POST", BodyTemplate: `{"heading":"{{heading}}","message":"{{message}}"}`, Headers: []EnteteWebhook{}, AcceptedCategories: []string{"BACKUP_SUCCESS", "BACKUP_FAILED"}})
	if err != nil {
		t.Fatal(err)
	}
	pg := ReglagesBase{Type: "POSTGRES_LOGICAL", Host: "keycloak-database", Port: 5432, Username: "admin", Password: "ADMIN-SECRET", Database: "keycloak", SSLMode: "disable", CPUCount: 1}
	v, err := c.VerifierCompteLimite(ctx, ws.ID, pg)
	if err != nil || !v.IsAdvisable {
		t.Fatal(v, err)
	}
	cl, err := c.CreerCompteLimite(ctx, ws.ID, pg)
	if err != nil || cl.Username == "" || cl.Password == "" {
		t.Fatal(cl, err)
	}
	pg.Username, pg.Password = cl.Username, cl.Password
	b, err := c.CreerBase(ctx, ws.ID, "keycloak-primary", pg, []string{nf.ID})
	if err != nil {
		t.Fatal(err)
	}
	mongo := ReglagesBase{Type: "MONGODB", Host: "git-db", Port: 5441, Username: "ro", Password: "x", Database: "riftbound", AuthDatabase: "admin", IsDirectConnection: true, CPUCount: 1}
	if _, err := c.CreerBase(ctx, ws.ID, "riftbound-mongodb", mongo, nil); err != nil {
		t.Fatal(err)
	}
	cfg := ConfigSauvegarde{IsBackupsEnabled: true, StorageID: &st.ID, Encryption: "NONE", Settings: ReglagesSauvegarde{Type: "LOGICAL",
		Schedule: Planning{Type: "CRON", CronExpression: "0 2 * * *"}, IsRetryIfFailed: true, MaxFailedTriesCount: 3, NotificationTriggers: []string{"BACKUP_FAILED", "BACKUP_SUCCESS"},
		Retention: RetentionGFS{Policy: "GFS", Period: "THREE_MONTHS", Count: 7, GFSHours: 24, GFSDays: 10, GFSWeeks: 8, GFSMonths: 5, GFSYears: 3}}}
	sortie, err := c.EnregistrerConfigSauvegarde(ctx, b.ID, cfg)
	if err != nil || sortie.Settings.Retention.GFSYears != 3 {
		t.Fatal(sortie, err)
	}
	if lu, err := c.LireConfigSauvegarde(ctx, b.ID); err != nil || lu.Settings.Schedule.CronExpression != "0 2 * * *" || lu.StorageID == nil || *lu.StorageID != st.ID {
		t.Errorf("lecture : %+v %v", lu, err)
	}

	// Figer les corps (identifiants remplacés pour la stabilité).
	remplacer := func(x any) any {
		s, _ := json.Marshal(x)
		o := string(s)
		for i, id := range []string{ws.ID, st.ID, nf.ID, b.ID} {
			o = strings.ReplaceAll(o, id, []string{"<espace>", "<stockage>", "<notifier>", "<base>"}[i])
		}
		var r any
		json.Unmarshal([]byte(o), &r)
		return r
	}
	vus := map[string]bool{}
	for _, r := range f.Requetes {
		cle := r.Methode + " " + r.Chemin
		if st, ok := r.Corps["settings"].(map[string]any); ok {
			if t, ok := st["type"].(string); ok {
				cle += " " + t
			}
		}
		if strings.HasPrefix(r.Chemin, "/sessions") || vus[cle] {
			continue
		}
		vus[cle] = true
		nom := strings.NewReplacer("/", "_", " ", "_", b.ID, "id", nf.ID, "id", st.ID, "id", ws.ID, "id").Replace(cle)
		golden(t, strings.ToLower(nom), remplacer(r.Corps))
	}
}

func TestMiseAJourEtErreurs(t *testing.T) {
	c, f := nouveau(t)
	ctx := context.Background()
	ws, _ := c.CreerEspace(ctx, "ns")
	pg := ReglagesBase{Type: "POSTGRES_LOGICAL", Host: "h", Port: 5432, Username: "u", Password: "p", Database: "d", SSLMode: "disable", CPUCount: 1}
	b, err := c.CreerBase(ctx, ws.ID, "j", pg, nil)
	if err != nil {
		t.Fatal(err)
	}
	// même adresse : le mot de passe peut être omis (le serveur conserve le secret stocké)
	pg2 := pg
	pg2.Password = ""
	pg2.Database = "autre"
	if _, err := c.MajBase(ctx, b.ID, "j", pg2, nil); err != nil {
		t.Errorf("mise à jour à la même adresse : %v", err)
	}
	if f.Secrets[b.ID]["password"] != "p" {
		t.Errorf("le secret stocké doit être conservé : %v", f.Secrets[b.ID])
	}
	// autre adresse sans mot de passe : refusé par le serveur
	pg3 := pg2
	pg3.Host = "ailleurs"
	if _, err := c.MajBase(ctx, b.ID, "j", pg3, nil); err == nil || !strings.Contains(err.Error(), "invalid_request") {
		t.Errorf("%v", err)
	}
	// base injoignable : database_connection_failed, sans secret
	f.BaseInjoignable["mort"] = true
	pg4 := pg
	pg4.Host = "mort"
	if _, err := c.CreerBase(ctx, ws.ID, "k", pg4, nil); err == nil || !strings.Contains(err.Error(), "database_connection_failed") || strings.Contains(err.Error(), `"p"`) {
		t.Errorf("%v", err)
	}
	// un corps hors contrat est refusé par le faux (champ requis absent)
	sansPort := pg
	sansPort.Port = 0
	if _, err := c.CreerBase(ctx, ws.ID, "sans-port", sansPort, nil); err == nil || !strings.Contains(err.Error(), "propriété requise absente : port") {
		t.Errorf("port requis pour PostgreSQL : %v", err)
	}
	// rétention GFS vide refusée
	cfg := ConfigSauvegarde{IsBackupsEnabled: true, Encryption: "NONE", Settings: ReglagesSauvegarde{Type: "LOGICAL", Schedule: Planning{Type: "CRON", CronExpression: "0 2 * * *"},
		NotificationTriggers: []string{}, Retention: RetentionGFS{Policy: "GFS", Period: "THREE_MONTHS", Count: 7}}}
	if _, err := c.EnregistrerConfigSauvegarde(ctx, b.ID, cfg); err == nil || !strings.Contains(err.Error(), "retention") {
		t.Errorf("%v", err)
	}
}
