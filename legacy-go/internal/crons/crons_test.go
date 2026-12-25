package crons

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

const exemple = `
version: 1
ressource: riftbound-batch
defauts:
  fuseau: UTC
  grace: 2h
destinations:
  spring:
    fichier: src/main/resources/application.properties
    format: properties
    valeur: uuid
  env:
    fichier: .env.prod
    format: dotenv
crons:
  prices:
    nom: "Prix"
    cron: "0 6 * * *"
    adopter: 05712BF6-23b8-4713-ac4d-ff3aec11f734
    chemins: { spring: app.job.prices.healthcheck-uuid, env: HC_PRICES }
    tags: [batch]
  sync-news:
    nom: "Actualités"
    periode: 1h
    grace: 30m
    canaux: [Email]
    actif: false
`

func racineTest(t *testing.T) string {
	r := t.TempDir()
	os.MkdirAll(filepath.Join(r, "src/main/resources"), 0o755)
	os.WriteFile(filepath.Join(r, "src/main/resources/application.properties"), []byte("a=b\n"), 0o644)
	os.WriteFile(filepath.Join(r, ".env.prod"), []byte("A=b\n"), 0o644)
	return r
}

func valider(t *testing.T, y string, o Options) *Resultat {
	t.Helper()
	f, err := Parse([]byte(y))
	if err != nil {
		t.Fatal(err)
	}
	return Valider(f, o)
}

func messages(r *Resultat) string {
	var s []string
	for _, d := range r.Diagnostics {
		s = append(s, d.String())
	}
	return strings.Join(s, "\n")
}

func TestPlanValide(t *testing.T) {
	r := valider(t, exemple, Options{Racine: racineTest(t), Ressource: "riftbound-batch"})
	if !r.OK() {
		t.Fatal(messages(r))
	}
	p := r.Plan
	if len(p.Crons) != 2 || p.Crons[0].Cle != "prices" || p.Crons[1].Cle != "sync-news" {
		t.Fatalf("crons : %+v", p.Crons)
	}
	a, b := p.Crons[0], p.Crons[1]
	if a.Slug != "riftbound-batch-prices" || a.Fuseau != "UTC" || a.GraceSec != 7200 || a.Cron != "0 6 * * *" || !a.Actif || a.Adopter != "05712bf6-23b8-4713-ac4d-ff3aec11f734" {
		t.Errorf("prices : %+v", a)
	}
	if b.PeriodeSec != 3600 || b.Cron != "" || b.Fuseau != "" || b.GraceSec != 1800 || b.Actif || len(b.Canaux) != 1 {
		t.Errorf("sync-news : %+v", b)
	}
	if got := a.TagsCheck("riftbound-batch"); got != "cloud-infra-crons cron-source:riftbound-batch batch" {
		t.Errorf("tags : %q", got)
	}
	if err := p.Controler(20); err != nil {
		t.Errorf("le plan produit doit passer le contrôle de la gateway : %v", err)
	}
	// l'empreinte est stable et sensible au contenu
	r2 := valider(t, exemple, Options{})
	if r2.Plan.SHA256 != p.SHA256 {
		t.Error("empreinte instable")
	}
	r3 := valider(t, strings.Replace(exemple, `"Prix"`, `"Prix 2"`, 1), Options{})
	if r3.Plan.SHA256 == p.SHA256 {
		t.Error("empreinte insensible au contenu")
	}
}

func TestFuseauParDefautUTC(t *testing.T) {
	r := valider(t, "version: 1\nressource: riftbound-batch\ncrons:\n  a-b:\n    nom: X\n    cron: '0 6 * * *'\n", Options{})
	if !r.OK() {
		t.Fatal(messages(r))
	}
	if r.Plan.Crons[0].Fuseau != "UTC" || r.Plan.Crons[0].GraceSec != 3600 {
		t.Errorf("%+v", r.Plan.Crons[0])
	}
}

func TestRefus(t *testing.T) {
	base := func(cron string) string {
		return "version: 1\nressource: riftbound-batch\ndestinations:\n  d:\n    fichier: .env.prod\n    format: dotenv\ncrons:\n" + cron
	}
	cas := []struct{ nom, yaml, attendu string }{
		{"cron et periode", base("  ab:\n    nom: X\n    cron: '0 6 * * *'\n    periode: 1h\n"), "exclusifs"},
		{"ni cron ni periode", base("  ab:\n    nom: X\n"), "cron ou periode obligatoire"},
		{"quatre champs", base("  ab:\n    nom: X\n    cron: '0 6 * *'\n"), "cinq champs"},
		{"cron six champs (Spring)", base("  ab:\n    nom: X\n    cron: '0 0 6 * * *'\n"), "cinq champs"},
		{"minute hors bornes", base("  ab:\n    nom: X\n    cron: '60 6 * * *'\n"), "hors de 0-59"},
		{"fuseau inconnu", base("  ab:\n    nom: X\n    cron: '0 6 * * *'\n    fuseau: Mars/Olympus\n"), "inconnu"},
		{"fuseau avec periode", base("  ab:\n    nom: X\n    periode: 1h\n    fuseau: UTC\n"), "fuseau n'a pas de sens"},
		{"grace trop courte", base("  ab:\n    nom: X\n    periode: 1h\n    grace: 10s\n"), "entre 1 minute et 7 jours"},
		{"grace trop longue", base("  ab:\n    nom: X\n    periode: 1h\n    grace: 8j\n"), "entre 1 minute et 7 jours"},
		{"clé invalide", base("  A_b:\n    nom: X\n    periode: 1h\n"), "clé invalide"},
		{"destination inconnue", base("  ab:\n    nom: X\n    periode: 1h\n    chemins: { zzz: A }\n"), "destination \"zzz\" inconnue"},
		{"chemin dotenv invalide", base("  ab:\n    nom: X\n    periode: 1h\n    chemins: { d: 'a.b' }\n"), "nom de variable invalide"},
		{"chemin dupliqué", base("  ab:\n    nom: X\n    periode: 1h\n    chemins: { d: A }\n  cd:\n    nom: Y\n    periode: 1h\n    chemins: { d: A }\n"), "déjà utilisé"},
		{"nom dupliqué", base("  ab:\n    nom: X\n    periode: 1h\n  cd:\n    nom: X\n    periode: 1h\n"), "nom déjà utilisé"},
		{"tag réservé", base("  ab:\n    nom: X\n    periode: 1h\n    tags: [cloud-infra-deployer]\n"), "réservé"},
		{"tag source", base("  ab:\n    nom: X\n    periode: 1h\n    tags: ['cron-source:autre']\n"), "réservé"},
		{"URL dans la description", base("  ab:\n    nom: X\n    periode: 1h\n    description: 'voir https://x.y'\n"), "pas d'URL"},
		{"adopter invalide", base("  ab:\n    nom: X\n    periode: 1h\n    adopter: abc\n"), "uuid invalide"},
		{"ressource différente", base("  ab:\n    nom: X\n    periode: 1h\n"), "l'action est configurée"},
	}
	for _, c := range cas {
		t.Run(c.nom, func(t *testing.T) {
			o := Options{}
			if c.nom == "ressource différente" {
				o.Ressource = "autre-ressource"
			}
			r := valider(t, c.yaml, o)
			if r.OK() || r.Plan != nil {
				t.Fatalf("refus attendu : %s", messages(r))
			}
			if !strings.Contains(messages(r), c.attendu) {
				t.Errorf("« %s » attendu dans :\n%s", c.attendu, messages(r))
			}
		})
	}
}

func TestSchemaStrict(t *testing.T) {
	for nom, y := range map[string]string{
		"clé inconnue":      "version: 1\nressource: riftbound-batch\nextra: 1\n",
		"clé inconnue cron": "version: 1\nressource: riftbound-batch\ncrons:\n  ab:\n    nom: X\n    webhook: https://x\n",
		"deux documents":    "version: 1\n---\nversion: 1\n",
		"vide":              "",
	} {
		if _, err := Parse([]byte(y)); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
}

func TestDestinations(t *testing.T) {
	racine := racineTest(t)
	y := func(dest string) string {
		return "version: 1\nressource: riftbound-batch\ndestinations:\n" + dest + "crons:\n  ab:\n    nom: X\n    periode: 1h\n"
	}
	// fichier absent, absolu, avec .., lien sortant
	os.Symlink("/etc/hostname", filepath.Join(racine, "lien"))
	for fichier, attendu := range map[string]string{
		"absent.properties": "introuvable",
		"/etc/passwd":       "absolu",
		"../x":              "..",
		"a/../b":            "non normalisé",
		"lien":              "sort du dépôt",
	} {
		r := valider(t, y("  d:\n    fichier: "+fichier+"\n    format: dotenv\n"), Options{Racine: racine})
		if r.OK() || !strings.Contains(messages(r), attendu) {
			t.Errorf("%s : %q attendu dans %s", fichier, attendu, messages(r))
		}
	}
	// plus de cinq destinations
	var six strings.Builder
	for i := 0; i < 6; i++ {
		six.WriteString("  d" + string(rune('a'+i)) + ":\n    fichier: .env.prod\n    format: dotenv\n")
	}
	if r := valider(t, y(six.String()), Options{}); r.OK() || !strings.Contains(messages(r), "5 au plus") {
		t.Errorf("six destinations : %s", messages(r))
	}
	// destination inutilisée : avertissement seulement ; destinations facultatives
	r := valider(t, y("  d:\n    fichier: .env.prod\n    format: dotenv\n"), Options{Racine: racine})
	if !r.OK() || !strings.Contains(messages(r), "aucun cron ne l'utilise") {
		t.Errorf("avertissement attendu : %s", messages(r))
	}
	if r := valider(t, "version: 1\nressource: riftbound-batch\ncrons:\n  ab:\n    nom: X\n    periode: 1h\n", Options{}); !r.OK() {
		t.Errorf("sans destination : %s", messages(r))
	}
}

func TestControlerRefuseUnPlanFalsifie(t *testing.T) {
	r := valider(t, exemple, Options{})
	altere := func(f func(p *Plan)) error {
		p := *r.Plan
		p.Crons = append([]PlanCron(nil), r.Plan.Crons...)
		f(&p)
		p.SHA256 = p.Calculer() // empreinte recalculée : seul le contenu est en cause
		return p.Controler(20)
	}
	for nom, f := range map[string]func(p *Plan){
		"slug d'une autre ressource": func(p *Plan) { p.Crons[0].Slug = "db-keycloak" },
		"tag réservé":                func(p *Plan) { p.Crons[0].Tags = []string{"cloud-infra-deployer"} },
		"cron à six champs":          func(p *Plan) { p.Crons[0].Cron = "0 0 6 * * *" },
		"url dans le nom":            func(p *Plan) { p.Crons[0].Nom = "http://x" },
		"grâce nulle":                func(p *Plan) { p.Crons[0].GraceSec = 0 },
		"cron et période":            func(p *Plan) { p.Crons[0].PeriodeSec = 60 },
		"fuseau inconnu":             func(p *Plan) { p.Crons[0].Fuseau = "Nulle/Part" },
		"maximum dépassé":            func(p *Plan) { p.Crons = append(p.Crons, p.Crons...) },
		"canal libre":                func(p *Plan) { p.Crons[0].Canaux = []string{"a;b"} },
	} {
		if altere(f) == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
	p := *r.Plan
	p.Ressource = "autre-ressource"
	if p.Controler(20) == nil {
		t.Error("empreinte incorrecte : refus attendu")
	}
	if err := altere(func(p *Plan) { p.Crons = p.Crons[:1] }); err != nil {
		t.Errorf("plan réduit valide : %v", err)
	}
	if err := altere(func(p *Plan) { p.Crons = p.Crons[:1] }); err != nil {
		t.Error(err)
	}
	// maximum de la ressource
	if err := r.Plan.Controler(1); err == nil || !strings.Contains(err.Error(), "maximum") {
		t.Errorf("maximum : %v", err)
	}
}

func TestCibles(t *testing.T) {
	f, _ := Parse([]byte(exemple))
	urls := map[string]string{"prices": "https://ping.example/ping/05712bf6-23b8-4713-ac4d-ff3aec11f734", "sync-news": "https://ping.example/ping/aaaa"}
	c := Cibles(f, urls)
	if len(c) != 2 || c[0].ID != "env" || c[1].ID != "spring" {
		t.Fatalf("%+v", c)
	}
	if e := c[0].Ecritures[0]; e.Chemin != "HC_PRICES" || e.Valeur != urls["prices"] {
		t.Errorf("env : %+v", e)
	}
	if e := c[1].Ecritures[0]; e.Chemin != "app.job.prices.healthcheck-uuid" || e.Valeur != "05712bf6-23b8-4713-ac4d-ff3aec11f734" {
		t.Errorf("spring : %+v", e)
	}
}

func TestExpressionEtDuree(t *testing.T) {
	for _, ok := range []string{"* * * * *", "*/5 * * * *", "0 6 * * 1-5", "0,30 8-18/2 1 JAN MON", "15 6 * * 7"} {
		if err := ValiderExpression(ok); err != nil {
			t.Errorf("%q : %v", ok, err)
		}
	}
	for _, ko := range []string{"", "* * * *", "0 24 * * *", "0 0 0 * *", "0 0 * 13 *", "*/0 * * * *", "5-1 * * * *", "a * * * *", "0  6 * * *", "0 6 * * 8"} {
		if ValiderExpression(ko) == nil {
			t.Errorf("%q : refus attendu", ko)
		}
	}
	for s, d := range map[string]int{"90s": 90, "1h30m": 5400, "2j": 172800, "1j12h": 129600, "6h": 21600} {
		if got, err := ParseDuree(s); err != nil || int(got.Seconds()) != d {
			t.Errorf("%s : %v %v", s, got, err)
		}
	}
	for _, ko := range []string{"", "h", "1", "-5m", "1.5h", "2 h", "1d"} {
		if _, err := ParseDuree(ko); err == nil {
			t.Errorf("%q : refus attendu", ko)
		}
	}
}

func TestSegmentsYAML(t *testing.T) {
	s, err := SegmentsYAML("a.b[0].c[1][2]")
	if err != nil || len(s) != 6 || s[2].Indice != 0 || !s[2].EstIndice || s[4].Indice != 1 || s[5].Indice != 2 {
		t.Fatalf("%+v %v", s, err)
	}
	for _, ko := range []string{"", "a..b", ".a", "a.", "a[", "a[x]", "a b", "[0]", "a.*"} {
		if _, err := SegmentsYAML(ko); err == nil {
			t.Errorf("%q : refus attendu", ko)
		}
	}
}
