package sauvegardes

import (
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
	if p.Planning != "media/Paperless : documents" || p.Volume != "cloud-infra/local/hdd" || len(p.Sources) != 3 || len(p.IncludePaths) != 3 {
		t.Errorf("paperless (3 sources = 1 tâche) : %+v", p)
	}
	if p.Retention.Quotidiennes != 14 || p.Retention.Hebdomadaires != 0 || p.GraceSec != 14400 {
		t.Errorf("paperless : rétention propre et grace : %+v", p)
	}
	im := par["immich-fichiers"]
	if im.Retention.Quotidiennes != 7 || im.Retention.Hebdomadaires != 4 || im.IncludePaths[0] != "app-data/immich/library" {
		t.Errorf("immich : défauts et chemin relatif : %+v", im)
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
	if !contient(r, Avertissement, "RACINE du bucket") {
		t.Errorf("avertissement préfixe S3 attendu : %v", r.Diagnostics)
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
