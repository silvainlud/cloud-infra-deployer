package config

import (
	"strings"
	"testing"
)

const base = `
version: 1
serveurs:
  project: { coolify: PROJECT }
  data2:   { coolify: DATA2 }
ressources:
  riftbound-api:
    serveur: project
    uuid: "abcdefghijklmnop12345678"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable:
      nom: IMAGE_TAG
      valeur: '^[A-Za-z0-9._-]{1,128}$'
      rollback: true
`

func TestChargerValide_RefsParDefaut(t *testing.T) {
	c, err := Parse([]byte(base))
	if err != nil {
		t.Fatal(err)
	}
	r := c.Ressources["riftbound-api"]
	if len(r.Refs) != 2 || r.Refs[0] != "refs/heads/main" || r.Refs[1] != "refs/heads/master" {
		t.Fatalf("refs par défaut inattendues: %v", r.Refs)
	}
	if r.DelaiDeploiement != 1200 || r.DelaiSante != 600 {
		t.Fatalf("délais par défaut: %d %d", r.DelaiDeploiement, r.DelaiSante)
	}
	if len(c.SHA256) != 64 {
		t.Fatalf("sha256 manquant")
	}
	if !r.Variable.ValeurAcceptee("1.4.2") || r.Variable.ValeurAcceptee("1.4.2\n$(id)") {
		t.Fatal("regex de valeur mal appliquée")
	}
}

func TestRefsExplicitesConservees(t *testing.T) {
	c, err := Parse([]byte(strings.Replace(base, "    environnements:", "    refs: [refs/tags/v*]\n    environnements:", 1)))
	if err != nil {
		t.Fatal(err)
	}
	if got := c.Ressources["riftbound-api"].Refs; len(got) != 1 || got[0] != "refs/tags/v*" {
		t.Fatalf("%v", got)
	}
}

func TestInvalides(t *testing.T) {
	cas := map[string]string{
		"clé inconnue":          strings.Replace(base, "serveur: project", "serveur: project\n    truc: 1", 1),
		"regex non ancrée":      strings.Replace(base, `'^[A-Za-z0-9._-]{1,128}$'`, `'[a-z]+'`, 1),
		"regex début seul":      strings.Replace(base, `'^[A-Za-z0-9._-]{1,128}$'`, `'^[a-z]+'`, 1),
		"regex non compilable":  strings.Replace(base, `'^[A-Za-z0-9._-]{1,128}$'`, `'^([a-z$'`, 1),
		"serveur inconnu":       strings.Replace(base, "serveur: project", "serveur: nulle", 1),
		"dépôt joker":           strings.Replace(base, "silvainlud/riftbound-api", "'*'", 1),
		"dépôt avec joker":      strings.Replace(base, "silvainlud/riftbound-api", "silvainlud/*", 1),
		"dépôt sans owner":      strings.Replace(base, "silvainlud/riftbound-api", "riftbound-api", 1),
		"alias invalide":        strings.Replace(base, "riftbound-api:\n", "Rift_API:\n", 1),
		"alias trop court":      strings.Replace(base, "riftbound-api:\n", "ab:\n", 1),
		"version inconnue":      strings.Replace(base, "version: 1", "version: 2", 1),
		"sans environnement":    strings.Replace(base, "[production]", "[]", 1),
		"sans dépôt":            strings.Replace(base, "[silvainlud/riftbound-api]", "[]", 1),
		"sans variable":         strings.Replace(base, "    variable:\n      nom: IMAGE_TAG\n      valeur: '^[A-Za-z0-9._-]{1,128}$'\n      rollback: true\n", "", 1),
		"nom variable invalide": strings.Replace(base, "IMAGE_TAG", "IMAGE TAG", 1),
		"uuid invalide":         strings.Replace(base, "abcdefghijklmnop12345678", "x y", 1),
		"ref hors refs/":        strings.Replace(base, "    environnements:", "    refs: [main]\n    environnements:", 1),
		"ref joker seule":       strings.Replace(base, "    environnements:", "    refs: ['*']\n    environnements:", 1),
		"délai négatif":         strings.Replace(base, "    environnements:", "    delai_deploiement: -1\n    environnements:", 1),
		"url santé http":        strings.Replace(base, "    environnements:", "    url_sante: http://x.org/h\n    environnements:", 1),
		"alias en double":       base + "  riftbound-api:\n    serveur: project\n",
		"uuid en double":        base + strings.Replace(base[strings.Index(base, "  riftbound-api:"):], "riftbound-api:", "autre-api:", 1),
		"fichier vide":          "",
	}
	for nom, y := range cas {
		if _, err := Parse([]byte(y)); err == nil {
			t.Errorf("%s: attendu une erreur", nom)
		}
	}
}

func TestRefAutorisee(t *testing.T) {
	r := Ressource{Refs: []string{"refs/heads/main", "refs/tags/v*"}}
	for ref, ok := range map[string]bool{
		"refs/heads/main":      true,
		"refs/heads/main2":     false,
		"refs/heads/feature":   false,
		"refs/tags/v1.2.3":     true,
		"refs/tags/x1":         false,
		"refs/pull/1/merge":    false,
		"":                     false,
		"refs/heads/main/../x": false,
	} {
		if got := r.RefAutorisee(ref); got != ok {
			t.Errorf("%q: %v attendu %v", ref, got, ok)
		}
	}
}

func TestFichierExemple(t *testing.T) {
	if _, err := Charger("testdata/valide.yaml"); err != nil {
		t.Fatal(err)
	}
	if _, err := Charger("testdata/absent.yaml"); err == nil {
		t.Fatal("un fichier absent doit être refusé")
	}
}

// Fichier réel du dépôt cloud-infra (copie figée du pilote) : le validateur doit l'accepter.
func TestFichierPiloteCloudInfra(t *testing.T) {
	c, err := Charger("testdata/cloud-infra-pilote.yaml")
	if err != nil {
		t.Fatal(err)
	}
	if c.ServeurUtilise("data2") || !c.ServeurUtilise("project") {
		t.Fatal("seul project est utilisé par le pilote")
	}
}
