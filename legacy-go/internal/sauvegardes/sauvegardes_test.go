package sauvegardes

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"gopkg.in/yaml.v3"
)

const depotTest = "testdata/depot"

func jobsTest(t *testing.T, modif ...[2]string) *Fichier {
	t.Helper()
	b, err := os.ReadFile("testdata/jobs.yaml")
	if err != nil {
		t.Fatal(err)
	}
	s := string(b)
	for _, m := range modif {
		if !strings.Contains(s, m[0]) {
			t.Fatalf("motif absent du fichier de test : %q", m[0])
		}
		s = strings.Replace(s, m[0], m[1], 1)
	}
	f, err := Decoder([]byte(s))
	if err != nil {
		t.Fatal(err)
	}
	return f
}

func analyser(t *testing.T, f *Fichier, env map[string]string, secrets bool) *Resultat {
	t.Helper()
	return Analyser(f, Options{Depot: depotTest, VerifierSecrets: secrets, Env: func(k string) (string, bool) { v, ok := env[k]; return v, ok }})
}

func contient(r *Resultat, niveau, morceau string) bool {
	for _, d := range r.Diagnostics {
		if d.Niveau == niveau && strings.Contains(d.Message, morceau) {
			return true
		}
	}
	return false
}

func TestFichierValideEtPlan(t *testing.T) {
	r := analyser(t, jobsTest(t), nil, false)
	if !r.OK() {
		t.Fatalf("erreurs inattendues : %v", r.Erreurs())
	}
	jobs := map[string]JobPlan{}
	for _, j := range r.Plan.Jobs {
		jobs[j.Cle] = j
	}
	kp := jobs["keycloak-primary"]
	if kp.Chemin != "reseau" || kp.Hote != "keycloak-database" || kp.Port != 5432 || kp.Base != "keycloak" || kp.Retention.Annuelles != 3 {
		t.Errorf("keycloak-primary : %+v", kp)
	}
	im := jobs["immich"]
	if im.Retention.Quotidiennes != 7 || im.GraceSec != 1800 || im.Base != "immich" {
		t.Errorf("immich (défauts) : %+v", im)
	}
	ks := jobs["keycloak-secondary"]
	if ks.Chemin != "passerelle" || ks.Hote != "100.64.0.42" || ks.Port != 5440 || ks.GraceSec != 7200 {
		t.Errorf("keycloak-secondary : %+v", ks)
	}
	rb := jobs["riftbound-mongodb"]
	if rb.Type != "mongodb" || rb.Port != 5441 || rb.Base != "riftbound" {
		t.Errorf("riftbound-mongodb : %+v (5440 est déjà pris par serve.json, 5441 attendu)", rb)
	}
	if r.Plan.DatabasusURL != "https://databasus.example.test" || r.Plan.HCPingURL != "https://ping.hc.example.test/ping" || r.Plan.HCURL != "https://ping.hc.example.test" {
		t.Errorf("URL déduites : %s %s %s", r.Plan.DatabasusURL, r.Plan.HCPingURL, r.Plan.HCURL)
	}
	if !contient(r, Avertissement, "5499") {
		t.Errorf("redirection non gérée à signaler : %v", r.Diagnostics)
	}
}

func TestErreursDeCoherence(t *testing.T) {
	cas := []struct {
		nom     string
		modif   [][2]string
		attendu string
	}{
		{"service absent", [][2]string{{"data2/immich#postgres", "data2/immich#absent"}}, "service \"absent\" absent"},
		{"stack absente", [][2]string{{"data2/immich#postgres", "data2/nulle#postgres"}}, "aucun compose.yaml"},
		{"type incohérent", [][2]string{{"source: data2/immich#postgres\n      type: postgres", "source: data2/immich#postgres\n      type: mongodb"}}, "incohérent avec l'image"},
		{"autre serveur sans via", [][2]string{{"      source: project/riftbound/mongodb#mongodb\n      type: mongodb\n      via: tailscale-db-backup", "      source: project/riftbound/mongodb#mongodb\n      type: mongodb"}}, "précisez via"},
		{"passerelle inconnue", [][2]string{{"via: tailscale-db-backup\n      cron: \"30 2", "via: inconnue\n      cron: \"30 2"}}, "n'est pas dans l'agent Tailscale"},
		{"rétention absente", [][2]string{{"    retention: { horaires: 24, quotidiennes: 7, hebdomadaires: 4, mensuelles: 3, annuelles: 1 }\n    check", "    check"}}, "rétention absente ou vide"},
		{"rétention vide", [][2]string{{"retention: { horaires: 24, quotidiennes: 10, hebdomadaires: 8, mensuelles: 5, annuelles: 3 }", "retention: { horaires: 0 }"}}, "rétention absente ou vide"},
		{"slug en double", [][2]string{{"slug: db-immich, grace: 30m", "slug: db-keycloak-primary"}}, "déjà utilisé"},
		{"cron invalide", [][2]string{{"\"15 2 * * *\"", "\"75 2 * * *\""}}, "hors des bornes"},
		{"namespace inconnu", [][2]string{{"namespace: media\n      source: data2/immich", "namespace: nulle\n      source: data2/immich"}}, "namespace \"nulle\" non défini"},
		{"stockage inconnu", [][2]string{{"stockage: s3-test\n  fuseau", "stockage: autre\n  fuseau"}}, "stockage \"autre\" non défini"},
		{"pas d'alias db-backup", [][2]string{{"source: data2/immich#postgres", "source: data2/immich#postgres-isole"}}, "n'a pas d'alias sur le réseau db-backup"},
		{"grâce trop courte", [][2]string{{"grace: 30m", "grace: 30s"}}, "inférieure à 1 minute"},
		{"mode physique", [][2]string{{"mode: logique", "mode: physique"}}, "defauts.database.mode"},
		{"direct sans hôte", [][2]string{{"via: tailscale-db-backup\n      cron: \"30 2", "via: direct\n      cron: \"30 2"}}, "serveurs.project.hote"},
		{"base MongoDB absente", [][2]string{{"check: { slug: db-riftbound }\n      base: riftbound\n", "check: { slug: db-riftbound }\n"}}, "base: obligatoire pour MongoDB"},
		{"variable gateway absente", [][2]string{{"  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }\n  neuf: { nom: \"Neuf\" }"}}, "HC_API_KEY_NEUF non déclarée"},
		{"projet_id invalide", [][2]string{{"  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "  media: { nom: \"Multimédia\", healthchecks: { projet_id: \"pas-un-uuid\", canaux: [{ nom: \"Email\" }] } }"}}, "UUID attendu"},
		{"canal A_FOURNIR", [][2]string{{"  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: A_FOURNIR }] } }"}}, "nom exact de l'intégration à fournir"},
		{"canal vide", [][2]string{{"  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"\" }] } }"}}, "canal : nom d'intégration vide"},
		{"A_FOURNIR", [][2]string{{"database: databasus", "database: A_FOURNIR"}}, "A_FOURNIR"},
	}
	for _, c := range cas {
		t.Run(c.nom, func(t *testing.T) {
			r := analyser(t, jobsTest(t, c.modif...), nil, false)
			if r.OK() || !contient(r, Erreur, c.attendu) {
				t.Errorf("erreur %q attendue, obtenu %v", c.attendu, r.Diagnostics)
			}
		})
	}
}

func TestPasserelleNonTailscale(t *testing.T) {
	f := jobsTest(t, [2]string{"service: tailscale-db-backup, serveur", "service: headscale, serveur"})
	r := analyser(t, f, nil, false)
	if !contient(r, Erreur, "n'est pas un nœud Tailscale") {
		t.Errorf("%v", r.Diagnostics)
	}
}

func TestDirectEtAvertissementDetour(t *testing.T) {
	// direct : port publié (54930:5432) + hôte du serveur
	f := jobsTest(t, [2]string{"via: tailscale-db-backup\n      cron: \"30 2", "via: direct\n      cron: \"30 2"}, [2]string{"passerelles:", "serveurs:\n  project: { hote: project.example.test }\npasserelles:"})
	r := analyser(t, f, nil, false)
	if !r.OK() {
		t.Fatalf("%v", r.Erreurs())
	}
	for _, j := range r.Plan.Jobs {
		if j.Cle == "keycloak-secondary" && (j.Chemin != "direct" || j.Hote != "project.example.test" || j.Port != 54930) {
			t.Errorf("direct : %+v", j)
		}
	}
	// direct sans port publié (mongodb de riftbound)
	f = jobsTest(t, [2]string{"via: tailscale-db-backup\n      cron: \"15 3", "via: direct\n      cron: \"15 3"}, [2]string{"passerelles:", "serveurs:\n  project: { hote: project.example.test }\npasserelles:"})
	if r := analyser(t, f, nil, false); !contient(r, Erreur, "ne publie pas le port 27017") {
		t.Errorf("%v", r.Diagnostics)
	}
	// via passerelle sur le serveur de Databasus : avertissement de détour (la passerelle est déclarée sur data2 pour le test)
	f = jobsTest(t, [2]string{"source: data2/immich#postgres\n      type: postgres", "source: data2/immich#postgres\n      type: postgres\n      via: tailscale-db-backup"})
	if r := analyser(t, f, nil, false); !contient(r, Erreur, "est sur le serveur \"project\", la source sur \"data2\"") {
		t.Errorf("%v", r.Diagnostics)
	}
}

func TestSecrets(t *testing.T) {
	f := jobsTest(t)
	r := analyser(t, f, nil, true)
	for _, v := range []string{"DATABASUS_EMAIL", "HC_API_KEY_INFRA", "HC_API_KEY_MEDIA", "S3_S3_TEST_ACCESS_KEY", "S3_S3_TEST_SECRET_KEY", "ZEROBYTE_API_KEY", "RESTIC_S3_TEST_PASSWORD"} {
		if !contient(r, Erreur, v+" absente") {
			t.Errorf("%s doit être signalée : %v", v, r.Erreurs())
		}
	}
	env := map[string]string{"DATABASUS_EMAIL": "x", "DATABASUS_PASSWORD": "x", "S3_S3_TEST_ACCESS_KEY": "x", "S3_S3_TEST_SECRET_KEY": "x", "ZEROBYTE_API_KEY": "x", "RESTIC_S3_TEST_PASSWORD": "x"}
	for _, ns := range []string{"INFRA", "MEDIA"} {
		env["HC_API_KEY_"+ns] = "x"
	}
	for _, j := range []string{"KEYCLOAK_PRIMARY", "KEYCLOAK_SECONDARY", "IMMICH", "RIFTBOUND_MONGODB"} {
		env["DBADMIN_"+j+"_USER"], env["DBADMIN_"+j+"_PASSWORD"] = "x", "x"
	}
	if r := analyser(t, f, env, true); !r.OK() {
		t.Errorf("avec tous les secrets : %v", r.Erreurs())
	}
	for _, d := range r.Diagnostics {
		if strings.Contains(d.Message, "valeur") {
			t.Errorf("un diagnostic ne doit jamais contenir de valeur : %s", d)
		}
	}
}

func TestCleInconnueRefusee(t *testing.T) {
	if _, err := Decoder([]byte("version: 1\nport: 5432\n")); err == nil {
		t.Error("une clé inconnue (port) doit être refusée")
	}
}

func TestVerrouEtServeStables(t *testing.T) {
	f := jobsTest(t)
	r1 := analyser(t, f, nil, false)
	verrou := r1.Verrou
	if verrou.Passerelles["tailscale-db-backup"]["keycloak-secondary"] != 5440 {
		t.Fatalf("verrou : %+v", verrou)
	}
	// le verrou est repris : même si l'ordre ou l'ensemble des jobs change, les ports ne bougent pas
	r3 := Analyser(f, Options{Depot: depotTest, Verrou: &Verrou{Version: 1, Passerelles: map[string]map[string]int{"tailscale-db-backup": {"riftbound-mongodb": 5440}}}})
	for _, j := range r3.Plan.Jobs {
		if j.Cle == "riftbound-mongodb" && j.Port != 5440 {
			t.Errorf("le verrou doit l'emporter : %+v", j)
		}
		if j.Cle == "keycloak-secondary" && j.Port == 5440 {
			t.Errorf("port déjà pris dans le verrou : %+v", j)
		}
	}
	// serve.json : redirections gérées fusionnées, autres conservées, rendu stable
	p := r1.Plan.Passerelles[0]
	existant, _ := os.ReadFile(filepath.Join(depotTest, filepath.FromSlash(p.FichierServe)))
	a, err := RendreServe(existant, p)
	if err != nil {
		t.Fatal(err)
	}
	b, _ := RendreServe(a, p)
	if string(a) != string(b) {
		t.Errorf("rendu non idempotent :\n%s\n%s", a, b)
	}
	for _, v := range []string{`"5440": { "TCPForward": "keycloak-postgres:5432" }`, `"5441": { "TCPForward": "riftbound-database:27017" }`, `"5499": { "TCPForward": "autre:1234" }`} {
		if !strings.Contains(string(a), v) {
			t.Errorf("%s absent de :\n%s", v, a)
		}
	}
}

func TestControleBackupsMD(t *testing.T) {
	f := jobsTest(t)
	r := analyser(t, f, nil, false)
	ControlerBackupsMD(r, f, depotTest)
	if !contient(r, Avertissement, "db-autre") {
		t.Errorf("base de BACKUPS.md sans job : %v", r.Diagnostics)
	}
	if !contient(r, Avertissement, "db-keycloak-secondary") {
		t.Errorf("job absent de BACKUPS.md : %v", r.Diagnostics)
	}
}

func TestValiderCron(t *testing.T) {
	for _, ok := range []string{"0 2 * * *", "*/15 0-6 1,15 * 1-5", "30 2 * * 0"} {
		if err := ValiderCron(ok); err != nil {
			t.Errorf("%q : %v", ok, err)
		}
	}
	for _, ko := range []string{"", "0 2 * *", "60 2 * * *", "0 24 * * *", "a b c d e", "*/0 * * * *", "5-1 * * * *"} {
		if ValiderCron(ko) == nil {
			t.Errorf("%q devrait être refusé", ko)
		}
	}
}

func TestBaseDifferenteDuCompose(t *testing.T) {
	r := analyser(t, jobsTest(t, [2]string{"check: { slug: db-immich, grace: 30m }\n      base: immich", "check: { slug: db-immich, grace: 30m }\n      base: autre"}), nil, false)
	if !r.OK() || !contient(r, Avertissement, `base: "autre" diffère du nom trouvé dans le compose ("immich")`) {
		t.Errorf("%v", r.Diagnostics)
	}
}

func TestNamespacesExplicitesEtCanaux(t *testing.T) {
	f := jobsTest(t, [2]string{"  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "  media: { nom: \"Multimédia\", healthchecks: { projet: \"HC Media\", canaux: [{ nom: \"Astreinte\", type: email }] }, databasus: { workspace: \"Photos\" } }"})
	r := analyser(t, f, nil, false)
	if !r.OK() {
		t.Fatalf("%v", r.Diagnostics)
	}
	for _, n := range r.Plan.Namespaces {
		if n.Cle == "media" && (n.Workspace != "Photos" || n.ProjetHC != "HC Media") {
			t.Errorf("namespace media : %+v", n)
		}
		if n.Cle == "infra" && n.Workspace != n.Nom {
			t.Errorf("workspace par défaut = nom : %+v", n)
		}
	}
	for _, j := range r.Plan.Jobs {
		want := CanalAlerte{Nom: "Email", Type: "email"} // type « email » par défaut
		if j.Namespace == "media" {
			want = CanalAlerte{Nom: "Astreinte", Type: "email"}
		}
		if len(j.Canaux) != 1 || j.Canaux[0] != want {
			t.Errorf("%s : canaux %v, attendu %v", j.Cle, j.Canaux, want)
		}
	}
	if !contient(r, Info, "variables attendues : HC_API_KEY_MEDIA ; canaux d'alerte : « Astreinte » (email)") {
		t.Errorf("ligne par namespace : %v", r.Diagnostics)
	}
	// avec --secrets : présence indiquée, jamais la valeur
	env := map[string]string{"HC_API_KEY_MEDIA": "valeur-secrete"}
	r = analyser(t, f, env, true)
	if !contient(r, Info, "HC_API_KEY_INFRA : absente") {
		t.Errorf("présence : %v", r.Diagnostics)
	}
	for _, d := range r.Diagnostics {
		if strings.Contains(d.Message, "valeur-secrete") {
			t.Errorf("valeur affichée : %v", d)
		}
	}
}

func TestBasePostgresParDefaut(t *testing.T) {
	r := analyser(t, jobsTest(t, [2]string{"check: { slug: db-immich, grace: 30m }\n      base: immich", "check: { slug: db-immich, grace: 30m }"}), nil, false)
	if !r.OK() {
		t.Fatalf("%v", r.Diagnostics)
	}
	for _, j := range r.Plan.Jobs {
		if j.Cle == "immich" && j.Base != "postgres" {
			t.Errorf("base par défaut : %q", j.Base)
		}
	}
	if !contient(r, Avertissement, `base: "postgres" diffère du nom trouvé dans le compose ("immich")`) {
		t.Errorf("le compose indique une autre base : %v", r.Diagnostics)
	}
}

func TestIdentifiantsParConvention(t *testing.T) {
	res := analyser(t, jobsTest(t), nil, false)
	if !res.OK() {
		t.Fatalf("%v", res.Erreurs())
	}
	for _, j := range res.Plan.Jobs {
		id := j.Identifiants
		if len(id.MotDePasse) == 0 || len(id.Utilisateur) == 0 {
			t.Errorf("%s : candidats vides %+v", j.Cle, id)
		}
		switch j.Type {
		case "postgres":
			if id.Utilisateur[0] != "POSTGRES_USER" || id.UtilisateurDeclare == "" {
				t.Errorf("%s : %+v", j.Cle, id)
			}
		case "mongodb":
			if id.Utilisateur[0] != "MONGO_INITDB_ROOT_USERNAME" || id.MotDePasse[0] != "MONGO_INITDB_ROOT_PASSWORD" {
				t.Errorf("%s : %+v", j.Cle, id)
			}
		}
	}
}

func TestIdentifiantsSurcharge(t *testing.T) {
	f := jobsTest(t)
	j := f.Jobs.Database["immich"]
	j.Identifiants = &Identifiants{Utilisateur: "MON_USER", MotDePasse: "MON_MDP"}
	f.Jobs.Database["immich"] = j
	res := analyser(t, f, nil, false)
	for _, p := range res.Plan.Jobs {
		if p.Cle == "immich" && (len(p.Identifiants.Utilisateur) != 1 || p.Identifiants.Utilisateur[0] != "MON_USER" || p.Identifiants.MotDePasse[0] != "MON_MDP") {
			t.Errorf("surcharge ignorée : %+v", p.Identifiants)
		}
	}
	j.Identifiants = &Identifiants{Utilisateur: "mauvais nom"}
	f.Jobs.Database["immich"] = j
	if res := analyser(t, f, nil, false); res.OK() {
		t.Error("nom de variable invalide accepté")
	}
}

func TestLienCoolify(t *testing.T) {
	res := analyser(t, jobsTest(t), nil, false)
	if !res.OK() {
		t.Fatalf("%v", res.Erreurs())
	}
	for _, j := range res.Plan.Jobs {
		if len(j.Identifiants.Ressources) != 1 || !strings.HasPrefix(j.Identifiants.Ressources[0].UUID, "test-uuid-") {
			t.Errorf("%s : %+v", j.Cle, j.Identifiants.Ressources)
		}
	}
	// lien absent : message clair
	d := t.TempDir()
	if err := os.MkdirAll(filepath.Join(d, "src", "data2", "a", "b"), 0o755); err != nil {
		t.Fatal(err)
	}
	if _, err := LireLien(d, "data2", "a/b"); err == nil || !strings.Contains(err.Error(), "lancez l'outil local") {
		t.Errorf("%v", err)
	}
	ecrire := func(rel, contenu string) {
		if err := os.WriteFile(filepath.Join(d, "src", "data2", filepath.FromSlash(rel), NomLienCoolify), []byte(contenu), 0o600); err != nil {
			t.Fatal(err)
		}
	}
	entete := "version: 1\nserveur: data2\ncoolify: data2\nprojet: { nom: P, uuid: proj-0001 }\nenvironnement: { nom: production, uuid: env-00001 }\n"
	// lien dans le dossier parent, clé = chemin relatif
	ecrire("a", entete+"ressources:\n  b: { uuid: abcdef123, type: service, nom: b }\n")
	if r, err := LireLien(d, "data2", "a/b"); err != nil || r.UUID != "abcdef123" || r.Type != "service" {
		t.Errorf("%+v %v", r, err)
	}
	if _, err := LireLien(d, "data2", "a/c"); err == nil || !strings.Contains(err.Error(), "sans entrée") {
		t.Errorf("entrée manquante : %v", err)
	}
	for nom, contenu := range map[string]string{
		"version": strings.Replace(entete, "version: 1", "version: 2", 1) + "ressources:\n  b: { uuid: abcdef123, type: service, nom: b }\n",
		"type":    entete + "ressources:\n  b: { uuid: abcdef123, type: x, nom: b }\n",
		"uuid":    entete + "ressources:\n  b: { uuid: a b, type: service, nom: b }\n",
		"secret":  entete + "token: secret\nressources:\n  b: { uuid: abcdef123, type: service, nom: b }\n",
		"serveur": strings.Replace(entete, "serveur: data2", "serveur: project", 1) + "ressources:\n  b: { uuid: abcdef123, type: service, nom: b }\n",
		"cle":     entete + "ressources:\n  ../b: { uuid: abcdef123, type: service, nom: b }\n",
	} {
		ecrire("a", contenu)
		if _, err := LireLien(d, "data2", "a/b"); err == nil {
			t.Errorf("%s accepté", nom)
		}
	}
}

func TestExempleDeLienCoolify(t *testing.T) {
	l, err := lireFichierLien("../../../docs/exemples/coolify-lien.yaml")
	if err != nil || len(l.Ressources) != 2 {
		t.Fatalf("%+v %v", l, err)
	}
}

func TestCanauxFacultatifs(t *testing.T) {
	// clé absente : avertissement, pas d'erreur, canaux non définis (les canaux d'un check existant ne sont pas touchés)
	f := jobsTest(t, [2]string{"description: \"Infra\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "description: \"Infra\" }"})
	r := analyser(t, f, nil, false)
	if !r.OK() || !contient(r, Avertissement, "aucun canal d'alerte : les échecs ne seront pas notifiés") {
		t.Fatalf("%v", r.Diagnostics)
	}
	for _, j := range r.Plan.Jobs {
		if j.Namespace == "infra" && (j.CanauxDefinis || len(j.Canaux) != 0) {
			t.Errorf("%s : %+v", j.Cle, j)
		}
		if j.Namespace == "media" && (!j.CanauxDefinis || len(j.Canaux) != 1) {
			t.Errorf("%s : canaux du namespace media perdus", j.Cle)
		}
	}
	// liste vide explicite : définie, vide, avec avertissement (les canaux seront retirés)
	f = jobsTest(t, [2]string{"description: \"Infra\", healthchecks: { canaux: [{ nom: \"Email\" }] } }", "description: \"Infra\", healthchecks: { canaux: [] } }"})
	r = analyser(t, f, nil, false)
	if !r.OK() || !contient(r, Avertissement, "liste vide : les canaux du check seront retirés") {
		t.Fatalf("%v", r.Diagnostics)
	}
	for _, j := range r.Plan.Jobs {
		if j.Namespace == "infra" && (!j.CanauxDefinis || len(j.Canaux) != 0) {
			t.Errorf("%s : %+v", j.Cle, j)
		}
	}
}

func TestStockageStylePathParDefaut(t *testing.T) {
	var s struct {
		A Stockage `yaml:"a"`
		B Stockage `yaml:"b"`
		C Stockage `yaml:"c"`
	}
	if err := yaml.Unmarshal([]byte("a: {type: s3}\nb: {type: s3, path_style: false}\nc: {type: s3, path_style: true}\n"), &s); err != nil {
		t.Fatal(err)
	}
	if !s.A.StylePath() || s.B.StylePath() || !s.C.StylePath() {
		t.Errorf("défaut = path ; false explicite = virtual-hosted : %v %v %v", s.A.StylePath(), s.B.StylePath(), s.C.StylePath())
	}
}

func TestCanalIDValidation(t *testing.T) {
	const id = "5dff4735-f074-4b4d-857e-acf758def289"
	media := "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ nom: \"Email\" }] } }"
	avec := func(canal string) *Resultat {
		f := jobsTest(t, [2]string{media, "  media: { nom: \"Multimédia\", healthchecks: { canaux: [" + canal + "] } }"})
		return analyser(t, f, map[string]string{}, false)
	}
	if r := avec("{ id: " + id + ", type: email }"); contient(r, Erreur, "canal") {
		t.Errorf("id sans nom refusé : %v", r.Erreurs())
	}
	if r := avec("{ id: pas-un-uuid, type: email }"); !contient(r, Erreur, "UUID attendu") {
		t.Errorf("uuid invalide accepté : %v", r.Diagnostics)
	}
	// même id dans deux namespaces : un canal appartient à un seul projet
	f := jobsTest(t, [2]string{media, "  media: { nom: \"Multimédia\", healthchecks: { canaux: [{ id: " + id + " }] } }"},
		[2]string{"healthchecks: { canaux: [{ nom: \"Email\" }] } }", "healthchecks: { canaux: [{ id: " + id + " }] } }"})
	if r := analyser(t, f, map[string]string{}, false); !contient(r, Erreur, "un seul projet") {
		t.Errorf("même id dans deux namespaces accepté : %v", r.Diagnostics)
	}
}

// Une réplique sauvegardée n'est signalée que si elle est la seule sauvegarde de la base (aucun dump d'un primaire dans la même stack).
func TestReplicaSauvegardeeAvecPrimaire(t *testing.T) {
	entete := "## data2.silvain.eu\n\n| Stack | Chemin | Contenu | Type | Outil | Cron | Rétention | Check | Manque |\n|---|---|---|---|---|---|---|---|---|\n"
	primaire := "| keycloak/database | `/a` | primaire | base de données | DB | `0 2 * * *` | 7 | `db-keycloak-primary` | |\n"
	replique := "| keycloak/database | `/b` | réplique | base de données (réplique) | DB via la passerelle | `30 2 * * *` | 7 | `db-keycloak-secondary` | |\n"
	for _, c := range []struct {
		nom, lignes string
		avertit     bool
	}{{"réplique seule", replique, true}, {"réplique avec primaire", primaire + replique, false}} {
		d := t.TempDir()
		if err := os.WriteFile(filepath.Join(d, "BACKUPS.md"), []byte(entete+c.lignes), 0o644); err != nil {
			t.Fatal(err)
		}
		f := jobsTest(t)
		r := analyser(t, f, nil, false)
		ControlerBackupsMD(r, f, d)
		if got := contient(r, Avertissement, "réplique déclarée comme seule sauvegarde"); got != c.avertit {
			t.Errorf("%s : avertissement %v attendu %v : %v", c.nom, got, c.avertit, r.Diagnostics)
		}
	}
}
