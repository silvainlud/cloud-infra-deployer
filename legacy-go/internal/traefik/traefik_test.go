package traefik

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"errors"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"testing"
	"time"

	"gopkg.in/yaml.v3"

	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
	"github.com/silvainlud/cloud-infra-deployer/internal/writer"
)

const yamlCfg = `
version: 1
projet_coolify: "proj12345678"
environnement: production
image: ghcr.io/silvainlud/traefik-writer:v1.0.0
cibles:
  project: { serveur: "srvproject01" }
  data2: { serveur: "srvdata2000" }
depots: [silvainlud/cloud-infra]
refs: [refs/heads/main]
environnements: [infra-traefik]
workflows: [".github/workflows/sync-traefik.yml@refs/heads/main"]
historique: 3
proxy:
  workflows: [".github/workflows/sync-proxy.yml@refs/heads/main"]
  environnements: [infra-proxy]
  ordre: [data2, project]
  cibles:
    data2: { binds_hote: ["/home/ludwig/ca-pc-perso.crt"] }
    project: { ports: ["8080:8080"] }
`

// faux Coolify : exécute réellement traefik-writer (package writer) sur des dossiers temporaires, un par serveur.
type faux struct {
	mu        sync.Mutex
	racine    string
	services  map[string]*svc
	n         int
	echecCree bool
	sansLogs  bool
	suppr     []string
	bloque    chan struct{} // si non nil, la création attend

	proxyCfg        map[string]string
	statut          map[string]string
	compteEcritures map[string]int
	ecritures       []string
	echecEcriture   bool
}

type svc struct {
	nom, serveur, logs string
}

func (f *faux) dossiers(serveur string) (string, string) {
	return filepath.Join(f.racine, serveur, "dynamic"), filepath.Join(f.racine, serveur, "dynamic-historique")
}

func (f *faux) CreerService(ctx context.Context, s coolify.CreationService) (string, error) {
	if f.bloque != nil {
		<-f.bloque
	}
	if f.echecCree {
		return "", errors.New("coolify en panne")
	}
	var doc struct {
		Services map[string]struct {
			Command     []string          `yaml:"command"`
			Environment map[string]string `yaml:"environment"`
			Volumes     []string          `yaml:"volumes"`
			Image       string            `yaml:"image"`
			NetworkMode string            `yaml:"network_mode"`
		} `yaml:"services"`
	}
	if err := yaml.Unmarshal([]byte(s.Compose), &doc); err != nil {
		return "", err
	}
	w := doc.Services[NomServiceCompose]
	cible, histo := f.dossiers(s.ServeurUUID)
	os.MkdirAll(cible, 0o755)
	cfg := &writer.Config{Cible: cible, Historique: histo, HistoriqueMax: 3}
	var res writer.Resultat
	var err error
	switch w.Command[0] {
	case "appliquer":
		raw, _ := base64.StdEncoding.DecodeString(w.Environment["FICHIERS_B64"])
		var lot writer.Lot
		json.Unmarshal(raw, &lot)
		res, err = cfg.Appliquer(lot)
	case "restaurer":
		res, err = cfg.Restaurer(w.Command[1])
	}
	if err != nil {
		res.OK, res.Erreur = false, err.Error()
	}
	b, _ := json.Marshal(res)
	f.mu.Lock()
	defer f.mu.Unlock()
	f.n++
	uuid := "svc" + strings.Repeat("x", f.n)
	logs := "2026-12-22T10:00:00Z " + string(b) + "\n"
	if f.sansLogs {
		logs = ""
	}
	f.services[uuid] = &svc{nom: s.Nom, serveur: s.ServeurUUID, logs: logs}
	return uuid, nil
}
func (f *faux) EtatService(ctx context.Context, uuid string) (string, error) {
	return "exited:unhealthy", nil
}
func (f *faux) LogsService(ctx context.Context, uuid, sous string, n int) (string, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	s, ok := f.services[uuid]
	if !ok {
		return "", errors.New("404")
	}
	return s.logs, nil
}
func (f *faux) SupprimerService(ctx context.Context, uuid string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	delete(f.services, uuid)
	f.suppr = append(f.suppr, uuid)
	return nil
}
func (f *faux) ListerServices(ctx context.Context) ([]coolify.ServiceInfo, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	var l []coolify.ServiceInfo
	for u, s := range f.services {
		l = append(l, coolify.ServiceInfo{UUID: u, Name: s.nom})
	}
	return l, nil
}

// ---- faux proxy Coolify ----

func (f *faux) LireProxy(ctx context.Context, serveur string) (coolify.EtatProxy, error) {
	f.mu.Lock()
	defer f.mu.Unlock()
	return coolify.EtatProxy{Type: "TRAEFIK", Statut: f.statut[serveur], Configuration: f.proxyCfg[serveur]}, nil
}
func (f *faux) EcrireConfigurationProxy(ctx context.Context, serveur, compose string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if f.echecEcriture && strings.Contains(compose, "traefik:v3.9") == false && f.compteEcritures[serveur] > 0 {
		return errors.New("PUT refusé")
	}
	f.compteEcritures[serveur]++
	f.proxyCfg[serveur] = compose
	f.ecritures = append(f.ecritures, serveur)
	return nil
}
func (f *faux) RedemarrerProxy(ctx context.Context, serveur string) error {
	f.mu.Lock()
	defer f.mu.Unlock()
	if strings.Contains(f.proxyCfg[serveur], "traefik:v3.9") {
		f.statut[serveur] = "exited" // la version « cassée » ne démarre pas
	} else {
		f.statut[serveur] = "running"
	}
	return nil
}

func nouveau(t *testing.T) (*Manager, *faux) {
	t.Helper()
	cfg, err := Decoder([]byte(yamlCfg))
	if err != nil {
		t.Fatal(err)
	}
	f := &faux{racine: t.TempDir(), services: map[string]*svc{}, proxyCfg: map[string]string{}, statut: map[string]string{}, compteEcritures: map[string]int{}}
	m := NewManager(cfg, f, t.TempDir(), slog.New(slog.NewJSONHandler(io.Discard, nil)))
	m.Intervalle = time.Millisecond
	return m, f
}

func attendre(t *testing.T, m *Manager, id string) Operation {
	t.Helper()
	for i := 0; i < 2000; i++ {
		if o, ok := m.Lire(id); ok && o.Etat != EtatEnCours {
			return o
		}
		time.Sleep(2 * time.Millisecond)
	}
	t.Fatal("opération non terminée")
	return Operation{}
}

// demande : mêmes fichiers pour les deux cibles (cas simple) ; demandeParCible pour des lots différents.
func demande(commit string, f map[string]string) Demande {
	return demandeParCible(commit, map[string]map[string]string{"project": f, "data2": f})
}

func demandeParCible(commit string, parCible map[string]map[string]string) Demande {
	d := Demande{Commit: commit, Cibles: map[string]LotCible{}}
	for cible, f := range parCible {
		l := LotCible{Fichiers: map[string][]byte{}}
		for k, v := range f {
			l.Fichiers[k] = []byte(v)
		}
		d.Cibles[cible] = l
	}
	return d
}

func TestSynchroniseLesDeuxCiblesEtSupprimeLeService(t *testing.T) {
	m, f := nouveau(t)
	op, rejeu, err := m.Synchroniser(demande("abc1234", map[string]string{"a.yml": "http: {}\n"}))
	if err != nil || rejeu {
		t.Fatal(err, rejeu)
	}
	o := attendre(t, m, op.ID)
	if o.Etat != EtatReussi {
		t.Fatalf("%+v %+v", o, o.Cibles["project"])
	}
	for _, c := range []string{"srvproject01", "srvdata2000"} {
		cible, _ := f.dossiers(c)
		if b, _ := os.ReadFile(filepath.Join(cible, "a.yml")); string(b) != "http: {}\n" {
			t.Errorf("%s : fichier non posé", c)
		}
	}
	if len(f.services) != 0 || len(f.suppr) != 2 {
		t.Errorf("services restants : %v ; supprimés : %v", f.services, f.suppr)
	}
	for n, c := range o.Cibles {
		if !c.Supprime || c.Resultat == nil || !c.Resultat.Premiere {
			t.Errorf("%s : %+v", n, c)
		}
	}
}

func TestUneSeuleOperationALaFois(t *testing.T) {
	m, f := nouveau(t)
	f.bloque = make(chan struct{})
	op, _, err := m.Synchroniser(demande("c1", map[string]string{"a.yml": "http: {}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	_, _, err = m.Synchroniser(demande("c2", map[string]string{"a.yml": "http: {a: 1}\n"}))
	var occ *ErrOccupe
	if !errors.As(err, &occ) || occ.Actif != op.ID {
		t.Fatalf("409 attendu, obtenu %v", err)
	}
	if _, err := m.Restaurer("project", "20261222T100000Z-abc"); !errors.As(err, &occ) {
		t.Fatalf("restauration concurrente non refusée : %v", err)
	}
	if e := m.EtatVerrou(); e["verrou"] != true || e["operation"] != op.ID {
		t.Errorf("état : %v", e)
	}
	// rejeu identique : renvoie l'opération en cours, pas de 409
	op2, rejeu, err := m.Synchroniser(demande("c1", map[string]string{"a.yml": "http: {}\n"}))
	if err != nil || !rejeu || op2.ID != op.ID {
		t.Fatalf("idempotence : %v %v", rejeu, err)
	}
	close(f.bloque)
	attendre(t, m, op.ID)
	if m.EtatVerrou()["verrou"] != false {
		t.Error("verrou non libéré")
	}
	if _, err := os.Stat(filepath.Join(m.Etat, "traefik.lock")); err == nil {
		t.Error("fichier de verrou restant")
	}
	// après libération, une nouvelle opération est acceptée
	op3, _, err := m.Synchroniser(demande("c3", map[string]string{"a.yml": "http: {b: 2}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	attendre(t, m, op3.ID)
}

func TestVerrouExpireApresLeBail(t *testing.T) {
	m, f := nouveau(t)
	f.bloque = make(chan struct{})
	maintenant := time.Date(2026, 12, 22, 10, 0, 0, 0, time.UTC)
	m.Now = func() time.Time { return maintenant }
	op1, _, err := m.Synchroniser(demande("c1", map[string]string{"a.yml": "http: {}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	if _, _, err := m.Synchroniser(demande("c2", map[string]string{"a.yml": "http: {a: 1}\n"})); err == nil {
		t.Fatal("409 attendu")
	}
	maintenant = maintenant.Add(m.BailSync + time.Second)
	op2, _, err := m.Synchroniser(demande("c2", map[string]string{"a.yml": "http: {a: 1}\n"}))
	if err != nil {
		t.Fatalf("bail expiré mais verrou conservé : %v", err)
	}
	close(f.bloque)
	attendre(t, m, op1.ID)
	attendre(t, m, op2.ID)
}

func TestEchecCreationNeLaissePasDeVerrou(t *testing.T) {
	m, f := nouveau(t)
	f.echecCree = true
	op, _, err := m.Synchroniser(demande("c1", map[string]string{"a.yml": "http: {}\n"}))
	if err != nil {
		t.Fatal(err)
	}
	o := attendre(t, m, op.ID)
	if o.Etat != EtatEchec || !strings.Contains(o.Cibles["project"].Erreur, "création") {
		t.Fatalf("%+v", o.Cibles["project"])
	}
	if m.EtatVerrou()["verrou"] != false {
		t.Error("verrou conservé après échec")
	}
}

func TestValidationRefuseAvantTouteCreation(t *testing.T) {
	m, f := nouveau(t)
	_, _, err := m.Synchroniser(demande("c", map[string]string{"../x.yml": "a: 1\n"}))
	var rq *ErrRequete
	if !errors.As(err, &rq) {
		t.Fatalf("400 attendu : %v", err)
	}
	if _, _, err := m.Synchroniser(demandeParCible("c", map[string]map[string]string{"inconnue": {"a.yml": "a: 1\n"}})); !errors.As(err, &rq) {
		t.Fatalf("cible inconnue acceptée : %v", err)
	}
	if f.n != 0 || m.EtatVerrou()["verrou"] != false {
		t.Error("effet de bord malgré le refus")
	}
}

func TestRestauration(t *testing.T) {
	m, f := nouveau(t)
	for i, c := range []string{"c1", "c2"} {
		op, _, err := m.Synchroniser(demande(c, map[string]string{"a.yml": "http: {v: " + string(rune('1'+i)) + "}\n"}))
		if err != nil {
			t.Fatal(err)
		}
		attendre(t, m, op.ID)
	}
	cible, histo := f.dossiers("srvproject01")
	cfg := &writer.Config{Cible: cible, Historique: histo, HistoriqueMax: 3}
	ids, _ := cfg.Lister()
	// ids[0] = état avant c2 : a.yml v1
	op, err := m.Restaurer("project", ids[0])
	if err != nil {
		t.Fatal(err)
	}
	o := attendre(t, m, op.ID)
	if o.Etat != EtatReussi {
		t.Fatalf("%+v", o.Cibles["project"])
	}
	if b, _ := os.ReadFile(filepath.Join(cible, "a.yml")); string(b) != "http: {v: 1}\n" {
		t.Errorf("a.yml = %q", b)
	}
}

func TestBalayageDesOrphelins(t *testing.T) {
	m, f := nouveau(t)
	f.services["orphelin1"] = &svc{nom: PrefixeService + "project-abc"}
	f.services["autre"] = &svc{nom: "headscale"}
	os.MkdirAll(m.Etat, 0o755)
	os.WriteFile(filepath.Join(m.Etat, "traefik.lock"), []byte("{}"), 0o600)
	if err := m.Recuperer(context.Background()); err != nil {
		t.Fatal(err)
	}
	if _, ok := f.services["orphelin1"]; ok {
		t.Error("orphelin non supprimé")
	}
	if _, ok := f.services["autre"]; !ok {
		t.Error("service étranger supprimé !")
	}
	if _, err := os.Stat(filepath.Join(m.Etat, "traefik.lock")); err == nil {
		t.Error("verrou résiduel conservé")
	}
}

func TestComposeFige(t *testing.T) {
	cfg, _ := Decoder([]byte(yamlCfg))
	y, err := cfg.Compose("appliquer", nil, &writer.Lot{Commit: "c", Fichiers: map[string][]byte{"a.yml": []byte("a: 1\n")}})
	if err != nil {
		t.Fatal(err)
	}
	if strings.Contains(y, "CHOWN") || strings.Contains(y, "SYS_ADMIN") || !strings.Contains(y, "network_mode: none") {
		t.Errorf("capacités ou réseau inattendus :\n%s", y)
	}
	for _, attendu := range []string{DossierHoteDynamique + ":/cible", DossierHoteHistorique + ":/historique", "network_mode: none",
		"no-new-privileges:true", "ghcr.io/silvainlud/traefik-writer:v1.0.0", "read_only: true", "- ALL", "cap_add:", "- DAC_OVERRIDE", "- FOWNER"} {
		if !strings.Contains(y, attendu) {
			t.Errorf("compose sans %q :\n%s", attendu, y)
		}
	}
	if strings.Count(y, "/data/coolify") != 2 {
		t.Error("chemins hôte inattendus")
	}
}

func TestAutorisation(t *testing.T) {
	cfg, _ := Decoder([]byte(yamlCfg))
	ok := &oidc.Claims{Repository: "silvainlud/cloud-infra", Ref: "refs/heads/main", Environment: "infra-traefik",
		JobWorkflowRef: "silvainlud/cloud-infra/.github/workflows/sync-traefik.yml@refs/heads/main"}
	if r, err := cfg.Autoriser(ok); err != nil {
		t.Fatal(r, err)
	}
	for nom, mod := range map[string]func(c *oidc.Claims){
		"dépôt":         func(c *oidc.Claims) { c.Repository = "silvainlud/autre" },
		"ref":           func(c *oidc.Claims) { c.Ref = "refs/heads/dev" },
		"environnement": func(c *oidc.Claims) { c.Environment = "production" },
		"workflow": func(c *oidc.Claims) {
			c.JobWorkflowRef = "silvainlud/cloud-infra/.github/workflows/autre.yml@refs/heads/main"
		},
		"autre dépôt": func(c *oidc.Claims) { c.JobWorkflowRef = "x/y/.github/workflows/sync-traefik.yml@refs/heads/main" },
	} {
		c := *ok
		mod(&c)
		if _, err := cfg.Autoriser(&c); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
}

func TestConfigInvalide(t *testing.T) {
	for nom, y := range map[string]string{
		"latest":           strings.Replace(yamlCfg, "traefik-writer:v1.0.0", "traefik-writer:latest", 1),
		"image tierce":     strings.Replace(yamlCfg, "ghcr.io/silvainlud/traefik-writer:v1.0.0", "docker.io/evil/x:1", 1),
		"clé inconnue":     yamlCfg + "chemin: /etc\n",
		"joker":            strings.Replace(yamlCfg, "refs/heads/main]", "refs/heads/*]", 1),
		"historique":       strings.Replace(yamlCfg, "historique: 3", "historique: 99", 1),
		"serveur dupliqué": strings.Replace(yamlCfg, "srvdata2000", "srvproject01", 1),
	} {
		if _, err := Decoder([]byte(y)); err == nil {
			t.Errorf("%s : refus attendu", nom)
		}
	}
}

func TestExtraireResultat(t *testing.T) {
	logs := "bruit\n2026-12-22T10:00:00Z {\"ok\":false,\"erreur\":\"x\"}\n2026-12-22T10:00:01Z {\"ok\":true,\"sauvegarde\":\"id\"}\n"
	r, ok := ExtraireResultat(logs)
	if !ok || !r.OK || r.Sauvegarde != "id" {
		t.Fatalf("%+v %v", r, ok)
	}
	if _, ok := ExtraireResultat("rien\n"); ok {
		t.Error("résultat inventé")
	}
}

func TestLotsDifferentsParCible(t *testing.T) {
	m, f := nouveau(t)
	op, _, err := m.Synchroniser(demandeParCible("c1", map[string]map[string]string{
		"project": {"private-app.yaml": "http: {p: 1}\n", "dashboard.yaml": "http: {instance: project}\n"},
		"data2":   {"private-app.yaml": "http: {p: 1}\n", "dashboard.yaml": "http: {instance: data2}\n", "auth.silvain.eu.yml": "http: {auth: 1}\n"},
	}))
	if err != nil {
		t.Fatal(err)
	}
	if o := attendre(t, m, op.ID); o.Etat != EtatReussi {
		t.Fatalf("%+v", o.Cibles)
	}
	cp, _ := f.dossiers("srvproject01")
	cd, _ := f.dossiers("srvdata2000")
	if b, _ := os.ReadFile(filepath.Join(cp, "dashboard.yaml")); string(b) != "http: {instance: project}\n" {
		t.Errorf("dashboard project : %q", b)
	}
	if b, _ := os.ReadFile(filepath.Join(cd, "dashboard.yaml")); string(b) != "http: {instance: data2}\n" {
		t.Errorf("dashboard data2 : %q", b)
	}
	if _, err := os.Stat(filepath.Join(cp, "auth.silvain.eu.yml")); err == nil {
		t.Error("fichier propre à data2 posé sur project")
	}
	if _, err := os.Stat(filepath.Join(cd, "auth.silvain.eu.yml")); err != nil {
		t.Error("fichier propre à data2 absent de data2")
	}
	// retrait d'un fichier propre à data2 du dépôt : supprimé sur data2 seulement
	op2, _, err := m.Synchroniser(demandeParCible("c2", map[string]map[string]string{
		"project": {"private-app.yaml": "http: {p: 1}\n", "dashboard.yaml": "http: {instance: project}\n"},
		"data2":   {"private-app.yaml": "http: {p: 1}\n", "dashboard.yaml": "http: {instance: data2}\n"},
	}))
	if err != nil {
		t.Fatal(err)
	}
	o2 := attendre(t, m, op2.ID)
	if len(o2.Cibles["data2"].Resultat.Supprimes) != 1 || len(o2.Cibles["project"].Resultat.Supprimes) != 0 {
		t.Errorf("%+v / %+v", o2.Cibles["data2"].Resultat, o2.Cibles["project"].Resultat)
	}
	// une cible seule peut être synchronisée sans toucher l'autre
	op3, _, err := m.Synchroniser(demandeParCible("c3", map[string]map[string]string{"project": {"private-app.yaml": "http: {p: 2}\n"}}))
	if err != nil {
		t.Fatal(err)
	}
	o3 := attendre(t, m, op3.ID)
	if len(o3.Cibles) != 1 {
		t.Errorf("cibles : %v", o3.Cibles)
	}
	if b, _ := os.ReadFile(filepath.Join(cd, "private-app.yaml")); string(b) != "http: {p: 1}\n" {
		t.Error("data2 modifié par une synchronisation de project seul")
	}
}
