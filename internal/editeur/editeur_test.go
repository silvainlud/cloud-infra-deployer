package editeur

import (
	"os"
	"path/filepath"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
)

const (
	u1 = "05712bf6-23b8-4713-ac4d-ff3aec11f734"
	u2 = "6a720d1f-8921-4207-a2d3-dc9416b71552"
)

func ec(chemin, valeur string) crons.Ecriture { return crons.Ecriture{Chemin: chemin, Valeur: valeur} }

type cas struct {
	nom       string
	format    string
	entree    string
	ecritures []crons.Ecriture
	modifie   bool
}

const propsBase = `# -- batch
app.job.sync-cards.cron=${SYNC_CARDS_CRON:-}
app.job.sync-cards.healthcheck-uuid=${SYNC_CARDS_HEALTHCHECK_UUID:}

app.job.prices.cron=${SYNC_PRICES_CRON:0 0 6 * * *}
app.job.prices.healthcheck-uuid=aaaaaaaa-0000-4000-8000-000000000000
app.job.news.healthcheck-uuid = ${NEWS_UUID:}   
# app.job.mort.healthcheck-uuid=commenté
spring.http.serviceclient.healthchecks.base-url=${HEALTHCHECKS_BASE_URL:https://ping.example/ping}
`

const envBase = `# configuration
APP_NAME=batch
export HC_PRICES=ancien   # à remplacer
HC_NEWS="entre guillemets"
HC_VIDE=
# HC_COMMENTE=non
`

const yamlBase = `# configuration de l'application
app:
  nom: batch   # nom court
  jobs:
    prices:
      cron: "0 6 * * *"
      healthcheck-uuid: aaaaaaaa-0000-4000-8000-000000000000   # à reprendre
    news:
      healthcheck-uuid: "bbbbbbbb-0000-4000-8000-000000000000"
    liste:
      - un
      - deux

# base de données
db:
  url: jdbc:postgresql://db/app
`

func cas_() []cas {
	return []cas{
		{"properties-remplace-et-ajoute", crons.FormatProperties, propsBase, []crons.Ecriture{
			ec("app.job.prices.healthcheck-uuid", u1), ec("app.job.sync-cards.healthcheck-uuid", u2), ec("app.job.news.healthcheck-uuid", u1), ec("app.job.nouveau.healthcheck-uuid", u2)}, true},
		{"properties-commentaire-pas-une-cle", crons.FormatProperties, propsBase, []crons.Ecriture{ec("app.job.mort.healthcheck-uuid", u1)}, true},
		{"properties-crlf-sans-fin-de-ligne", crons.FormatProperties, "a=1\r\nb=2", []crons.Ecriture{ec("b", u1), ec("c", u2)}, true},
		{"properties-continuation", crons.FormatProperties, "a=1\nb=un \\\n  deux \\\n  trois\nc=3\n", []crons.Ecriture{ec("b", u1)}, true},
		{"properties-derniere-occurrence", crons.FormatProperties, "k=1\nautre=2\nk=3\n", []crons.Ecriture{ec("k", u1)}, true},
		{"properties-fichier-vide", crons.FormatProperties, "", []crons.Ecriture{ec("a.b", u1)}, true},
		{"properties-identique", crons.FormatProperties, "k=" + u1 + "\nj=${J:" + u2 + "}\n", []crons.Ecriture{ec("k", u1), ec("j", u2)}, false},
		{"properties-antislash", crons.FormatProperties, "k=\n", []crons.Ecriture{ec("k", `a\b`)}, true},
		{"dotenv-remplace-et-ajoute", crons.FormatDotenv, envBase, []crons.Ecriture{ec("HC_PRICES", u1), ec("HC_NEWS", u2), ec("HC_VIDE", u1), ec("HC_COMMENTE", u1), ec("NOUVEAU", u2)}, true},
		{"dotenv-sans-fin-de-ligne", crons.FormatDotenv, "A=1", []crons.Ecriture{ec("B", "https://ping.example/ping/"+u1)}, true},
		{"dotenv-valeur-a-proteger", crons.FormatDotenv, "A=1\n", []crons.Ecriture{ec("A", "a b#c")}, true},
		{"dotenv-identique", crons.FormatDotenv, "A=" + u1 + " # c\nB='" + u2 + "'\n", []crons.Ecriture{ec("A", u1), ec("B", u2)}, false},
		{"yaml-remplace-en-ligne", crons.FormatYAML, yamlBase, []crons.Ecriture{ec("app.jobs.prices.healthcheck-uuid", u1), ec("app.jobs.news.healthcheck-uuid", u2)}, true},
		{"yaml-cree-le-chemin", crons.FormatYAML, yamlBase, []crons.Ecriture{ec("app.jobs.prices.hc.url", u1), ec("app.jobs.liste[2]", u2), ec("app.jobs.liste[0]", u1), ec("monitoring.cron.ping", u2)}, true},
		{"yaml-valeur-nulle", crons.FormatYAML, "a:\n  b:\n  c: 1\n", []crons.Ecriture{ec("a.b", u1)}, true},
		{"yaml-intermediaire-nul", crons.FormatYAML, "a:\nz: 1\n", []crons.Ecriture{ec("a.b.c", u1)}, true},
		{"yaml-fichier-vide", crons.FormatYAML, "", []crons.Ecriture{ec("a.b[0].c", u1)}, true},
		{"yaml-seulement-des-commentaires", crons.FormatYAML, "# rien\n", []crons.Ecriture{ec("a.b", u1)}, true},
		{"yaml-valeur-numerique-devient-chaine", crons.FormatYAML, "a:\n  b: 123\n", []crons.Ecriture{ec("a.b", u1)}, true},
		{"yaml-indentation-4", crons.FormatYAML, "a:\n    b:\n        c: 1\n", []crons.Ecriture{ec("a.d", u1)}, true},
		{"yaml-flux", crons.FormatYAML, "a: {b: x, c: y}\n", []crons.Ecriture{ec("a.b", u1)}, true},
		{"yaml-guillemets-simples", crons.FormatYAML, "a: 'x' # c\n", []crons.Ecriture{ec("a", u1)}, true},
		{"yaml-identique", crons.FormatYAML, "a:\n  b: " + u1 + "  # déjà\n  c: \"" + u2 + "\"\n", []crons.Ecriture{ec("a.b", u1), ec("a.c", u2)}, false},
		{"yaml-crlf", crons.FormatYAML, "a:\r\n  b: x\r\n", []crons.Ecriture{ec("a.b", u1)}, true},
	}
}

func TestGolden(t *testing.T) {
	for _, c := range cas_() {
		t.Run(c.nom, func(t *testing.T) {
			sortie, modifie, err := Appliquer(c.format, []byte(c.entree), c.ecritures)
			if err != nil {
				t.Fatal(err)
			}
			if modifie != c.modifie {
				t.Errorf("modifié = %v, %v attendu", modifie, c.modifie)
			}
			if !modifie && string(sortie) != c.entree {
				t.Errorf("sans changement, le contenu doit rester identique :\n%q", sortie)
			}
			golden := filepath.Join("testdata", c.nom+".golden")
			if os.Getenv("UPDATE_GOLDEN") != "" {
				os.MkdirAll("testdata", 0o755)
				os.WriteFile(golden, sortie, 0o644)
			}
			attendu, err := os.ReadFile(golden)
			if err != nil {
				t.Fatalf("golden manquant (UPDATE_GOLDEN=1) : %v", err)
			}
			if string(sortie) != string(attendu) {
				t.Errorf("sortie différente du golden :\n--- obtenu\n%s\n--- attendu\n%s", sortie, attendu)
			}
			// idempotence : une seconde application ne change plus rien
			again, m2, err := Appliquer(c.format, sortie, c.ecritures)
			if err != nil || m2 || string(again) != string(sortie) {
				t.Errorf("non idempotent : modifié=%v err=%v\n%s", m2, err, again)
			}
		})
	}
}

func TestYAMLInvariantsSurLesCommentaires(t *testing.T) {
	sortie, _, err := Appliquer(crons.FormatYAML, []byte(yamlBase), []crons.Ecriture{ec("app.jobs.prices.hc.url", u1), ec("monitoring.ping", u2)})
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range []string{"# configuration de l'application", "# nom court", "# à reprendre", "# base de données"} {
		if !strings.Contains(string(sortie), c) {
			t.Errorf("commentaire perdu : %q\n%s", c, sortie)
		}
	}
	i, j, k := strings.Index(string(sortie), "app:"), strings.Index(string(sortie), "db:"), strings.Index(string(sortie), "monitoring:")
	if !(i < j && j < k) {
		t.Errorf("ordre des clés modifié :\n%s", sortie)
	}
}

func TestRefus(t *testing.T) {
	for nom, c := range map[string]struct {
		format, entree string
		e              crons.Ecriture
	}{
		"yaml parent scalaire":    {crons.FormatYAML, "a: x\n", ec("a.b", u1)},
		"yaml valeur mapping":     {crons.FormatYAML, "a:\n  b: 1\n", ec("a", u1)},
		"yaml valeur séquence":    {crons.FormatYAML, "a: [1]\n", ec("a", u1)},
		"yaml indice trop grand":  {crons.FormatYAML, "a: [1]\n", ec("a[3]", u1)},
		"yaml indice sur mapping": {crons.FormatYAML, "a: {b: 1}\n", ec("a[0]", u1)},
		"yaml deux documents":     {crons.FormatYAML, "a: 1\n---\nb: 2\n", ec("a", u1)},
		"yaml illisible":          {crons.FormatYAML, "a: [\n", ec("a", u1)},
		"yaml alias":              {crons.FormatYAML, "x: &r {b: 1}\na: *r\n", ec("a.b", u1)},
		"valeur avec saut":        {crons.FormatDotenv, "A=1\n", ec("A", "x\ny")},
		"valeur vide":             {crons.FormatProperties, "a=1\n", ec("a", "")},
		"chemin dotenv invalide":  {crons.FormatDotenv, "A=1\n", ec("a.b", u1)},
		"format inconnu":          {"toml", "a=1\n", ec("a", u1)},
	} {
		if _, _, err := Appliquer(c.format, []byte(c.entree), []crons.Ecriture{c.e}); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
}

func TestEcrireConfinementEtDroits(t *testing.T) {
	racine := t.TempDir()
	hors := t.TempDir()
	os.WriteFile(filepath.Join(hors, "secret.properties"), []byte("a=1\n"), 0o600)
	os.MkdirAll(filepath.Join(racine, "src"), 0o755)
	f := filepath.Join(racine, "src", "app.properties")
	os.WriteFile(f, []byte("a=1\n"), 0o640)
	os.Symlink(filepath.Join(hors, "secret.properties"), filepath.Join(racine, "src", "lien.properties"))
	os.Symlink(hors, filepath.Join(racine, "dossier-lien"))
	os.WriteFile(filepath.Join(racine, "gros.properties"), []byte(strings.Repeat("a=1\n", crons.TailleMaxDestination/4+10)), 0o644)

	m, err := Ecrire(racine, "src/app.properties", crons.FormatProperties, []crons.Ecriture{ec("a", u1)})
	if err != nil || !m {
		t.Fatalf("%v %v", m, err)
	}
	if st, _ := os.Stat(f); st.Mode().Perm() != 0o640 {
		t.Errorf("droits : %v", st.Mode())
	}
	if b, _ := os.ReadFile(f); string(b) != "a="+u1+"\n" {
		t.Errorf("%q", b)
	}
	if m, err := Ecrire(racine, "src/app.properties", crons.FormatProperties, []crons.Ecriture{ec("a", u1)}); err != nil || m {
		t.Errorf("seconde écriture : %v %v", m, err)
	}
	for _, rel := range []string{"../x", "/etc/passwd", "src/lien.properties", "dossier-lien/secret.properties", "absent.properties", "src", "gros.properties", "src/../src/app.properties"} {
		if _, err := Ecrire(racine, rel, crons.FormatProperties, []crons.Ecriture{ec("a", u1)}); err == nil {
			t.Errorf("%s : refus attendu", rel)
		}
	}
	if b, _ := os.ReadFile(filepath.Join(hors, "secret.properties")); string(b) != "a=1\n" {
		t.Error("le fichier hors du dépôt a été modifié")
	}
}
