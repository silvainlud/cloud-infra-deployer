package writer

import (
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"crypto/x509/pkix"
	"encoding/pem"
	"math/big"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func certPEM(t *testing.T) []byte {
	t.Helper()
	k, _ := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	tpl := &x509.Certificate{SerialNumber: big.NewInt(1), Subject: pkix.Name{CommonName: "test"}, NotBefore: time.Now(), NotAfter: time.Now().Add(time.Hour), IsCA: true, BasicConstraintsValid: true}
	der, err := x509.CreateCertificate(rand.Reader, tpl, tpl, &k.PublicKey, k)
	if err != nil {
		t.Fatal(err)
	}
	return pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
}

func nouveau(t *testing.T) (*Config, string) {
	t.Helper()
	racine := t.TempDir()
	cible := filepath.Join(racine, "dynamic")
	if err := os.MkdirAll(cible, 0o755); err != nil {
		t.Fatal(err)
	}
	n := 0
	return &Config{Cible: cible, Historique: filepath.Join(racine, "dynamic-historique"), HistoriqueMax: 3,
		Maintenant: func() time.Time { n++; return time.Date(2026, 12, 22, 10, 0, n, 0, time.UTC) }}, racine
}

func lot(commit string, f map[string]string) Lot {
	l := Lot{Commit: commit, Fichiers: map[string][]byte{}}
	for k, v := range f {
		l.Fichiers[k] = []byte(v)
	}
	return l
}

func lire(t *testing.T, p string) string {
	t.Helper()
	b, err := os.ReadFile(p)
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func TestNomsRefuses(t *testing.T) {
	for _, nom := range []string{"../x.yml", "a/b.yml", "A.yml", "x.sh", ".x.yml", "x.key", "", strings.Repeat("a", 70) + ".yml", "a..b.yml"} {
		if NomValide(nom) {
			t.Errorf("%q devrait être refusé", nom)
		}
	}
	for _, nom := range []string{"auth.silvain.eu.yml", "private-app.yaml", "ca-pc-perco.crt"} {
		if !NomValide(nom) {
			t.Errorf("%q devrait être accepté", nom)
		}
	}
}

func TestValidation(t *testing.T) {
	ok := "http:\n  middlewares:\n    x:\n      ipAllowList: {}\n"
	cas := map[string]Lot{
		"vide":            {},
		"yaml cassé":      lot("c", map[string]string{"a.yml": "a: [b"}),
		"clé privée":      lot("c", map[string]string{"a.yml": ok + "# -----BEGIN PRIVATE KEY-----"}),
		"crt invalide":    lot("c", map[string]string{"a.crt": "pas un certificat"}),
		"ca absent":       lot("c", map[string]string{"a.yml": "tls:\n  options:\n    m:\n      clientAuth:\n        caFiles:\n          - /traefik/dynamic/absent.crt\n"}),
		"ca hors dossier": lot("c", map[string]string{"a.yml": "tls:\n  options:\n    m:\n      clientAuth:\n        caFiles:\n          - /etc/passwd\n"}),
		"nom piégé":       lot("c", map[string]string{"../a.yml": ok}),
	}
	for nom, l := range cas {
		if err := Valider(l, nil); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
	grand := lot("c", map[string]string{"a.yml": ok + strings.Repeat("#", MaxOctetsFichier)})
	if Valider(grand, nil) == nil {
		t.Error("fichier trop gros accepté")
	}
	if err := Valider(lot("c", map[string]string{"a.yml": ok}), nil); err != nil {
		t.Errorf("lot valide refusé : %v", err)
	}
	// référence résolue dans le lot
	l := lot("c", map[string]string{"a.yml": "tls:\n  options:\n    m:\n      clientAuth:\n        caFiles:\n          - /traefik/dynamic/ca.crt\n"})
	l.Fichiers["ca.crt"] = certPEM(t)
	if err := Valider(l, nil); err != nil {
		t.Errorf("référence au lot refusée : %v", err)
	}
}

func TestPremiereSynchroSauvegardeEtAdopte(t *testing.T) {
	c, _ := nouveau(t)
	manuel := filepath.Join(c.Cible, "manuel.yaml")
	os.WriteFile(manuel, []byte("http: {}\n"), 0o644)
	os.WriteFile(filepath.Join(c.Cible, "a.yml"), []byte("http: {a: 1}\n"), 0o644) // même nom que le dépôt : adopté

	res, err := c.Appliquer(lot("abc123", map[string]string{"a.yml": "http: {a: 2}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	if !res.Premiere || res.Sauvegarde == "" || len(res.Ecrits) != 1 {
		t.Fatalf("résultat inattendu : %+v", res)
	}
	if lire(t, filepath.Join(c.Cible, "a.yml")) != "http: {a: 2}\n" {
		t.Error("a.yml non remplacé")
	}
	if lire(t, manuel) != "http: {}\n" {
		t.Error("fichier manuel touché")
	}
	// la sauvegarde contient TOUT l'existant, fichier manuel compris
	sauv := filepath.Join(c.Historique, res.Sauvegarde, "fichiers")
	if lire(t, filepath.Join(sauv, "manuel.yaml")) != "http: {}\n" || lire(t, filepath.Join(sauv, "a.yml")) != "http: {a: 1}\n" {
		t.Error("sauvegarde incomplète")
	}
}

func TestCollisionRefuseeApresPremiere(t *testing.T) {
	c, _ := nouveau(t)
	if _, err := c.Appliquer(lot("c1", map[string]string{"a.yml": "http: {}\n"})); err != nil {
		t.Fatal(err)
	}
	os.WriteFile(filepath.Join(c.Cible, "b.yml"), []byte("http: {manuel: 1}\n"), 0o644)
	_, err := c.Appliquer(lot("c2", map[string]string{"a.yml": "http: {}\n", "b.yml": "http: {depot: 1}\n"}))
	if err == nil || !strings.Contains(err.Error(), "n'est pas géré") {
		t.Fatalf("collision non refusée : %v", err)
	}
	if lire(t, filepath.Join(c.Cible, "b.yml")) != "http: {manuel: 1}\n" {
		t.Error("fichier manuel écrasé")
	}
}

func TestSuppressionCibleeEtIdempotence(t *testing.T) {
	c, _ := nouveau(t)
	c.Appliquer(lot("c1", map[string]string{"a.yml": "http: {}\n", "b.yml": "http: {b: 1}\n"}))
	manuel := filepath.Join(c.Cible, "manuel.yaml")
	os.WriteFile(manuel, []byte("http: {}\n"), 0o644)

	res, err := c.Appliquer(lot("c2", map[string]string{"a.yml": "http: {}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	if len(res.Supprimes) != 1 || res.Supprimes[0] != "b.yml" || len(res.Inchanges) != 1 || len(res.Ecrits) != 0 {
		t.Fatalf("résultat inattendu : %+v", res)
	}
	if _, err := os.Stat(filepath.Join(c.Cible, "b.yml")); err == nil {
		t.Error("b.yml aurait dû disparaître")
	}
	if _, err := os.Stat(manuel); err != nil {
		t.Error("fichier manuel supprimé")
	}
}

func TestRotationHistorique(t *testing.T) {
	c, _ := nouveau(t)
	for i := 0; i < 6; i++ {
		if _, err := c.Appliquer(lot("c"+string(rune('a'+i)), map[string]string{"a.yml": "http: {v: " + string(rune('0'+i)) + "}\n"})); err != nil {
			t.Fatal(err)
		}
	}
	ids, _ := c.Lister()
	if len(ids) != 3 {
		t.Fatalf("historique = %d, attendu 3 : %v", len(ids), ids)
	}
	if !(ids[0] > ids[1] && ids[1] > ids[2]) {
		t.Error("ordre décroissant attendu")
	}
}

func TestHistoriqueHorsDuDossierSurveille(t *testing.T) {
	c, _ := nouveau(t)
	c.Historique = filepath.Join(c.Cible, "historique")
	if _, err := c.Appliquer(lot("c", map[string]string{"a.yml": "http: {}\n"})); err == nil {
		t.Fatal("historique dans le dossier surveillé accepté")
	}
}

func TestRestauration(t *testing.T) {
	c, _ := nouveau(t)
	os.WriteFile(filepath.Join(c.Cible, "ancien.yaml"), []byte("http: {ancien: 1}\n"), 0o644)
	r1, _ := c.Appliquer(lot("c1", map[string]string{"a.yml": "http: {v: 1}\n"})) // première : sauvegarde avant
	c.Appliquer(lot("c2", map[string]string{"a.yml": "http: {v: 2}\n", "b.yml": "http: {b: 1}\n"}))

	// revenir à l'état d'avant le changement c2 : a.yml v1, pas de b.yml
	ids, _ := c.Lister()
	avantC2 := ids[0]
	res, err := c.Restaurer(avantC2)
	if err != nil || !res.OK {
		t.Fatalf("restauration : %v %+v", err, res)
	}
	if lire(t, filepath.Join(c.Cible, "a.yml")) != "http: {v: 1}\n" {
		t.Error("a.yml non restauré")
	}
	if _, err := os.Stat(filepath.Join(c.Cible, "b.yml")); err == nil {
		t.Error("b.yml aurait dû être retiré")
	}
	// retour à l'état d'avant la toute première synchronisation
	if _, err := c.Restaurer(r1.Sauvegarde); err != nil {
		t.Fatal(err)
	}
	if lire(t, filepath.Join(c.Cible, "ancien.yaml")) != "http: {ancien: 1}\n" {
		t.Error("fichier d'origine non restauré")
	}
	if _, err := os.Stat(filepath.Join(c.Cible, "a.yml")); err == nil {
		t.Error("a.yml (dépôt) aurait dû être retiré")
	}
	if _, err := os.Stat(filepath.Join(c.Cible, NomManifeste)); err == nil {
		t.Error("manifeste aurait dû être retiré (état jamais synchronisé)")
	}
	if _, err := c.Restaurer("../../etc"); err == nil {
		t.Error("identifiant piégé accepté")
	}
}

func TestPasDeFichierTemporaireRestant(t *testing.T) {
	c, _ := nouveau(t)
	os.WriteFile(filepath.Join(c.Cible, ".x.yml.abc.tmp"), []byte("reste"), 0o644)
	if _, err := c.Appliquer(lot("c", map[string]string{"a.yml": "http: {}\n"})); err != nil {
		t.Fatal(err)
	}
	ents, _ := os.ReadDir(c.Cible)
	for _, e := range ents {
		if strings.HasSuffix(e.Name(), ".tmp") {
			t.Errorf("temporaire restant : %s", e.Name())
		}
	}
}

func TestEchecValidationNeToucheRien(t *testing.T) {
	c, _ := nouveau(t)
	_, err := c.Appliquer(lot("c", map[string]string{"a.yml": "a: [b"}))
	if err == nil {
		t.Fatal("erreur attendue")
	}
	if ids, _ := c.Lister(); len(ids) != 0 {
		t.Error("sauvegarde créée malgré l'échec")
	}
	ents, _ := os.ReadDir(c.Cible)
	if len(ents) != 0 {
		t.Error("dossier modifié malgré l'échec")
	}
}
