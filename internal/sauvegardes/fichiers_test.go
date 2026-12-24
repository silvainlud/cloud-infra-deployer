package sauvegardes

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestPlanFichiers(t *testing.T) {
	r := analyser(t, jobsTest(t), nil, false)
	if !r.OK() {
		t.Fatalf("erreurs : %v", r.Erreurs())
	}
	if r.Plan.ZerobyteURL != "https://zerobyte.example.test" {
		t.Errorf("URL Zerobyte : %q", r.Plan.ZerobyteURL)
	}
	par := map[string]FichierPlan{}
	for _, f := range r.Plan.Fichiers {
		par[f.Cle] = f
	}
	p := par["paperless"]
	if p.Planning != "Paperless : documents" || p.Volume != "cloud-infra/local/hdd" || len(p.Sources) != 3 || len(p.IncludePaths) != 3 {
		t.Errorf("paperless (3 sources = 1 tâche) : %+v", p)
	}
	if p.Retention.Quotidiennes != 14 || p.Retention.Hebdomadaires != 0 || p.GraceSec != 14400 {
		t.Errorf("paperless : rétention propre et grace : %+v", p)
	}
	im := par["immich-fichiers"]
	if im.Retention.Quotidiennes != 7 || im.Retention.Hebdomadaires != 4 || im.IncludePaths[0] != "app-data/immich/library" {
		t.Errorf("immich : défauts et chemin relatif : %+v", im)
	}
	if len(r.Plan.Stockages) != 1 || r.Plan.Stockages[0].Compression != "max" {
		t.Errorf("compression du stockage : %+v", r.Plan.Stockages)
	}
	if !im.PingDebut || p.PingDebut {
		t.Errorf("ping /start : défaut true (immich), surcharge false (paperless) : %v %v", im.PingDebut, p.PingDebut)
	}
	hs := par["headscale"]
	if hs.Machine != "project" || hs.Volume != "cloud-infra/project/app-data" || hs.Avant != "sqlite" {
		t.Errorf("headscale (agent distant) : %+v", hs)
	}
	if len(r.Plan.Volumes) != 2 {
		t.Errorf("volumes : %+v", r.Plan.Volumes)
	}
	if !contient(r, Avertissement, "backups-agent n'existe pas") && !contient(r, Avertissement, "project/backups-agent") {
		t.Errorf("stack de l'agent absente à signaler : %v", r.Diagnostics)
	}
	if contient(r, Avertissement, "RACINE du bucket") {
		t.Errorf("plus d'avertissement sur la racine du bucket (un bucket par outil) : %v", r.Diagnostics)
	}
	if st := r.Plan.Stockages[0]; st.Bucket != "databasus" || st.BucketFiles != "zerobyte" {
		t.Errorf("buckets par outil : %+v", st)
	}
	// Plan relu par la gateway : valide.
	if err := r.Plan.Controler(); err != nil {
		t.Errorf("Controler : %v", err)
	}
}

func TestErreursFichiers(t *testing.T) {
	cas := []struct {
		nom, de, vers, attendu string
	}{
		{"deux racines", `        - "data2/paperless#webserver:/usr/src/paperless/export"`, `        - "data2/paperless#autre-disque:/x"`, "scindez le job"},
		{"volume nommé", `data2/immich#immich-server:/usr/src/app/upload`, `data2/immich#immich-server:/cache`, "volume"},
		{"source non montée", `data2/immich#immich-server:/usr/src/app/upload`, `data2/orphelin#app:/data`, "/srv/donnees"},
		{"service inconnu", `data2/immich#immich-server:/usr/src/app/upload`, `data2/immich#fantome:/x`, "fantome"},
		{"chemin hors montage", `data2/immich#immich-server:/usr/src/app/upload`, `data2/immich#immich-server:/ailleurs`, "ailleurs"},
		{"racine entière", `data2/immich#immich-server:/usr/src/app/upload`, `data2/orphelin#app:/data`, ""},
		{"cron invalide", `cron: "0 4 * * *"`, `cron: "pas un cron"`, "cron"},
		{"slug en double", `slug: files-paperless, grace: 4h`, `slug: files-immich, grace: 4h`, "files-immich"},
		{"nom absent", `      nom: "Immich : photos"` + "\n", ``, "nom"},
		{"nom en double", `nom: "Paperless : documents"`, `nom: "Immich : photos"`, "Immich : photos"},
		{"sidecar absent", `      avant: sqlite`, `      avant: garage-meta`, "instantané"},
		{"avant inconnu", `      avant: sqlite`, `      avant: zip`, "avant"},
		{"agent inconnu", `      agent: project`, `      agent: lune`, "lune"},
		{"stockage inconnu", `      cron: "30 4 * * *"`, `      cron: "30 4 * * *"` + "\n      stockage: nulle-part", "nulle-part"},
		{"rétention vide", `      retention: { quotidiennes: 14 }`, `      retention: { quotidiennes: 0 }`, "rétention"},
	}
	for _, c := range cas {
		t.Run(c.nom, func(t *testing.T) {
			f := jobsTest(t, [2]string{c.de, c.vers})
			r := analyser(t, f, nil, false)
			if r.OK() {
				t.Fatalf("une erreur était attendue : %v", r.Diagnostics)
			}
			if c.attendu != "" && !contient(r, Erreur, c.attendu) {
				t.Errorf("erreur %q attendue, obtenu : %v", c.attendu, r.Erreurs())
			}
		})
	}
}

func TestSidecarOK(t *testing.T) {
	// headscale porte `snapshot-sqlite` (label en liste) : valide ; garage porte `garage-snapshot` (label en table).
	f := jobsTest(t, [2]string{`      avant: sqlite`, `      avant: sqlite`})
	f.Jobs.Files["garage"] = JobFichiers{
		Nom: "Garage", Namespace: "infra", Sources: []string{"data2/garage#garage:/var/lib/garage/meta"},
		Cron: "0 5 * * *", Avant: "garage-meta", Check: CheckJob{Slug: "files-garage"},
	}
	r := analyser(t, f, nil, false)
	if !r.OK() {
		t.Fatalf("erreurs : %v", r.Erreurs())
	}
}

func TestAChaudEtActif(t *testing.T) {
	f := jobsTest(t)
	f.Jobs.Files["pg"] = JobFichiers{
		Nom: "PG brut", Namespace: "media", Sources: []string{"data2/immich#postgres:/var/lib/postgresql/data"},
		Cron: "0 6 * * *", Check: CheckJob{Slug: "files-pg"},
	}
	r := analyser(t, f, nil, false)
	if !contient(r, Avertissement, "a_chaud") {
		t.Errorf("copie à chaud d'un répertoire PostgreSQL à signaler : %v", r.Diagnostics)
	}
	j := f.Jobs.Files["pg"]
	j.AChaud = true
	f.Jobs.Files["pg"] = j
	if r := analyser(t, f, nil, false); contient(r, Avertissement, "a_chaud") {
		t.Errorf("a_chaud: true accepté sans avertissement : %v", r.Diagnostics)
	}
	// actif: false : ni validé en profondeur, ni dans le plan.
	faux := false
	f.Jobs.Files["warpgate"] = JobFichiers{
		Nom: "Warpgate", Namespace: "infra", Sources: []string{"data2/warpgate#warpgate:/data"},
		Cron: "0 7 * * *", Avant: "sqlite", Check: CheckJob{Slug: "files-warpgate"}, Actif: &faux,
	}
	r = analyser(t, f, nil, false)
	for _, p := range r.Plan.Fichiers {
		if p.Cle == "warpgate" {
			t.Errorf("job inactif dans le plan")
		}
	}
}

func TestFuseauEtOrigineWebhook(t *testing.T) {
	f := jobsTest(t, [2]string{"fuseau: UTC", "fuseau: Europe/Paris"})
	r := analyser(t, f, nil, false)
	if !contient(r, Erreur, "TZ=UTC") {
		t.Errorf("TZ du conteneur ≠ defauts.fuseau doit être refusé : %v", r.Diagnostics)
	}
}

func TestV1Refuse(t *testing.T) {
	_, err := Decoder([]byte("version: 1\njobs: {}\n"))
	if err == nil || !strings.Contains(err.Error(), "version") {
		t.Fatalf("v1 doit être refusée avec un message de migration : %v", err)
	}
}

func TestParserSourceFichier(t *testing.T) {
	s, err := ParserSourceFichier("data2/backups/databasus#databasus:/databasus-data")
	if err != nil || s.Serveur != "data2" || s.Stack != "backups/databasus" || s.Service != "databasus" || s.Chemin != "/databasus-data" {
		t.Errorf("%+v %v", s, err)
	}
	for _, mauvais := range []string{"data2#x:/a", "data2/s#x", "data2/s#x:relatif", "data2/s:/a", ""} {
		if _, err := ParserSourceFichier(mauvais); err == nil {
			t.Errorf("%q devrait être refusée", mauvais)
		}
	}
}

func TestPingDebutParDefaut(t *testing.T) {
	// sans réglage nulle part : /start actif
	f := jobsTest(t, [2]string{"    ping: { debut: true }\n", ""}, [2]string{"      ping: { debut: false }\n", ""})
	r := analyser(t, f, nil, false)
	if !r.OK() {
		t.Fatalf("erreurs : %v", r.Erreurs())
	}
	for _, fp := range r.Plan.Fichiers {
		if !fp.PingDebut {
			t.Errorf("%s : /start attendu par défaut", fp.Cle)
		}
	}
	// défaut false, surcharge true
	f = jobsTest(t, [2]string{"    ping: { debut: true }", "    ping: { debut: false }"}, [2]string{"      ping: { debut: false }", "      ping: { debut: true }"})
	r = analyser(t, f, nil, false)
	for _, fp := range r.Plan.Fichiers {
		if want := fp.Cle == "paperless"; fp.PingDebut != want {
			t.Errorf("%s : PingDebut = %v, attendu %v", fp.Cle, fp.PingDebut, want)
		}
	}
}

func TestInterrupteurCreerPlannings(t *testing.T) {
	for _, c := range []struct {
		val    string
		fixe   bool
		creer  bool
		erreur bool
	}{{"", false, false, false}, {"false", true, false, false}, {"FALSE", true, false, false}, {"0", true, false, false},
		{"true", true, true, false}, {"True", true, true, false}, {"1", true, true, false}, {"oui", true, false, true}, {"vrai", true, false, true}} {
		env := map[string]string{}
		if c.fixe {
			env[VarCreerPlannings] = c.val
		}
		r := analyser(t, jobsTest(t), env, false)
		if c.erreur {
			if r.OK() || !contient(r, Erreur, VarCreerPlannings) {
				t.Errorf("%q : erreur attendue, obtenu %v", c.val, r.Diagnostics)
			}
			continue
		}
		if !r.OK() {
			t.Errorf("%q : erreurs %v", c.val, r.Erreurs())
		}
		if info := contient(r, Info, "première étape"); info == c.creer {
			t.Errorf("%q : l'information « première étape » doit apparaître seulement si les plannings ne sont pas créés (creer=%v, info=%v)", c.val, c.creer, info)
		}
	}
}

func TestInterrupteurRetirerAnciens(t *testing.T) {
	cas := []struct {
		creer, retirer string
		erreur, avert  string
	}{
		{"true", "true", "", "ZEROBYTE_RETIRER_ANCIENS=true"},
		{"false", "true", "refusé", ""},
		{"", "true", "refusé", ""},
		{"true", "false", "", ""},
		{"true", "", "", ""},
		{"true", "oui", "ZEROBYTE_RETIRER_ANCIENS", ""},
	}
	for _, c := range cas {
		env := map[string]string{VarCreerPlannings: c.creer, VarRetirerAnciens: c.retirer}
		r := analyser(t, jobsTest(t), env, false)
		if c.erreur != "" {
			if r.OK() || !contient(r, Erreur, c.erreur) {
				t.Errorf("%+v : erreur %q attendue : %v", c, c.erreur, r.Diagnostics)
			}
			continue
		}
		if !r.OK() {
			t.Errorf("%+v : %v", c, r.Erreurs())
		}
		if got := contient(r, Avertissement, "seront désactivés"); got != (c.avert != "") {
			t.Errorf("%+v : avertissement de migration = %v", c, got)
		}
	}
}

func TestCompressionStockageInvalide(t *testing.T) {
	f := jobsTest(t, [2]string{"compression: max", "compression: ultra"})
	r := analyser(t, f, nil, false)
	if r.OK() || !contient(r, Erreur, "compression") {
		t.Errorf("compression invalide acceptée : %v", r.Diagnostics)
	}
}

func TestAnciensDefautsRefuses(t *testing.T) {
	base, err := os.ReadFile("testdata/jobs.yaml")
	if err != nil {
		t.Fatal(err)
	}
	cas := []struct{ nom, de, vers, attendu string }{
		{"database à plat", "  database:\n    mode: logique\n    compte_lecture_seule: creer\n", "  mode: logique\n  compte_lecture_seule: creer\n  database:\n", "defauts.database.mode"},
		{"retention à plat", "  files:\n    retention:", "  retention: { quotidiennes: 1 }\n  files:\n    retention:", "defauts.database.retention"},
		{"fichiers renommé", "  files:\n    retention", "  fichiers:\n    retention", "defauts.files"},
		{"stockage dans files", "  files:\n", "  files:\n    stockage: s3-test\n", "defauts.stockage"},
		{"stockage dans database", "  database:\n", "  database:\n    stockage: s3-test\n", "defauts.stockage"},
	}
	for _, c := range cas {
		s := string(base)
		if !strings.Contains(s, c.de) {
			t.Fatalf("%s : motif absent", c.nom)
		}
		_, err := Decoder([]byte(strings.Replace(s, c.de, c.vers, 1)))
		if err == nil || !strings.Contains(err.Error(), c.attendu) || !strings.Contains(err.Error(), "defauts") {
			t.Errorf("%s : refus avec correction attendu (%q) : %v", c.nom, c.attendu, err)
		}
	}
}

func TestDefautsParType(t *testing.T) {
	// valeurs par défaut de files distinctes de celles de database ; surcharge par job ; defauts.files absent
	r := analyser(t, jobsTest(t), nil, false)
	if !r.OK() {
		t.Fatal(r.Erreurs())
	}
	f := jobsTest(t, [2]string{"    check: { grace: 2h }\n  files:", "    check: { grace: 5h }\n  files:"})
	r = analyser(t, f, nil, false)
	nbDB := 0
	for _, j := range r.Plan.Jobs {
		if j.GraceSec == 5*3600 {
			nbDB++
		}
	}
	if nbDB == 0 {
		t.Error("database : la grâce de defauts.database.check doit s'appliquer aux jobs sans surcharge")
	}
	for _, fp := range r.Plan.Fichiers {
		if fp.GraceSec == 5*3600 {
			t.Errorf("files : %s ne doit pas hériter de defauts.database.check", fp.Cle)
		}
		if fp.Cle == "immich-fichiers" && (fp.Retention.Annuelles != 0 || fp.GraceSec != 10800) {
			t.Errorf("files : défauts defauts.files : %+v", fp)
		}
	}
	// defauts.files absent : un job files sans rétention propre est refusé
	f = jobsTest(t, [2]string{"  files:\n    retention: { quotidiennes: 7, hebdomadaires: 4, mensuelles: 3 }\n    check: { grace: 3h }\n    ping: { debut: true }\n", ""})
	r = analyser(t, f, nil, false)
	if r.OK() || !contient(r, Erreur, "rétention") {
		t.Errorf("sans defauts.files, les jobs sans rétention sont refusés : %v", r.Diagnostics)
	}
}

func TestInterrupteurAdopterDepot(t *testing.T) {
	r := analyser(t, jobsTest(t), map[string]string{VarAdopterDepot: "oui"}, false)
	if r.OK() || !contient(r, Erreur, VarAdopterDepot) {
		t.Errorf("valeur invalide : %v", r.Diagnostics)
	}
	r = analyser(t, jobsTest(t), map[string]string{VarAdopterDepot: "true"}, false)
	if !r.OK() || !contient(r, Avertissement, "déjà un dépôt restic") {
		t.Errorf("true : avertissement attendu, sans erreur : %v", r.Diagnostics)
	}
	r = analyser(t, jobsTest(t), nil, false)
	if contient(r, Avertissement, "déjà un dépôt restic") {
		t.Error("absente : aucun avertissement")
	}
}

func TestBucketsParOutil(t *testing.T) {
	cas := []struct{ nom, de, vers, attendu string }{
		{"ancien champ bucket", "buckets: { database: databasus, files: zerobyte }", "bucket: databasus", "buckets"},
		{"même bucket", "files: zerobyte }", "files: databasus }", "chacun leur bucket"},
		{"files manquant", ", files: zerobyte }", " }", "buckets.files"},
		{"files à confirmer", "files: zerobyte }", "files: A_CONFIRMER }", "A_CONFIRMER"},
		{"database manquant", "database: databasus, ", "", "buckets.database"},
	}
	for _, c := range cas {
		b, _ := os.ReadFile("testdata/jobs.yaml")
		if !strings.Contains(string(b), c.de) {
			t.Fatalf("%s : motif absent", c.nom)
		}
		f, err := Decoder([]byte(strings.Replace(string(b), c.de, c.vers, 1)))
		if err != nil {
			if !strings.Contains(err.Error(), c.attendu) {
				t.Errorf("%s : %v", c.nom, err)
			}
			continue
		}
		r := analyser(t, f, nil, false)
		if r.OK() || !contient(r, Erreur, c.attendu) {
			t.Errorf("%s : erreur %q attendue : %v", c.nom, c.attendu, r.Diagnostics)
		}
	}
}

// La stack de l'agent existe : ses dossiers d'état (configuration, cache) ne sont pas des racines, les montages du parent des données le sont.
func TestAgentStackExistanteDossiersDEtat(t *testing.T) {
	depot := t.TempDir()
	err := filepath.Walk(depotTest, func(p string, info os.FileInfo, err error) error {
		if err != nil {
			return err
		}
		rel, _ := filepath.Rel(depotTest, p)
		dest := filepath.Join(depot, rel)
		if info.IsDir() {
			return os.MkdirAll(dest, 0o755)
		}
		b, e := os.ReadFile(p)
		if e != nil {
			return e
		}
		return os.WriteFile(dest, b, 0o644)
	})
	if err != nil {
		t.Fatal(err)
	}
	d := filepath.Join(depot, "src", "project", "backups-agent")
	if err := os.MkdirAll(d, 0o755); err != nil {
		t.Fatal(err)
	}
	compose := `services:
  agent:
    image: ghcr.io/nicotsx/zerobyte-agent:v0.47.1
    environment:
      ZEROBYTE_AGENT_ROOTS: '[{"id":"app-data-headscale","label":"app-data-headscale","path":"/app-data/headscale","allowBackup":true}]'
    volumes:
      - /app-data/backups-agent/config:/var/lib/zerobyte-agent
      - /app-data/backups-agent/cache:/var/cache/zerobyte-agent
      - /app-data/headscale:/app-data/headscale:ro
`
	if err := os.WriteFile(filepath.Join(d, "compose.yaml"), []byte(compose), 0o644); err != nil {
		t.Fatal(err)
	}
	r := Analyser(jobsTest(t), Options{Depot: depot, Env: func(string) (string, bool) { return "", false }})
	if contient(r, Avertissement, "ne déclare pas") || contient(r, Avertissement, "n'existe pas encore") {
		t.Errorf("aucun avertissement attendu : %v", r.Diagnostics)
	}
}

func TestGarageMetaExclutLaBaseVive(t *testing.T) {
	f := jobsTest(t)
	f.Jobs.Files["garage"] = JobFichiers{
		Nom: "Garage", Namespace: "infra", Sources: []string{"data2/garage#garage:/var/lib/garage/meta"},
		Cron: "0 5 * * *", Avant: "garage-meta", Exclure: []string{"*.tmp"}, Check: CheckJob{Slug: "files-garage"},
	}
	r := analyser(t, f, nil, false)
	if !r.OK() {
		t.Fatalf("erreurs : %v", r.Erreurs())
	}
	for _, fp := range r.Plan.Fichiers {
		if fp.Cle == "garage" {
			if len(fp.Exclure) != 2 || fp.Exclure[0] != "*.tmp" || !strings.HasSuffix(fp.Exclure[1], "garage/meta/db.lmdb") {
				t.Errorf("la base vive LMDB doit être exclue d'office : %v", fp.Exclure)
			}
			if len(f.Jobs.Files["garage"].Exclure) != 1 {
				t.Error("la liste du job ne doit pas être modifiée")
			}
			return
		}
	}
	t.Fatal("job garage absent du plan")
}

func TestGarageMetaSansLabelRefuse(t *testing.T) {
	f := jobsTest(t)
	f.Jobs.Files["garage"] = JobFichiers{
		Nom: "Garage", Namespace: "infra", Sources: []string{"data2/immich#immich-server:/usr/src/app/upload"},
		Cron: "0 5 * * *", Avant: "garage-meta", Check: CheckJob{Slug: "files-garage"},
	}
	if r := analyser(t, f, nil, false); r.OK() || !contient(r, Erreur, "garage-meta") {
		t.Errorf("le label garage-meta manquant doit être une erreur : %v", r.Diagnostics)
	}
}

func TestSqliteACHaudSansSidecar(t *testing.T) {
	f := jobsTest(t)
	f.Jobs.Files["sq"] = JobFichiers{
		Nom: "SQLite", Namespace: "infra", Sources: []string{"data2/immich#immich-server:/usr/src/app/upload"},
		Cron: "0 5 * * *", Avant: "sqlite", Check: CheckJob{Slug: "files-sq"},
	}
	r := analyser(t, f, nil, false)
	if !r.OK() {
		t.Fatalf("avant: sqlite n'exige aucun sidecar : %v", r.Erreurs())
	}
	if !contient(r, Info, "copiée à chaud") {
		t.Errorf("information sur la copie à chaud attendue : %v", r.Diagnostics)
	}
}
