package traefik

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
)

func lireTestdata(t *testing.T, nom string) string {
	t.Helper()
	b, err := os.ReadFile(filepath.Join("testdata", nom))
	if err != nil {
		t.Fatal(err)
	}
	return string(b)
}

func gestionnaireProxy(t *testing.T) (*Manager, *faux) {
	m, f := nouveau(t)
	m.DelaiProxy, m.StabiliteProxy = 300*time.Millisecond, 20*time.Millisecond
	f.proxyCfg["srvproject01"] = lireTestdata(t, "project.compose.yaml")
	f.proxyCfg["srvdata2000"] = lireTestdata(t, "data2.compose.yaml")
	f.statut["srvproject01"], f.statut["srvdata2000"] = "running", "running"
	return m, f
}

func TestProxyComposesReelsValides(t *testing.T) {
	cfg, err := Decoder([]byte(yamlCfg))
	if err != nil {
		t.Fatal(err)
	}
	for _, c := range []string{"project", "data2"} {
		if err := cfg.Proxy.ValiderProxy(c, lireTestdata(t, c+".compose.yaml")); err != nil {
			t.Errorf("%s : %v", c, err)
		}
	}
}

func TestProxyValidationRefus(t *testing.T) {
	cfg, _ := Decoder([]byte(yamlCfg))
	base := lireTestdata(t, "project.compose.yaml")
	cas := map[string]string{
		"image latest":             strings.Replace(base, "traefik:v3.8", "traefik:latest", 1),
		"autre image":              strings.Replace(base, "traefik:v3.8", "evil/traefik:v3.8", 1),
		"api insecure":             strings.Replace(base, "--api.insecure=false", "--api.insecure=true", 1),
		"sans fournisseur fichier": strings.Replace(base, "--providers.file.watch=true", "--providers.file.watch=false", 1),
		"port inattendu":           strings.Replace(base, "- '8080:8080'", "- '2375:2375'", 1),
		"volume hôte inconnu":      strings.Replace(base, "- '/var/run/docker.sock:/var/run/docker.sock:ro'", "- '/var/run/docker.sock:/var/run/docker.sock:ro'\n      - '/:/hote:ro'", 1),
		"socket en écriture":       strings.Replace(base, "docker.sock:ro", "docker.sock", 1),
		"privileged":               strings.Replace(base, "    restart: unless-stopped", "    restart: unless-stopped\n    privileged: true", 1),
		"réseau hôte":              strings.Replace(base, "    restart: unless-stopped", "    restart: unless-stopped\n    network_mode: host", 1),
		"secret en clair":          strings.Replace(base, "- '--api.insecure=false'", "- '--api.insecure=false'\n      - '--certificatesresolvers.x.acme.dnschallenge.token=abc'", 1),
		"label traefik":            strings.Replace(base, "- traefik.enable=false", "- traefik.enable=true", 1),
		"deux services":            base + "  autre:\n    image: alpine\n",
		"nom de projet":            strings.Replace(base, "name: coolify-proxy", "name: autre", 1),
		"yaml cassé":               "name: [",
	}
	for nom, c := range cas {
		if err := cfg.Proxy.ValiderProxy("project", c); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
	// le bind de data2 n'est pas permis sur project, et inversement le port 8080 n'est pas permis sur data2
	if err := cfg.Proxy.ValiderProxy("project", lireTestdata(t, "data2.compose.yaml")); err == nil {
		t.Error("compose data2 accepté pour project")
	}
	avec8080 := strings.Replace(lireTestdata(t, "data2.compose.yaml"), "#- '8080:8080'", "- '8080:8080'", 1)
	if err := cfg.Proxy.ValiderProxy("data2", avec8080); err == nil {
		t.Error("port 8080 accepté sur data2")
	}
}

func TestProxyAutorisation(t *testing.T) {
	cfg, _ := Decoder([]byte(yamlCfg))
	ok := &oidc.Claims{Repository: "silvainlud/cloud-infra", Ref: "refs/heads/main", Environment: "infra-proxy",
		JobWorkflowRef: "silvainlud/cloud-infra/.github/workflows/sync-proxy.yml@refs/heads/main"}
	if r, err := cfg.AutoriserProxy(ok); err != nil {
		t.Fatal(r, err)
	}
	// les claims du volet fichiers ne donnent pas accès au proxy, et inversement
	fich := *ok
	fich.Environment, fich.JobWorkflowRef = "infra-traefik", "silvainlud/cloud-infra/.github/workflows/sync-traefik.yml@refs/heads/main"
	if _, err := cfg.AutoriserProxy(&fich); err == nil {
		t.Error("claims fichiers acceptés pour le proxy")
	}
	if _, err := cfg.Autoriser(ok); err == nil {
		t.Error("claims proxy acceptés pour les fichiers")
	}
}

func TestProxyApplicationOrdreSauvegardeEtInchange(t *testing.T) {
	m, f := gestionnaireProxy(t)
	nouvelle := func(c string) string {
		return strings.Replace(lireTestdata(t, c+".compose.yaml"), "traefik:v3.8", "traefik:v3.8.1", 1)
	}
	op, err := m.MettreAJourProxy(DemandeProxy{Commit: "abc1234", Configurations: map[string]string{"project": nouvelle("project"), "data2": nouvelle("data2")}})
	if err != nil {
		t.Fatal(err)
	}
	o := attendre(t, m, op.ID)
	if o.Etat != EtatReussi {
		t.Fatalf("%+v %+v", o.Cibles["data2"], o.Cibles["project"])
	}
	if len(f.ecritures) != 2 || f.ecritures[0] != "srvdata2000" || f.ecritures[1] != "srvproject01" {
		t.Errorf("ordre d'application : %v (data2 d'abord attendu)", f.ecritures)
	}
	for n, c := range o.Cibles {
		if c.Proxy.Etat != ProxyApplique || c.Proxy.Sauvegarde == "" {
			t.Errorf("%s : %+v", n, c.Proxy)
		}
	}
	// sauvegarde de l'ancienne configuration sur disque
	ents, _ := os.ReadDir(filepath.Join(m.Etat, "proxy-historique", "data2"))
	if len(ents) != 1 {
		t.Fatalf("sauvegardes : %v", ents)
	}
	b, _ := os.ReadFile(filepath.Join(m.Etat, "proxy-historique", "data2", ents[0].Name()))
	if string(b) != lireTestdata(t, "data2.compose.yaml") {
		t.Error("la sauvegarde n'est pas l'ancienne configuration")
	}
	// rejeu : identique à l'actuelle → aucune écriture, aucun redémarrage
	avant := len(f.ecritures)
	op2, err := m.MettreAJourProxy(DemandeProxy{Commit: "abc1234", Configurations: map[string]string{"data2": nouvelle("data2")}})
	if err != nil {
		t.Fatal(err)
	}
	o2 := attendre(t, m, op2.ID)
	if o2.Cibles["data2"].Proxy.Etat != ProxyInchange || len(f.ecritures) != avant {
		t.Errorf("%+v, écritures %d→%d", o2.Cibles["data2"].Proxy, avant, len(f.ecritures))
	}
}

func TestProxyRollbackAutomatique(t *testing.T) {
	m, f := gestionnaireProxy(t)
	ancienne := f.proxyCfg["srvdata2000"]
	casse := strings.Replace(ancienne, "traefik:v3.8", "traefik:v3.9", 1) // le faux proxy ne démarre pas avec cette image
	op, err := m.MettreAJourProxy(DemandeProxy{Commit: "c", Configurations: map[string]string{"data2": casse, "project": strings.Replace(lireTestdata(t, "project.compose.yaml"), "traefik:v3.8", "traefik:v3.8.1", 1)}})
	if err != nil {
		t.Fatal(err)
	}
	o := attendre(t, m, op.ID)
	if o.Etat != EtatEchec || o.Cibles["data2"].Proxy.Etat != ProxyAnnule || !strings.Contains(o.Cibles["data2"].Erreur, "restaurée") {
		t.Fatalf("%+v %q", o.Cibles["data2"].Proxy, o.Cibles["data2"].Erreur)
	}
	if f.proxyCfg["srvdata2000"] != ancienne || f.statut["srvdata2000"] != "running" {
		t.Error("ancienne configuration non restaurée")
	}
	// la cible suivante n'a pas été touchée
	if f.compteEcritures["srvproject01"] != 0 || !strings.Contains(o.Cibles["project"].Erreur, "non exécuté") {
		t.Errorf("project modifié malgré l'échec précédent : %+v", o.Cibles["project"])
	}
	if m.EtatVerrou()["verrou"] != false {
		t.Error("verrou conservé")
	}
}

func TestProxyRestaurationImpossibleEstCritique(t *testing.T) {
	m, f := gestionnaireProxy(t)
	f.echecEcriture = true // la 2e écriture (restauration) est refusée
	casse := strings.Replace(f.proxyCfg["srvdata2000"], "traefik:v3.8", "traefik:v3.9", 1)
	op, err := m.MettreAJourProxy(DemandeProxy{Commit: "c", Configurations: map[string]string{"data2": casse}})
	if err != nil {
		t.Fatal(err)
	}
	o := attendre(t, m, op.ID)
	if o.Cibles["data2"].Proxy.Etat != ProxyCritique || !strings.Contains(o.Cibles["data2"].Erreur, "RESTAURATION IMPOSSIBLE") {
		t.Fatalf("%+v %q", o.Cibles["data2"].Proxy, o.Cibles["data2"].Erreur)
	}
	if o.Cibles["data2"].Proxy.Sauvegarde == "" {
		t.Error("la sauvegarde doit être indiquée pour l'intervention manuelle")
	}
}

func TestProxyUneSeuleOperationALaFoisAvecLesFichiers(t *testing.T) {
	m, f := gestionnaireProxy(t)
	f.bloque = make(chan struct{})
	op, _, err := m.Synchroniser(demande("c1", map[string]string{"a.yml": "http: {}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	_, err = m.MettreAJourProxy(DemandeProxy{Commit: "c", Configurations: map[string]string{"data2": strings.Replace(f.proxyCfg["srvdata2000"], "traefik:v3.8", "traefik:v3.8.1", 1)}})
	var occ *ErrOccupe
	if err == nil || !asOccupe(err, &occ) {
		t.Fatalf("409 attendu : %v", err)
	}
	close(f.bloque)
	attendre(t, m, op.ID)
}

func TestProxyRefusSansConfiguration(t *testing.T) {
	cfg, _ := Decoder([]byte(strings.Split(yamlCfg, "proxy:")[0]))
	m := NewManager(cfg, &faux{}, "", nil)
	if _, err := m.MettreAJourProxy(DemandeProxy{Configurations: map[string]string{"data2": "x"}}); err == nil {
		t.Error("volet désactivé accepté")
	}
}

func asOccupe(err error, out **ErrOccupe) bool {
	o, ok := err.(*ErrOccupe)
	if ok {
		*out = o
	}
	return ok
}
