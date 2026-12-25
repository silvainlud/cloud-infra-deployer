package synccrons

import (
	"context"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/crons"
	"github.com/silvainlud/cloud-infra-deployer/internal/fakehc"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
)

const cle = "HC-KEY"

type banc struct {
	t  *testing.T
	f  *fakehc.Fake
	hc *healthchecks.Client
}

func nouveau(t *testing.T) *banc {
	f := fakehc.New(cle)
	s := httptest.NewServer(f)
	t.Cleanup(s.Close)
	return &banc{t: t, f: f, hc: healthchecks.New(s.URL, cle)}
}

func plan(t *testing.T, yaml string) *crons.Plan {
	t.Helper()
	f, err := crons.Parse([]byte(yaml))
	if err != nil {
		t.Fatal(err)
	}
	r := crons.Valider(f, crons.Options{})
	if !r.OK() {
		t.Fatalf("plan de test invalide : %v", r.Diagnostics)
	}
	return r.Plan
}

const deux = `
version: 1
ressource: batch
crons:
  prices:
    nom: Prix
    cron: "0 6 * * *"
    grace: 2h
  news:
    nom: Actualités
    periode: 1h
    grace: 30m
`

func (b *banc) sync(p *crons.Plan, dry, supprimer bool) (*Rapport, error) {
	b.t.Helper()
	return Synchroniser(context.Background(), b.hc, p, Options{DryRun: dry, SupprimerOrphelins: supprimer, PingBase: "https://ping.example/ping", Maximum: 20, Op: "op1"})
}

func etats(r *Rapport) string {
	var o []string
	for _, e := range r.Elements {
		o = append(o, e.Cle+"="+e.Etat)
	}
	return strings.Join(o, " ")
}

func TestCreationSimulationEtIdempotence(t *testing.T) {
	b := nouveau(t)
	p := plan(t, deux)
	r, err := b.sync(p, true, true)
	if err != nil || etats(r) != "news=cree prices=cree" || len(b.f.Checks(cle)) != 0 {
		t.Fatalf("simulation : %v %v (%d checks)", etats(r), err, len(b.f.Checks(cle)))
	}
	for _, e := range r.Elements {
		if e.URLPing != "" {
			t.Error("pas d'URL en simulation")
		}
	}
	r, err = b.sync(p, false, true)
	if err != nil || etats(r) != "news=cree prices=cree" {
		t.Fatalf("application : %v %v", etats(r), err)
	}
	cks := b.f.Checks(cle)
	if len(cks) != 2 {
		t.Fatalf("%d checks", len(cks))
	}
	by := map[string]fakehc.Check{}
	for _, c := range cks {
		by[c.Slug] = c
	}
	prix, news := by["batch-prices"], by["batch-news"]
	if prix.Schedule != "0 6 * * *" || prix.Tz != "UTC" || prix.Grace != 7200 || prix.Tags != "cloud-infra-crons cron-source:batch" || prix.Name != "Prix" {
		t.Errorf("prices : %+v", prix)
	}
	if news.Timeout != 3600 || news.Schedule != "" || news.Grace != 1800 {
		t.Errorf("news : %+v", news)
	}
	if prix.Channels == "" || prix.Channels != news.Channels {
		t.Errorf("canaux par défaut = tous ceux du projet : %q", prix.Channels)
	}
	for _, e := range r.Elements {
		if !strings.HasPrefix(e.URLPing, "https://ping.example/ping/00000000-0000-4000-8000-") {
			t.Errorf("url : %q", e.URLPing)
		}
	}
	// seconde exécution : rien ne change, mêmes URL
	r2, err := b.sync(p, false, true)
	if err != nil || etats(r2) != "news=inchange prices=inchange" {
		t.Fatalf("idempotence : %v %v", etats(r2), err)
	}
	for i := range r.Elements {
		if r.Elements[i].URLPing != r2.Elements[i].URLPing {
			t.Error("l'URL de ping doit être stable")
		}
	}
	// une modification met à jour le même check
	p2 := plan(t, strings.Replace(deux, "grace: 2h", "grace: 3h", 1))
	r3, err := b.sync(p2, false, true)
	if err != nil || etats(r3) != "news=inchange prices=mis_a_jour" || r3.Elements[1].Detail != "grace" || len(b.f.Checks(cle)) != 2 {
		t.Fatalf("mise à jour : %v %v %+v", etats(r3), err, r3.Elements)
	}
	if r3.Elements[1].URLPing != r.Elements[1].URLPing {
		t.Error("UUID stable à la mise à jour")
	}
}

func TestCleVersCronSansURLDansLeRapportAssaini(t *testing.T) {
	b := nouveau(t)
	r, _ := b.sync(plan(t, deux), false, true)
	if strings.Contains(strings.Join([]string{r.SansURL().Compte()}, ""), "ping") {
		t.Error("compte")
	}
	for _, e := range r.SansURL().Elements {
		if e.URLPing != "" {
			t.Error("SansURL doit retirer les URL")
		}
	}
	if r.Elements[0].URLPing == "" {
		t.Error("l'original doit garder ses URL")
	}
}

func TestPurge(t *testing.T) {
	b := nouveau(t)
	trois := deux + "  trois:\n    nom: Trois\n    periode: 2h\n  quatre:\n    nom: Quatre\n    periode: 3h\n"
	if _, err := b.sync(plan(t, trois), false, true); err != nil {
		t.Fatal(err)
	}
	// des checks qui ne sont pas à nous : sauvegardes, autre ressource, créé à la main
	for _, s := range []healthchecks.Spec{
		{Name: "db", Slug: "db-keycloak", Tags: "cloud-infra-deployer databasus infra", Schedule: "0 2 * * *", Tz: "UTC", GraceSec: 600},
		{Name: "autre", Slug: "autre-x", Tags: "cloud-infra-crons cron-source:autre", TimeoutSec: 3600, GraceSec: 600},
		{Name: "main", Slug: "main", Tags: "perso", TimeoutSec: 3600, GraceSec: 600},
		{Name: "sans slug", Tags: "", TimeoutSec: 3600, GraceSec: 600},
	} {
		if _, _, err := b.hc.Upsert(context.Background(), s); err != nil {
			t.Fatal(err)
		}
	}
	avant := len(b.f.Checks(cle))
	// retrait d'un cron sur quatre : supprimé (≤ moitié)
	reduit := strings.Replace(trois, "  quatre:\n    nom: Quatre\n    periode: 3h\n", "", 1)
	r, err := b.sync(plan(t, reduit), true, true)
	if err != nil || !strings.Contains(etats(r), "quatre=orphelin") || len(b.f.Checks(cle)) != avant {
		t.Fatalf("simulation : %v %v", etats(r), err)
	}
	if r.Elements[len(r.Elements)-1].Detail != "absent de crons.yaml : serait supprimé" {
		t.Errorf("%+v", r.Elements)
	}
	r, err = b.sync(plan(t, reduit), false, true)
	if err != nil || !strings.Contains(etats(r), "quatre=supprime") || len(b.f.Checks(cle)) != avant-1 {
		t.Fatalf("purge : %v %v", etats(r), err)
	}
	for _, s := range []string{"db-keycloak", "autre-x", "main"} {
		ok := false
		for _, c := range b.f.Checks(cle) {
			ok = ok || c.Slug == s
		}
		if !ok {
			t.Errorf("le check %s ne doit jamais être supprimé", s)
		}
	}
	// supprimer_orphelins=false : signalé seulement
	moins := strings.Replace(reduit, "  trois:\n    nom: Trois\n    periode: 2h\n", "", 1)
	n := len(b.f.Checks(cle))
	r, err = b.sync(plan(t, moins), false, false)
	if err != nil || !strings.Contains(etats(r), "trois=orphelin") || len(b.f.Checks(cle)) != n {
		t.Fatalf("sans purge : %v %v", etats(r), err)
	}
	// garde : plus de la moitié (3 existants : prices, news, trois → on en retire 2)
	seul := "version: 1\nressource: batch\ncrons:\n  prices:\n    nom: Prix\n    cron: '0 6 * * *'\n    grace: 2h\n"
	if _, err = b.sync(plan(t, seul), false, true); err == nil || !strings.Contains(err.Error(), "plus de la moitié") || len(b.f.Checks(cle)) != n {
		t.Fatalf("plafond de suppressions : %v", err)
	}
}

func TestPlanVideRefuseSaufPurgeComplete(t *testing.T) {
	b := nouveau(t)
	if _, err := b.sync(plan(t, deux), false, true); err != nil {
		t.Fatal(err)
	}
	vide := "version: 1\nressource: batch\n"
	n := len(b.f.Checks(cle))
	if _, err := b.sync(plan(t, vide), false, true); err == nil || !strings.Contains(err.Error(), "plan vide") || len(b.f.Checks(cle)) != n {
		t.Fatalf("plan vide : %v", err)
	}
	// aussi en simulation : le refus est visible avant d'appliquer
	if _, err := b.sync(plan(t, vide), true, true); err == nil {
		t.Error("refus attendu aussi en simulation")
	}
	r, err := b.sync(plan(t, vide+"purge_complete: true\n"), false, true)
	if err != nil || etats(r) != "news=supprime prices=supprime" && etats(r) != "batch-news=supprime batch-prices=supprime" {
		t.Fatalf("purge complète : %v %v", etats(r), err)
	}
	if len(b.f.Checks(cle)) != 0 {
		t.Error("tout doit être supprimé")
	}
	// sans check existant, un plan vide est sans effet
	if _, err := b.sync(plan(t, vide), false, true); err != nil {
		t.Errorf("rien à purger : %v", err)
	}
}

func TestSlugSansMarqueJamaisEcrase(t *testing.T) {
	b := nouveau(t)
	ctx := context.Background()
	for _, tags := range []string{"", "cloud-infra-deployer", "cloud-infra-crons", "cloud-infra-crons cron-source:autre"} {
		b = nouveau(t)
		b.hc.Upsert(ctx, healthchecks.Spec{Name: "occupé", Slug: "batch-prices", Tags: tags, TimeoutSec: 3600, GraceSec: 600})
		r, err := b.sync(plan(t, deux), false, true)
		if err == nil || !strings.Contains(etats(r), "prices=echec") || !strings.Contains(etats(r), "news=cree") {
			t.Fatalf("tags %q : %v %v", tags, etats(r), err)
		}
		if ck := b.f.Checks(cle)[0]; ck.Name != "occupé" || ck.Tags != tags {
			t.Errorf("le check existant ne doit pas être modifié : %+v", ck)
		}
	}
}

func TestAdoption(t *testing.T) {
	b := nouveau(t)
	ctx := context.Background()
	manuel, _, _ := b.hc.Upsert(ctx, healthchecks.Spec{Name: "à la main", Schedule: "0 1 * * *", Tz: "Europe/Paris", GraceSec: 600})
	y := strings.Replace(deux, "    nom: Prix\n", "    nom: Prix\n    adopter: "+manuel.UUID+"\n", 1)
	r, err := b.sync(plan(t, y), true, true)
	if err != nil || !strings.Contains(etats(r), "prices=adopte") || len(b.f.Checks(cle)) != 1 {
		t.Fatalf("simulation : %v %v", etats(r), err)
	}
	r, err = b.sync(plan(t, y), false, true)
	if err != nil || !strings.Contains(etats(r), "prices=adopte") {
		t.Fatalf("adoption : %v %v", etats(r), err)
	}
	var prix fakehc.Check
	for _, c := range b.f.Checks(cle) {
		if c.UUID == manuel.UUID {
			prix = c
		}
	}
	if prix.Slug != "batch-prices" || prix.Name != "Prix" || prix.Tz != "UTC" || prix.Tags != "cloud-infra-crons cron-source:batch" || prix.Grace != 7200 {
		t.Errorf("le check repris suit le fichier : %+v", prix)
	}
	for _, e := range r.Elements {
		if e.Cle == "prices" && !strings.HasSuffix(e.URLPing, "/"+manuel.UUID) {
			t.Errorf("l'UUID, donc l'URL de ping, ne doit pas changer : %q", e.URLPing)
		}
	}
	// ensuite, le champ adopter peut rester ou disparaître
	r, err = b.sync(plan(t, y), false, true)
	if err != nil || !strings.Contains(etats(r), "prices=inchange") {
		t.Fatalf("après adoption : %v %v", etats(r), err)
	}
	r, err = b.sync(plan(t, deux), false, true)
	if err != nil || !strings.Contains(etats(r), "prices=inchange") || len(b.f.Checks(cle)) != 2 {
		t.Fatalf("sans adopter : %v %v", etats(r), err)
	}
}

func TestAdoptionRefusee(t *testing.T) {
	ctx := context.Background()
	b := nouveau(t)
	inconnu := "11111111-2222-4333-8444-555555555555"
	r, err := b.sync(plan(t, strings.Replace(deux, "    nom: Prix\n", "    nom: Prix\n    adopter: "+inconnu+"\n", 1)), false, true)
	if err == nil || !strings.Contains(etats(r), "prices=echec") || !strings.Contains(r.Elements[1].Detail, "introuvable") {
		t.Fatalf("uuid inconnu : %v %v", etats(r), err)
	}
	for nom, tags := range map[string]string{"sauvegardes": "cloud-infra-deployer db", "autre ressource": "cloud-infra-crons cron-source:autre"} {
		b = nouveau(t)
		ck, _, _ := b.hc.Upsert(ctx, healthchecks.Spec{Name: nom, Slug: "x-" + strings.ReplaceAll(nom, " ", "-"), Tags: tags, TimeoutSec: 3600, GraceSec: 600})
		r, err = b.sync(plan(t, strings.Replace(deux, "    nom: Prix\n", "    nom: Prix\n    adopter: "+ck.UUID+"\n", 1)), false, true)
		if err == nil || !strings.Contains(etats(r), "prices=echec") {
			t.Errorf("%s : refus attendu : %v %v", nom, etats(r), err)
		}
		if got := b.f.Checks(cle)[0]; got.Name != nom || got.Tags != tags {
			t.Errorf("%s : le check ne doit pas être modifié : %+v", nom, got)
		}
	}
	// le slug est déjà pris par un autre check marqué
	b = nouveau(t)
	b.sync(plan(t, deux), false, true)
	autre, _, _ := b.hc.Upsert(ctx, healthchecks.Spec{Name: "main", Slug: "main", TimeoutSec: 3600, GraceSec: 600})
	r, err = b.sync(plan(t, strings.Replace(deux, "    nom: Prix\n", "    nom: Prix\n    adopter: "+autre.UUID+"\n", 1)), false, true)
	if err == nil || !strings.Contains(etats(r), "prices=echec") {
		t.Errorf("slug déjà pris : %v %v", etats(r), err)
	}
}

func TestPauseEtCanaux(t *testing.T) {
	b := nouveau(t)
	y := strings.Replace(deux, "    nom: Actualités\n", "    nom: Actualités\n    actif: false\n    canaux: [Email]\n", 1)
	r, err := b.sync(plan(t, y), false, true)
	if err != nil || etats(r) != "news=cree prices=cree" {
		t.Fatalf("%v %v", etats(r), err)
	}
	for _, c := range b.f.Checks(cle) {
		switch c.Slug {
		case "batch-news":
			if c.Status != "paused" || c.Channels != "11111111-0000-4000-8000-000000000001" {
				t.Errorf("news : %+v", c)
			}
		case "batch-prices":
			if c.Status == "paused" {
				t.Error("prices ne doit pas être en pause")
			}
		}
	}
	r, _ = b.sync(plan(t, y), false, true)
	if etats(r) != "news=inchange prices=inchange" {
		t.Errorf("idempotence avec pause : %v", etats(r))
	}
	// canal inconnu : échec du cron, les autres suivent, aucune purge
	b = nouveau(t)
	y2 := strings.Replace(deux, "    nom: Actualités\n", "    nom: Actualités\n    canaux: [Slack]\n", 1)
	r, err = b.sync(plan(t, y2), false, true)
	if err == nil || etats(r) != "news=echec prices=cree" || !strings.Contains(r.Elements[0].Detail, "introuvable") {
		t.Fatalf("canal inconnu : %v %v %+v", etats(r), err, r.Elements[0])
	}
}

func TestEchecEmpecheLaPurge(t *testing.T) {
	b := nouveau(t)
	b.sync(plan(t, deux+"  trois:\n    nom: Trois\n    periode: 2h\n"), false, true)
	n := len(b.f.Checks(cle))
	y := strings.Replace(deux, "    nom: Actualités\n", "    nom: Actualités\n    canaux: [Slack]\n", 1)
	r, err := b.sync(plan(t, y), false, true)
	if err == nil || len(b.f.Checks(cle)) != n || !strings.Contains(r.Elements[len(r.Elements)-1].Detail, "reportée") {
		t.Fatalf("la purge doit être reportée après un échec : %v %v", err, r.Elements)
	}
}

func TestPlanFalsifieRefuse(t *testing.T) {
	b := nouveau(t)
	p := plan(t, deux)
	p.Crons[0].Slug = "db-keycloak" // tentative de viser le check d'une autre ressource
	p.SHA256 = p.Calculer()
	if _, err := b.sync(p, false, true); err == nil || len(b.f.Checks(cle)) != 0 {
		t.Fatalf("slug forcé : %v", err)
	}
	p = plan(t, deux)
	p.Crons[0].Tags = []string{"cron-source:autre"}
	p.SHA256 = p.Calculer()
	if _, err := b.sync(p, false, true); err == nil {
		t.Error("tag de propriété usurpé")
	}
	p = plan(t, deux)
	if _, err := Synchroniser(context.Background(), b.hc, p, Options{PingBase: "x", Maximum: 1}); err == nil || !strings.Contains(err.Error(), "maximum") {
		t.Errorf("maximum de la ressource : %v", err)
	}
}

func TestTagsAlignesAvecLesSauvegardes(t *testing.T) {
	if crons.TagMarque != healthchecks.TagCrons {
		t.Fatal("les deux constantes doivent rester égales")
	}
}
