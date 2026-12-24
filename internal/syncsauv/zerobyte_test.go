package syncsauv

import (
	"context"
	"encoding/json"
	"fmt"
	"net/http/httptest"
	"strings"
	"testing"

	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

func (b *banc) ecrituresZB() []string {
	var o []string
	for _, a := range b.zb.Appels {
		if !strings.HasPrefix(a, "GET") {
			o = append(o, a)
		}
	}
	return o
}

func TestZerobyteSimulationNeModifieRien(t *testing.T) {
	b := nouveauBancComplet(t)
	r, err := b.lancer(true, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if e := b.ecrituresZB(); len(e) != 0 {
		t.Errorf("la simulation ne doit rien écrire dans Zerobyte : %v", e)
	}
	if actions(r, "tache")[SimuleCre] != 3 || actions(r, "depot")[SimuleCre] != 1 || actions(r, "volume")[SimuleCre] != 2 || actions(r, "destination")[SimuleCre] != 8 {
		t.Errorf("rapport de simulation : %+v", r.Compte())
	}
}

func TestZerobyteApplicationPuisIdempotence(t *testing.T) {
	b := nouveauBancComplet(t)
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	dp, dv, dd, dpl := b.zb.Compteurs()
	if dp != 1 || dv != 2 || dd != 8 || dpl != 3 {
		t.Fatalf("dépôts %d, volumes %d, destinations %d, plannings %d", dp, dv, dd, dpl)
	}
	// Dépôt : secrets reçus (clés S3 et mot de passe restic), jamais dans le rapport.
	if len(b.zb.SecretsRecus) != 1 {
		t.Fatal("création du dépôt non reçue")
	}
	cfg := b.zb.SecretsRecus[0]["config"].(map[string]any)
	if cfg["accessKeyId"] != s3Acces || cfg["secretAccessKey"] != s3Secret || cfg["customPassword"] != mdpRestic || cfg["endpoint"] != "https://s3.example.test" || cfg["bucket"] != "zerobyte" {
		t.Errorf("dépôt envoyé : %v", cfg)
	}
	rapport, _ := json.Marshal(r)
	for _, secret := range []string{cleZerobyte, mdpRestic, s3Acces, s3Secret} {
		if strings.Contains(string(rapport), secret) {
			t.Errorf("le rapport contient un secret : %s", secret)
		}
	}
	// Volumes : un par (machine, racine) ; local = managed/directory, agent = filesystem.
	noms := map[string]map[string]any{}
	for _, v := range b.zb.Volumes {
		noms[v["name"].(string)] = v
	}
	hdd := noms["cloud-infra/local/hdd"]
	if hdd == nil || hdd["sourceKind"] != "managed" || hdd["config"].(map[string]any)["path"] != "/mnt/hdd" {
		t.Errorf("volume hdd : %v", hdd)
	}
	if hs := noms["cloud-infra/project/app-data"]; hs == nil || hs["sourceKind"] != "filesystem" {
		t.Errorf("volume de l'agent : %v", hs)
	}
	// Plannings : nom préfixé du namespace, cron tel quel (aucune conversion UTC), rétention sans niveau nul, un chemin relatif par source.
	var pap map[string]any
	for _, p := range b.zb.Plannings {
		if p["name"] == "Paperless : documents" {
			pap = p
		}
	}
	if pap == nil || pap["cronExpression"] != "30 4 * * *" || len(pap["includePaths"].([]any)) != 3 {
		t.Fatalf("planning paperless : %v", pap)
	}
	if rp := pap["retentionPolicy"].(map[string]any); len(rp) != 1 || rp["keepDaily"] != 14.0 {
		t.Errorf("rétention paperless (14 quotidiennes seulement) : %v", rp)
	}
	// Pings : succès et échec par job, plus début (/start) par défaut sauf surcharge (paperless : debut: false) ; l'URL vise l'uuid du check.
	uuid := ""
	for _, c := range b.hc.Checks(cleAPIMedia) {
		if c.Slug == "files-paperless" {
			uuid = c.UUID
			if c.Methods != "" || c.FilterHTTPBody || c.Schedule != "30 4 * * *" || c.Grace != 14400 || !strings.Contains(c.Tags, "zerobyte") || c.Name != "Paperless : documents" {
				t.Errorf("check files : %+v", c)
			}
		}
	}
	urls := map[string]string{}
	for _, d := range b.zb.Destinations {
		urls[d["name"].(string)] = d["config"].(map[string]any)["url"].(string)
	}
	if uuid == "" || urls["cloud-infra/ping-files-paperless/ok"] != "https://ping.example.test/ping/"+uuid || urls["cloud-infra/ping-files-paperless/fail"] != "https://ping.example.test/ping/"+uuid+"/fail" {
		t.Errorf("destinations : %v (uuid %q)", urls, uuid)
	}
	if _, ok := urls["cloud-infra/ping-files-paperless/start"]; ok {
		t.Errorf("paperless a debut: false : pas de destination start : %v", urls)
	}
	uuidIm := ""
	for _, c := range b.hc.Checks(cleAPIMedia) {
		if c.Slug == "files-immich" {
			uuidIm = c.UUID
		}
	}
	if uuidIm == "" || urls["cloud-infra/ping-files-immich/start"] != "https://ping.example.test/ping/"+uuidIm+"/start" {
		t.Errorf("destination start d'immich : %v", urls)
	}
	// Événement start sur la seule destination /start (jamais un webhook pre) ; destination dont le nom se termine par /start.
	nomsDest := map[string]string{}
	for _, d := range b.zb.Destinations {
		nomsDest[fmt.Sprint(d["id"])] = d["name"].(string)
	}
	for id, aff := range b.zb.Affectations {
		deb := 0
		for _, a := range aff {
			if a["notifyOnStart"] == true {
				deb++
				if !strings.HasSuffix(nomsDest[fmt.Sprint(a["destinationId"])], "/start") || a["notifyOnSuccess"] == true || a["notifyOnFailure"] == true {
					t.Errorf("planning %d : événement start sur une mauvaise destination : %v", id, a)
				}
			}
		}
		if (len(aff) == 3) != (deb == 1) || len(aff) < 2 || len(aff) > 3 {
			t.Errorf("planning %d : %d rattachements, %d début", id, len(aff), deb)
		}
	}
	for _, p := range b.zb.Plannings {
		if p["backupWebhooks"] != nil {
			t.Errorf("aucun backupWebhooks (pre) attendu : %v", p["backupWebhooks"])
		}
	}
	// Plus d'avertissement sur la racine du bucket : Zerobyte a son propre bucket.
	for _, a := range r.Avertir {
		if strings.Contains(a, "RACINE du bucket") {
			t.Errorf("avertissement obsolète : %s", a)
		}
	}
	// Rejeu : rien ne change.
	b.zb.Appels = nil
	b.db.Appels = nil
	r2, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r2.Elements)
	}
	if e := b.ecrituresZB(); len(e) != 0 {
		t.Errorf("rejeu : aucune écriture Zerobyte attendue : %v", e)
	}
	for _, el := range r2.Elements {
		if el.Action != Inchange {
			t.Errorf("rejeu : %+v", el)
		}
	}
}

func TestZerobyteModificationsCibleesEtOrphelins(t *testing.T) {
	b := nouveauBancComplet(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	// Dérive manuelle : cron, rétention et ping d'un planning, plus un planning et une destination orphelins.
	for _, p := range b.zb.Plannings {
		if p["name"] == "Immich : photos" {
			p["cronExpression"], p["retentionPolicy"] = "0 9 * * *", nil
		}
	}
	for _, d := range b.zb.Destinations {
		if d["name"] == "cloud-infra/ping-files-immich/ok" {
			d["config"].(map[string]any)["url"] = "https://ping.example.test/ping/autre"
		}
	}
	b.zb.Destinations = append(b.zb.Destinations, map[string]any{"id": 9001, "name": "cloud-infra/ping-ancien/ok", "enabled": true, "type": "generic",
		"config": map[string]any{"type": "generic", "url": "https://ping.example.test/x", "method": "POST"}})
	b.zb.Destinations = append(b.zb.Destinations, map[string]any{"id": 9002, "name": "Mon alerte", "enabled": true, "type": "generic",
		"config": map[string]any{"type": "generic", "url": "https://ping.example.test/y", "method": "POST"}})
	b.zb.Plannings = append(b.zb.Plannings, map[string]any{"id": 9003, "shortId": "bORPH", "name": "Ancien", "volumeId": 1, "repositoryId": "r000001", "enabled": true, "cronExpression": "0 1 * * *"})
	b.zb.Affectations[9003] = []map[string]any{{"destinationId": 9001, "notifyOnFailure": true}}
	b.zb.Plannings = append(b.zb.Plannings, map[string]any{"id": 9004, "shortId": "bMAIN", "name": "Fait main", "volumeId": 1, "repositoryId": "r000001", "enabled": true, "cronExpression": "0 1 * * *"})
	b.zb.Appels = nil
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if actions(r, "tache")[MisAJour] != 1 || actions(r, "destination")[MisAJour] != 1 {
		t.Errorf("mises à jour ciblées : %v %v", actions(r, "tache"), actions(r, "destination"))
	}
	orph := map[string]bool{}
	for _, e := range r.Elements {
		if e.Action == Orphelin {
			orph[e.Cle] = true
		}
	}
	if !orph["Ancien"] || !orph["cloud-infra/ping-ancien/ok"] || orph["Fait main"] || orph["Mon alerte"] {
		t.Errorf("orphelins (seuls les objets marqués) : %v", orph)
	}
	if e := b.ecrituresZB(); strings.Contains(strings.Join(e, ","), "DELETE") {
		t.Errorf("aucune suppression sans l'option : %v", e)
	}
	// Avec l'option : seuls les objets marqués disparaissent.
	r, err = b.lancer(false, true)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if actions(r, "tache")[Supprime] != 1 || actions(r, "destination")[Supprime] != 1 {
		t.Errorf("suppressions : %v %v", actions(r, "tache"), actions(r, "destination"))
	}
	noms := []string{}
	for _, p := range b.zb.Plannings {
		noms = append(noms, p["name"].(string))
	}
	if !strings.Contains(strings.Join(noms, "|"), "Fait main") || strings.Contains(strings.Join(noms, "|"), "Ancien") {
		t.Errorf("plannings restants : %v", noms)
	}
}

func TestZerobyteSecretsManquants(t *testing.T) {
	b := nouveauBancComplet(t)
	delete(b.env, "ZEROBYTE_API_KEY")
	delete(b.env, "RESTIC_S3_TEST_PASSWORD")
	_, err := b.lancer(true, false)
	if err == nil || !strings.Contains(err.Error(), "ZEROBYTE_API_KEY") || !strings.Contains(err.Error(), "RESTIC_S3_TEST_PASSWORD") {
		t.Fatalf("secrets Zerobyte manquants à signaler : %v", err)
	}
}

func TestZerobyteSansClientRefuse(t *testing.T) {
	b := nouveauBancComplet(t)
	b.dep.Zerobyte = nil
	if _, err := b.lancer(true, false); err == nil || !strings.Contains(err.Error(), "Zerobyte") {
		t.Fatalf("client absent : %v", err)
	}
}

func TestZerobyteMauvaiseCle(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.Cle = "autre"
	r, err := b.lancer(true, false)
	if err == nil || r.Echecs == 0 {
		t.Fatalf("une clé refusée doit échouer : %v", err)
	}
	rapport, _ := json.Marshal(r)
	if strings.Contains(string(rapport), cleZerobyte) {
		t.Error("la clé ne doit jamais figurer dans le rapport")
	}
}

func TestZerobyteVolumeEnConflitEtDepotDivergent(t *testing.T) {
	b := nouveauBancComplet(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	b.zb.Volumes[0]["config"] = map[string]any{"backend": "directory", "path": "/ailleurs"}
	b.zb.Depots[0]["config"].(map[string]any)["bucket"] = "autre-bucket"
	r, err := b.lancer(true, false)
	if err == nil {
		t.Fatalf("un volume qui pointe ailleurs doit être signalé : %+v", r.Elements)
	}
	if actions(r, "volume")[Echec] != 1 {
		t.Errorf("volume : %v", actions(r, "volume"))
	}
	if actions(r, "depot")[Inchange] != 1 {
		t.Errorf("dépôt jamais modifié : %v", actions(r, "depot"))
	}
	trouve := false
	for _, a := range r.Avertir {
		trouve = trouve || strings.Contains(a, "diverge")
	}
	if !trouve {
		t.Errorf("divergence du dépôt à signaler : %v", r.Avertir)
	}
}

func TestBaseExistanteRenommeeParNom(t *testing.T) {
	b := nouveauBanc(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	// Ancien format : la base portait la clé du job comme nom.
	for _, x := range b.db.Bases {
		if x["name"] == "Immich" {
			x["name"] = "immich"
		}
	}
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if actions(r, "base")[MisAJour] != 1 || actions(r, "base")[Orphelin] != 0 {
		t.Errorf("base renommée, pas dupliquée : %v", actions(r, "base"))
	}
	if len(b.db.Bases) != 4 {
		t.Errorf("bases : %d", len(b.db.Bases))
	}
}

// ---- interrupteur « première étape » : ZEROBYTE_CREER_PLANNINGS ----

func TestPremiereEtapeSansPlannings(t *testing.T) {
	for _, val := range []string{"false", "FALSE", "0", ""} {
		t.Run("valeur "+val, func(t *testing.T) {
			b := nouveauBancComplet(t)
			b.env["ZEROBYTE_CREER_PLANNINGS"] = val
			r, err := b.lancer(false, false)
			if err != nil {
				t.Fatalf("%v\n%+v", err, r.Elements)
			}
			premiere(t, b, r)
		})
	}
	t.Run("variable absente", func(t *testing.T) {
		b := nouveauBancComplet(t)
		delete(b.env, "ZEROBYTE_CREER_PLANNINGS")
		r, err := b.lancer(false, false)
		if err != nil {
			t.Fatal(err)
		}
		premiere(t, b, r)
	})
}

// premiere : dépôt créé, checks créés, rien d'autre côté Zerobyte, rapport explicite.
func premiere(t *testing.T, b *banc, r *Rapport) {
	t.Helper()
	dp, dv, dd, dpl := b.zb.Compteurs()
	if dp != 1 || dv != 0 || dd != 0 || dpl != 0 {
		t.Errorf("première étape : dépôts %d (1 attendu), volumes %d, destinations %d, plannings %d (0 attendu)", dp, dv, dd, dpl)
	}
	for _, e := range b.ecrituresZB() {
		if !strings.HasPrefix(e, "POST /api/v1/repositories") {
			t.Errorf("écriture Zerobyte inattendue : %s", e)
		}
	}
	for _, a := range b.zb.Appels {
		for _, interdit := range []string{"/volumes", "/backups", "/notifications"} {
			if strings.Contains(a, interdit) {
				t.Errorf("aucun appel à %s attendu en première étape : %s", interdit, a)
			}
		}
	}
	if actions(r, "volume")[Cree] != 0 || actions(r, "tache")[Cree] != 0 || actions(r, "destination")[Cree] != 0 || len(actions(r, "tache"))+len(actions(r, "volume"))+len(actions(r, "destination")) != 0 {
		t.Errorf("aucun élément volume/tache/destination attendu : %+v", r.Compte())
	}
	// Les checks des trois jobs files existent, avec leur planning cron : ping utilisable sans planning.
	slugs := map[string]bool{}
	for _, cle := range []string{cleAPIMedia, cleAPIInfra} {
		for _, c := range b.hc.Checks(cle) {
			slugs[c.Slug] = true
		}
	}
	for _, s := range []string{"files-immich", "files-paperless", "files-headscale"} {
		if !slugs[s] {
			t.Errorf("check %s attendu (première étape) : %v", s, slugs)
		}
	}
	if actions(r, "depot")[Cree] != 1 {
		t.Errorf("dépôt : %+v", actions(r, "depot"))
	}
	var avert []string
	for _, a := range r.Avertir {
		if strings.Contains(a, "plannings non créés (ZEROBYTE_CREER_PLANNINGS=false)") {
			avert = append(avert, a)
		}
	}
	if len(avert) < 4 { // résumé + 2 volumes + 3 plannings
		t.Errorf("« plannings non créés » et la liste de ce qui serait créé attendus : %v", r.Avertir)
	}
	joint := strings.Join(avert, "\n")
	for _, motif := range []string{"Paperless : documents", "cloud-infra/local/hdd", "/start, /fail"} {
		if !strings.Contains(joint, motif) {
			t.Errorf("%q absent de la liste : %s", motif, joint)
		}
	}
	rapport, _ := json.Marshal(r)
	for _, secret := range []string{cleZerobyte, mdpRestic, s3Acces, s3Secret} {
		if strings.Contains(string(rapport), secret) {
			t.Errorf("secret dans le rapport : %s", secret)
		}
	}
}

func TestPremiereEtapeDepotExistantJamaisModifie(t *testing.T) {
	b := nouveauBancComplet(t)
	b.env["ZEROBYTE_CREER_PLANNINGS"] = "false"
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	b.zb.Depots[0]["config"].(map[string]any)["bucket"] = "autre-bucket"
	b.zb.Appels = nil
	r, err := b.lancer(false, true) // avec suppression d'orphelins demandée : jamais côté Zerobyte
	if err != nil {
		t.Fatal(err)
	}
	if e := b.ecrituresZB(); len(e) != 0 {
		t.Errorf("dépôt existant : aucune écriture Zerobyte attendue : %v", e)
	}
	if dp, _, _, _ := b.zb.Compteurs(); dp != 1 {
		t.Errorf("dépôts : %d", dp)
	}
	divergence := false
	for _, e := range r.Elements {
		divergence = divergence || (e.Type == "depot" && strings.Contains(e.Detail, "bucket"))
	}
	if !divergence {
		t.Errorf("divergence du dépôt à signaler : %+v", r.Elements)
	}
}

func TestPremiereEtapeSimulationNeModifieRien(t *testing.T) {
	b := nouveauBancComplet(t)
	b.env["ZEROBYTE_CREER_PLANNINGS"] = "false"
	r, err := b.lancer(true, false)
	if err != nil {
		t.Fatal(err)
	}
	if e := b.ecrituresZB(); len(e) != 0 {
		t.Errorf("simulation : %v", e)
	}
	if actions(r, "depot")[SimuleCre] != 1 {
		t.Errorf("dépôt simulé : %+v", r.Compte())
	}
	if len(b.hc.Checks(cleAPIMedia))+len(b.hc.Checks(cleAPIInfra)) != 0 {
		t.Error("simulation : aucun check créé")
	}
}

func TestPremiereEtapePuisCompletConserveLesChecks(t *testing.T) {
	b := nouveauBancComplet(t)
	b.env["ZEROBYTE_CREER_PLANNINGS"] = "false"
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	b.env["ZEROBYTE_CREER_PLANNINGS"] = "true"
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if _, dv, dd, dpl := b.zb.Compteurs(); dv != 2 || dd != 8 || dpl != 3 {
		t.Errorf("seconde étape : volumes %d, destinations %d, plannings %d", dv, dd, dpl)
	}
	if actions(r, "check")[Cree] != 0 {
		t.Errorf("les checks de la première étape ne doivent pas être recréés : %+v", actions(r, "check"))
	}
}

func TestInterrupteurInvalideRefuse(t *testing.T) {
	b := nouveauBancComplet(t)
	b.env["ZEROBYTE_CREER_PLANNINGS"] = "peut-être"
	if _, err := b.lancer(false, false); err == nil || !strings.Contains(err.Error(), "ZEROBYTE_CREER_PLANNINGS") {
		t.Fatalf("valeur invalide : %v", err)
	}
	if e := b.ecrituresZB(); len(e) != 0 || len(b.ecritures()) != 0 {
		t.Errorf("aucune écriture avant le refus : %v %v", e, b.ecritures())
	}
}

func TestPingDebutSupprimeSiDesactive(t *testing.T) {
	// retirer le /start d'un job : la destination marquée devient orpheline et n'est plus rattachée.
	b := nouveauBancComplet(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	for i := range b.plan.Fichiers {
		if b.plan.Fichiers[i].Cle == "immich-fichiers" {
			b.plan.Fichiers[i].PingDebut = false
		}
	}
	b.zb.Appels = nil
	r, err := b.lancer(false, true)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if dd := len(b.zb.Destinations); dd != 7 {
		t.Errorf("destination /start supprimée attendue (7 restantes) : %d", dd)
	}
	for _, p := range b.zb.Plannings {
		if !strings.Contains(fmt.Sprint(p["name"]), "Immich") {
			continue
		}
		id, _ := p["id"].(int)
		for _, a := range b.zb.Affectations[id] {
			if a["notifyOnStart"] == true {
				t.Errorf("immich ne doit plus avoir d'événement start : %v", b.zb.Affectations[id])
			}
		}
		if len(b.zb.Affectations[id]) != 2 {
			t.Errorf("immich : 2 rattachements attendus : %v", b.zb.Affectations[id])
		}
	}
}

// ---- migration : ZEROBYTE_RETIRER_ANCIENS ----

func lireNotifs(b *banc, id int) int { return len(b.zb.Affectations[id]) }

func planningParNom(b *banc, nom string) map[string]any {
	for _, p := range b.zb.Plannings {
		if p["name"] == nom {
			return p
		}
	}
	return nil
}

func destParNom(b *banc, nom string) bool {
	for _, d := range b.zb.Destinations {
		if d["name"] == nom {
			return true
		}
	}
	return false
}

// bancAnciens : synchro complète déjà appliquée, puis des plannings « à la main ».
func bancAnciens(t *testing.T) (*banc, map[string]int) {
	b := nouveauBancComplet(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	depot := b.zb.Depots[0]["shortId"].(string)
	ids := map[string]int{}
	dPropre := b.zb.AjouterDestinationHistorique("Discord vieux A")
	dPartagee := b.zb.AjouterDestinationHistorique("Mail partagé")
	dGeree := b.zb.AjouterDestinationHistorique("Mail pour planning géré à la main")
	ids["dPropre"], ids["dPartagee"] = dPropre, dPartagee
	_, ids["a1"] = b.zb.AjouterPlanningHistorique("vieux-immich", "vol", depot, true, dPropre, dPartagee)
	_, ids["a2"] = b.zb.AjouterPlanningHistorique("vieux-paperless", "vol", depot, true, dPartagee)
	_, ids["deja"] = b.zb.AjouterPlanningHistorique("[OLD] déjà fait", "vol", depot, false)
	// planning sans destination ni volume du deployer : non géré, donc ancien (le namespace n'entre plus dans les noms)
	_, ids["main"] = b.zb.AjouterPlanningHistorique("fait main", "vol", depot, true, dGeree)
	long := strings.Repeat("é", 125)
	_, ids["long"] = b.zb.AjouterPlanningHistorique(long, "vol", depot, true)
	return b, ids
}

func TestRetirerAnciensSimulationEtGarde(t *testing.T) {
	b, ids := bancAnciens(t)
	b.env["ZEROBYTE_RETIRER_ANCIENS"] = "true"
	b.zb.Appels = nil
	r, err := b.lancer(true, true)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if e := b.ecrituresZB(); len(e) != 0 {
		t.Errorf("simulation : aucune écriture attendue : %v", e)
	}
	if actions(r, "ancien")[SimuleMaj] != 4 || actions(r, "ancien")[Inchange] != 1 || actions(r, "ancien-destination")[SimuleMaj] != 3 {
		t.Errorf("rapport : %+v", r.Compte())
	}
	if lireNotifs(b, ids["a1"]) != 2 || planningParNom(b, "vieux-immich") == nil {
		t.Error("simulation : rien ne doit changer")
	}
	// variable à false : rien, même appliqué
	b.env["ZEROBYTE_RETIRER_ANCIENS"] = "false"
	b.zb.Appels = nil
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	if planningParNom(b, "vieux-immich") == nil || planningParNom(b, "vieux-immich")["enabled"] != true {
		t.Error("variable à false : les anciens plannings ne doivent pas être touchés")
	}
}

func TestRetirerAnciensApplique(t *testing.T) {
	b, ids := bancAnciens(t)
	b.env["ZEROBYTE_RETIRER_ANCIENS"] = "true"
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	p := planningParNom(b, "[OLD] vieux-immich")
	if p == nil || p["enabled"] != false || lireNotifs(b, ids["a1"]) != 0 {
		t.Fatalf("vieux-immich : %v", p)
	}
	// rétention, essais et délai conservés par le renommage
	rp := p["retentionPolicy"].(map[string]any)
	if rp["keepLast"] != 3.0 || rp["keepWithinDuration"] != "30d" || p["maxRetries"] != 3 || p["retryDelay"] != 20 {
		t.Errorf("le renommage doit conserver rétention/essais/délai : %v", p)
	}
	if p["includePaths"] == nil || p["excludePatterns"] == nil {
		t.Errorf("chemins perdus : %v", p)
	}
	if planningParNom(b, "[OLD] vieux-paperless") == nil || planningParNom(b, "[OLD] [OLD] déjà fait") != nil {
		t.Error("renommages attendus ; jamais un double préfixe")
	}
	// destinations : la propre supprimée, la partagée supprimée aussi (utilisée seulement par des anciens), celle d'un planning hors migration conservée
	if destParNom(b, "Discord vieux A") || destParNom(b, "Mail partagé") {
		t.Error("destinations d'anciens plannings inutilisées : suppression attendue")
	}
	if destParNom(b, "Mail pour planning géré à la main") || planningParNom(b, "[OLD] fait main") == nil {
		t.Error("planning sans destination du deployer : ancien, renommé ; sa destination inutilisée est supprimée")
	}
	// nom trop long : tronqué à 128 unités, avertissement
	trouve := false
	for _, pl := range b.zb.Plannings {
		n := pl["name"].(string)
		if strings.HasPrefix(n, "[OLD] éé") {
			trouve = true
			if longueurUTF16(n) > 128 {
				t.Errorf("nom trop long : %d", longueurUTF16(n))
			}
		}
	}
	avert := strings.Join(r.Avertir, "\n")
	if !trouve || !strings.Contains(avert, "tronqué") {
		t.Errorf("nom tronqué attendu : %v", r.Avertir)
	}
	// les nouveaux plannings du deployer, destinations incluses, intacts
	if _, _, dd, dpl := b.zb.Compteurs(); dpl != 3+5 || dd != 8 {
		t.Errorf("plannings %d (3 gérés + 5 anciens), destinations %d (8 gérées)", dpl, dd)
	}
	for _, p := range b.zb.Plannings {
		if strings.HasPrefix(p["name"].(string), "Paperless") && p["enabled"] != true {
			t.Error("planning géré désactivé")
		}
	}
	if len(b.zb.Depots) != 1 || len(b.zb.Volumes) != 2 {
		t.Error("dépôts et volumes ne sont jamais touchés")
	}
	rapport, _ := json.Marshal(r)
	for _, secret := range []string{cleZerobyte, mdpRestic, s3Acces, s3Secret, "hooks.example.test"} {
		if strings.Contains(string(rapport), secret) {
			t.Errorf("secret ou URL dans le rapport : %s", secret)
		}
	}
	// idempotence
	b.zb.Appels = nil
	r2, err := b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	if e := b.ecrituresZB(); len(e) != 0 {
		t.Errorf("deuxième passe : aucune écriture attendue : %v", e)
	}
	for _, e := range r2.Elements {
		if e.Action != Inchange {
			t.Errorf("deuxième passe : %+v", e)
		}
	}
}

func TestRetirerAnciensRefuseSansCreation(t *testing.T) {
	b, _ := bancAnciens(t)
	b.env["ZEROBYTE_RETIRER_ANCIENS"] = "true"
	b.env["ZEROBYTE_CREER_PLANNINGS"] = "false"
	b.zb.Appels = nil
	if _, err := b.lancer(false, false); err == nil || !strings.Contains(err.Error(), "ZEROBYTE_RETIRER_ANCIENS") {
		t.Fatalf("refus attendu : %v", err)
	}
	if len(b.ecrituresZB()) != 0 {
		t.Error("aucune écriture avant le refus")
	}
	b.env["ZEROBYTE_CREER_PLANNINGS"] = "true"
	b.env["ZEROBYTE_RETIRER_ANCIENS"] = "peut-être"
	if _, err := b.lancer(false, false); err == nil || !strings.Contains(err.Error(), "ZEROBYTE_RETIRER_ANCIENS") {
		t.Fatalf("valeur invalide : %v", err)
	}
}

func TestRetirerAnciensNomDejaPris(t *testing.T) {
	b, _ := bancAnciens(t)
	depot := b.zb.Depots[0]["shortId"].(string)
	b.zb.AjouterPlanningHistorique("[OLD] vieux-immich", "vol", depot, false)
	b.env["ZEROBYTE_RETIRER_ANCIENS"] = "true"
	r, err := b.lancer(false, false)
	if err == nil && r.Echecs == 0 {
		t.Fatal("collision de nom : échec attendu")
	}
	if p := planningParNom(b, "vieux-immich"); p == nil || p["enabled"] != true || len(b.zb.Affectations[p["id"].(int)]) != 2 {
		t.Errorf("collision : le planning ne doit pas être modifié à moitié : %v", p)
	}
	if !destParNom(b, "Discord vieux A") || !destParNom(b, "Mail partagé") {
		t.Error("destinations conservées : un de leurs plannings n'a pas été retiré")
	}
}

func TestCompressionDuDepotMiseAJour(t *testing.T) {
	b := nouveauBancComplet(t)
	for i := range b.plan.Stockages {
		b.plan.Stockages[i].Compression = "max"
	}
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if b.zb.Depots[0]["compressionMode"] != "max" {
		t.Errorf("dépôt créé en compression max : %v", b.zb.Depots[0]["compressionMode"])
	}
	// dépôt existant en auto : seul compressionMode est modifié, config intacte
	b.zb.Depots[0]["compressionMode"] = "auto"
	cfgAvant, _ := json.Marshal(b.zb.Depots[0]["config"])
	b.zb.Appels = nil
	r, err = b.lancer(false, false)
	if err != nil {
		t.Fatal(err)
	}
	if b.zb.Depots[0]["compressionMode"] != "max" {
		t.Error("compression non mise à jour")
	}
	if cfgApres, _ := json.Marshal(b.zb.Depots[0]["config"]); string(cfgApres) != string(cfgAvant) {
		t.Error("la configuration du dépôt ne doit pas changer")
	}
	if a := actions(r, "depot"); a[MisAJour] != 1 {
		t.Errorf("rapport dépôt : %v", a)
	}
	ecr := b.ecrituresZB()
	if len(ecr) != 1 || !strings.HasPrefix(ecr[0], "PATCH /api/v1/repositories/") {
		t.Errorf("une seule écriture attendue (PATCH du dépôt) : %v", ecr)
	}
	// simulation : annoncée, non appliquée
	b.zb.Depots[0]["compressionMode"] = "auto"
	b.zb.Appels = nil
	r, _ = b.lancer(true, false)
	if actions(r, "depot")[SimuleMaj] != 1 || len(b.ecrituresZB()) != 0 {
		t.Errorf("simulation : %v %v", actions(r, "depot"), b.ecrituresZB())
	}
	// un dépôt historique d'un autre nom n'est jamais touché
	b.zb.Depots = append(b.zb.Depots, map[string]any{"id": "x", "shortId": "histo", "name": "ancien-depot", "type": "s3", "compressionMode": "off", "config": map[string]any{}})
	b.zb.Depots[0]["compressionMode"] = "max"
	b.zb.Appels = nil
	if _, err := b.lancer(false, false); err != nil || len(b.ecrituresZB()) != 0 {
		t.Errorf("dépôt historique : aucune écriture attendue : %v %v", err, b.ecrituresZB())
	}
}

func TestNomAncien(t *testing.T) {
	if n, tr := nomAncien("a"); n != "[OLD] a" || tr {
		t.Error(n)
	}
	if n, _ := nomAncien("[OLD] a"); n != "[OLD] a" {
		t.Error(n)
	}
	n, tr := nomAncien(strings.Repeat("x", 200))
	if !tr || longueurUTF16(n) != 128 {
		t.Errorf("%d %v", longueurUTF16(n), tr)
	}
}

func TestDepotResticDejaInitialiseSansAdoption(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.ResticDansLeBucket = true
	r, err := b.lancer(false, false)
	if err == nil && r.Echecs == 0 {
		t.Fatal("échec attendu")
	}
	var msg string
	for _, e := range r.Elements {
		if e.Type == "depot" && e.Action == Echec {
			msg = e.Detail
		}
	}
	for _, m := range []string{"contient déjà un dépôt restic", "(1)", "(2)", "(3)", "ZEROBYTE_ADOPTER_DEPOT_EXISTANT", "MÊME mot de passe", "ne supprime jamais"} {
		if !strings.Contains(msg, m) {
			t.Errorf("message actionnable : %q absent de %q", m, msg)
		}
	}
	if dp, _, _, _ := b.zb.Compteurs(); dp != 0 {
		t.Errorf("aucune entrée ne doit être créée : %d", dp)
	}
	for _, a := range b.zb.Appels {
		if strings.HasPrefix(a, "DELETE") {
			t.Errorf("jamais de suppression : %s", a)
		}
	}
	if strings.Contains(msg, mdpRestic) {
		t.Error("le mot de passe ne doit pas figurer dans le message")
	}
}

func TestDepotResticDejaInitialiseAvecAdoption(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.ResticDansLeBucket = true
	b.zb.MotDePasseRestic = mdpRestic
	b.env["ZEROBYTE_ADOPTER_DEPOT_EXISTANT"] = "true"
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	cfg := b.zb.SecretsRecus[0]["config"].(map[string]any)
	if cfg["isExistingRepository"] != true || cfg["customPassword"] != mdpRestic {
		t.Errorf("adoption : config envoyée %v", cfg)
	}
	if !strings.Contains(strings.Join(r.Avertir, "\n"), "adopté tel quel") {
		t.Errorf("avertissement d'adoption : %v", r.Avertir)
	}
	if _, _, _, dpl := b.zb.Compteurs(); dpl != 3 {
		t.Errorf("les plannings suivent l'adoption : %d", dpl)
	}
	// rejeu : le dépôt existe, plus d'adoption
	b.zb.Appels = nil
	if _, err := b.lancer(false, false); err != nil || len(b.ecrituresZB()) != 0 {
		t.Errorf("rejeu : %v %v", err, b.ecrituresZB())
	}
}

func TestAdoptionMauvaisMotDePasse(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.ResticDansLeBucket = true
	b.zb.MotDePasseRestic = "un-autre-mot-de-passe"
	b.env["ZEROBYTE_ADOPTER_DEPOT_EXISTANT"] = "true"
	r, err := b.lancer(false, false)
	if err == nil && r.Echecs == 0 {
		t.Fatal("échec attendu")
	}
	rapport, _ := json.Marshal(r)
	if !strings.Contains(string(rapport), "adoption du dépôt restic existant") || strings.Contains(string(rapport), mdpRestic) || strings.Contains(string(rapport), "un-autre-mot-de-passe") {
		t.Errorf("message d'adoption sans secret attendu : %s", rapport)
	}
	if dp, _, _, _ := b.zb.Compteurs(); dp != 0 {
		t.Error("aucune entrée créée")
	}
}

func TestAdoptionDesactiveeParDefautEtValeurInvalide(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.ResticDansLeBucket = true
	for _, v := range []string{"", "false", "0"} {
		b.env["ZEROBYTE_ADOPTER_DEPOT_EXISTANT"] = v
		if r, err := b.lancer(false, false); err == nil && r.Echecs == 0 {
			t.Errorf("%q : l'adoption doit être désactivée", v)
		}
	}
	b.env["ZEROBYTE_ADOPTER_DEPOT_EXISTANT"] = "peut-être"
	if _, err := b.lancer(false, false); err == nil || !strings.Contains(err.Error(), "ZEROBYTE_ADOPTER_DEPOT_EXISTANT") {
		t.Errorf("valeur invalide : %v", err)
	}
}

func TestDepotCree500ApresEnregistrement(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.Echec500ApresCreation = true
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if !strings.Contains(strings.Join(r.Avertir, "\n"), "l'entrée existe maintenant") {
		t.Errorf("état ambigu à rapporter : %v", r.Avertir)
	}
	if dp, _, _, dpl := b.zb.Compteurs(); dp != 1 || dpl != 3 {
		t.Errorf("dépôts %d, plannings %d", dp, dpl)
	}
}

func TestDepotTrouveParCasseOuParBucket(t *testing.T) {
	for _, c := range []struct{ nom, endpoint string }{{" S3-Test ", "https://s3.example.test"}, {"ancien-depot", "https://s3.example.test/"}} {
		b := nouveauBancComplet(t)
		b.zb.Depots = append(b.zb.Depots, map[string]any{"id": "x", "shortId": "histo", "name": c.nom, "type": "s3", "compressionMode": "off",
			"config": map[string]any{"backend": "s3", "endpoint": c.endpoint, "bucket": "zerobyte"}})
		r, err := b.lancer(false, false)
		if err != nil {
			t.Fatalf("%s : %v\n%+v", c.nom, err, r.Elements)
		}
		if len(b.zb.Depots) != 1 || len(b.zb.SecretsRecus) != 0 || b.zb.Depots[0]["compressionMode"] != "off" {
			t.Errorf("%s : dépôt réutilisé sans modification attendu", c.nom)
		}
		if _, _, _, dpl := b.zb.Compteurs(); dpl != 3 {
			t.Errorf("%s : plannings %d", c.nom, dpl)
		}
	}
}

func TestZerobyteJamaisDansLeBucketDeDatabasus(t *testing.T) {
	b := nouveauBancComplet(t)
	for i := range b.plan.Stockages {
		b.plan.Stockages[i].BucketFiles = b.plan.Stockages[i].Bucket // plan forgé : même bucket
	}
	r, err := b.lancer(false, false)
	if err == nil && r.Echecs == 0 {
		t.Fatal("échec attendu")
	}
	if dp, _, _, _ := b.zb.Compteurs(); dp != 0 {
		t.Error("aucun dépôt Zerobyte dans le bucket de Databasus")
	}
	// bucket Zerobyte non défini : aucune création
	b2 := nouveauBancComplet(t)
	for i := range b2.plan.Stockages {
		b2.plan.Stockages[i].BucketFiles = ""
	}
	if r, err := b2.lancer(false, false); (err == nil && r.Echecs == 0) || len(b2.zb.Depots) != 0 {
		t.Error("bucket files absent : échec et aucune création attendus")
	}
}

func TestCollisionDeNomSansRetraitBloque(t *testing.T) {
	b := nouveauBancComplet(t)
	depot := "dep"
	b.zb.AjouterPlanningHistorique("Paperless : documents", "vol", depot, true) // non géré, même nom que le job
	b.zb.Appels = nil
	r, err := b.lancer(false, false)
	if err == nil && r.Echecs == 0 {
		t.Fatal("échec attendu")
	}
	rapport, _ := json.Marshal(r)
	if !strings.Contains(string(rapport), "porte déjà le nom") || !strings.Contains(string(rapport), "ZEROBYTE_RETIRER_ANCIENS") {
		t.Errorf("message de collision : %s", rapport)
	}
	for _, e := range b.ecrituresZB() {
		t.Errorf("aucune écriture Zerobyte avant résolution : %s", e)
	}
	if pm := planningParNom(b, "Paperless : documents"); pm == nil || pm["enabled"] != true {
		t.Error("le planning existant ne doit ni être adopté ni modifié")
	}
}

func TestCollisionDeNomAvecRetraitPasseEnOldAvantCreation(t *testing.T) {
	b := nouveauBancComplet(t)
	b.env["ZEROBYTE_RETIRER_ANCIENS"] = "true"
	d := b.zb.AjouterDestinationHistorique("Alerte ancienne")
	_, id := b.zb.AjouterPlanningHistorique("Paperless : documents", "vol", "dep", true, d)
	r, err := b.lancer(false, false)
	if err != nil {
		t.Fatalf("%v\n%+v", err, r.Elements)
	}
	if planningParNom(b, "[OLD] Paperless : documents") == nil || lireNotifs(b, id) != 0 {
		t.Error("l'ancien planning doit être désactivé, dénotifié et renommé")
	}
	if pn := planningParNom(b, "Paperless : documents"); pn == nil || pn["enabled"] != true {
		t.Error("le nouveau planning doit exister sous le nom du job")
	}
	// rejeu : idempotent
	b.zb.Appels = nil
	if _, err := b.lancer(false, false); err != nil || len(b.ecrituresZB()) != 0 {
		t.Errorf("rejeu : %v %v", err, b.ecrituresZB())
	}
}

func TestAgentJamaisInterrogeSansJobAgent(t *testing.T) {
	b := nouveauBancComplet(t)
	var f []sauvegardes.FichierPlan
	for _, x := range b.plan.Fichiers {
		if x.Machine == "" {
			f = append(f, x)
		}
	}
	b.plan.Fichiers = f
	var v []sauvegardes.VolumePlan
	for _, x := range b.plan.Volumes {
		if x.Machine == "" {
			v = append(v, x)
		}
	}
	b.plan.Volumes = v
	b.zb.MachinesDesactivees = true
	r, err := b.lancer(false, false)
	if err != nil || r.Echecs != 0 {
		t.Fatalf("%v %+v", err, r.Elements)
	}
	for _, a := range b.zb.Appels {
		if strings.Contains(a, "source-machines") {
			t.Errorf("aucun appel à la liste des machines sans job agent : %s", a)
		}
	}
}

// agentIndisponible : le job de la machine distante est « non synchronisé », les autres sont synchronisés, sans échec global.
func verifierNonSynchronise(t *testing.T, b *banc, motif string) {
	t.Helper()
	r, err := b.lancer(false, false)
	if err != nil || r.Echecs != 0 {
		t.Fatalf("aucun échec global attendu : %v %+v", err, r.Elements)
	}
	avert := strings.Join(r.Avertir, "\n")
	if !strings.Contains(avert, "non synchronisé : volume cloud-infra/project/app-data") || !strings.Contains(avert, motif) {
		t.Errorf("avertissement actionnable %q attendu : %v", motif, r.Avertir)
	}
	if planningParNom(b, "Headscale : base SQLite") != nil {
		t.Error("le job de la machine indisponible ne doit pas être créé")
	}
	if planningParNom(b, "Paperless : documents") == nil || planningParNom(b, "Immich : photos") == nil {
		t.Error("les jobs locaux doivent être synchronisés")
	}
}

func TestAgentsDesactives503(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.MachinesDesactivees = true
	verifierNonSynchronise(t, b, "ENABLE_REMOTE_AGENTS=true")
}

func TestMachineNonEnrolee(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.Machines = nil
	verifierNonSynchronise(t, b, "enrôlez la machine")
}

func TestMachineHorsLigne(t *testing.T) {
	b := nouveauBancComplet(t)
	b.zb.Machines[0]["status"] = "offline"
	verifierNonSynchronise(t, b, "hors ligne")
}

func TestVolumeAgentRelativePathRacineEtIdempotence(t *testing.T) {
	b := nouveauBancComplet(t)
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	var vol map[string]any
	for _, v := range b.zb.Volumes {
		if v["name"] == "cloud-infra/project/app-data" {
			vol = v
		}
	}
	if vol == nil {
		t.Fatalf("volume de l'agent absent : %v", b.zb.Volumes)
	}
	if vol["relativePath"] != "" {
		t.Errorf("la racine de confiance est désignée par un chemin relatif vide : %q", vol["relativePath"])
	}
	if loc := vol["sourceLocation"].(map[string]any); loc["location"] != "app-data" || loc["path"] != "app-data" {
		t.Errorf("emplacement relu : %v", loc)
	}
	// rejeu : la comparaison avec le volume relu ne recrée ni ne modifie rien
	b.zb.Appels = nil
	if _, err := b.lancer(false, false); err != nil || len(b.ecrituresZB()) != 0 {
		t.Errorf("rejeu : %v %v", err, b.ecrituresZB())
	}
}

func TestFauxZerobyteRefuseUnCheminAbsolu(t *testing.T) {
	b := nouveauBancComplet(t)
	srv := httptest.NewServer(b.zb)
	defer srv.Close()
	c := zerobyte.New(srv.URL, cleZerobyte)
	_, err := c.CreerVolume(context.Background(), zerobyte.CreationVolume{SourceKind: "filesystem", Name: "x", AgentID: "agent-1", TrustedRootID: "root-1", RelativePath: "/"})
	if err == nil || !strings.Contains(err.Error(), "Trusted source path must be relative") {
		t.Errorf("« / » doit être refusé comme par Zerobyte : %v", err)
	}
	v, err := c.CreerVolume(context.Background(), zerobyte.CreationVolume{SourceKind: "filesystem", Name: "y", AgentID: "agent-1", TrustedRootID: "root-1", RelativePath: "./sous//dossier/"})
	if err != nil || v.SourceLocation == nil || v.SourceLocation.Path != "app-data/sous/dossier" {
		t.Errorf("sous-chemin normalisé : %+v %v", v, err)
	}
}

// ---- migration du nommage « <namespace>/<nom> » → « <nom> » ----

func premierFichier(b *banc) sauvegardes.FichierPlan {
	for _, f := range b.plan.Fichiers {
		if f.Machine == "" {
			return f
		}
	}
	panic("aucun job files local dans le plan")
}

// vieillirPlanning : synchronise une première fois puis redonne à un planning créé son ancien nom « <namespace>/<nom> » (état laissé par l'ancienne version).
func (b *banc) vieillirPlanning(f sauvegardes.FichierPlan) int {
	b.t.Helper()
	if _, err := b.lancer(false, false); err != nil {
		b.t.Fatal(err)
	}
	for _, p := range b.zb.Plannings {
		if p["name"] == f.Planning {
			p["name"] = f.Namespace + "/" + f.Planning
			return p["id"].(int)
		}
	}
	b.t.Fatalf("planning %q non créé", f.Planning)
	return 0
}

func TestMigrationNommageRenommeSurPlaceSansDoublon(t *testing.T) {
	b := nouveauBancComplet(t)
	f := premierFichier(b)
	ancien := f.Namespace + "/" + f.Planning
	id := b.vieillirPlanning(f)
	n := len(b.zb.Plannings)
	r, err := b.lancer(false, false)
	if err != nil || r.Echecs != 0 {
		for _, e := range r.Elements {
			if e.Action == Echec {
				t.Logf("ECHEC %s %s : %s", e.Type, e.Cle, e.Detail)
			}
		}
		t.Fatalf("%v", err)
	}
	if planningParNom(b, ancien) != nil {
		t.Error("l'ancien nom ne doit plus exister")
	}
	pn := planningParNom(b, f.Planning)
	if pn == nil || pn["id"] != id {
		t.Fatalf("le planning doit être renommé sur place (même id %d) : %v", id, pn)
	}
	nouveaux := 0
	for _, p := range b.zb.Plannings {
		if p["name"] == f.Planning {
			nouveaux++
		}
	}
	if nouveaux != 1 || len(b.zb.Plannings) < n {
		t.Errorf("aucun doublon attendu : %d", nouveaux)
	}
	trouve := false
	for _, e := range r.Elements {
		trouve = trouve || (e.Type == "tache" && strings.Contains(e.Detail, "renommé de « "+ancien+" »"))
	}
	if !trouve {
		t.Errorf("rapport « renommé de X en Y » absent : %+v", r.Elements)
	}
	// rejeu : idempotent
	b.zb.Appels = nil
	if _, err := b.lancer(false, false); err != nil || len(b.ecrituresZB()) != 0 {
		t.Errorf("rejeu : %v %v", err, b.ecrituresZB())
	}
}

func TestMigrationNommageCollisionRienEcrit(t *testing.T) {
	b := nouveauBancComplet(t)
	f := premierFichier(b)
	b.vieillirPlanning(f)
	b.zb.AjouterPlanningHistorique(f.Planning, "volume-perso", "dep", true)
	b.zb.Appels = nil
	r, err := b.lancer(false, false)
	if err == nil && r.Echecs == 0 {
		t.Fatal("la collision doit être une erreur")
	}
	if e := b.ecrituresZB(); len(e) != 0 {
		t.Errorf("rien ne doit être écrit avant l'erreur : %v", e)
	}
}

func TestMigrationNommageIgnoreNamespaceInconnuNomInconnuEtNonGere(t *testing.T) {
	b := nouveauBancComplet(t)
	f := premierFichier(b)
	b.zb.AjouterPlanningHistorique("inconnu/"+f.Planning, "cloud-infra/local/app-data", "dep", true)
	b.zb.AjouterPlanningHistorique(f.Namespace+"/nom qui ne correspond a aucun job", "cloud-infra/local/app-data", "dep", true)
	b.zb.AjouterPlanningHistorique(f.Namespace+"/"+f.Planning, "volume-perso", "dep", true) // non géré
	if _, err := b.lancer(false, false); err != nil {
		t.Fatal(err)
	}
	for _, nom := range []string{"inconnu/" + f.Planning, f.Namespace + "/nom qui ne correspond a aucun job", f.Namespace + "/" + f.Planning} {
		if planningParNom(b, nom) == nil {
			t.Errorf("%q ne doit pas être renommé", nom)
		}
	}
}

func TestMigrationNommageSimulationNeRienEcrit(t *testing.T) {
	b := nouveauBancComplet(t)
	f := premierFichier(b)
	b.vieillirPlanning(f)
	b.zb.Appels = nil
	r, err := b.lancer(true, false)
	if err != nil || r.Echecs != 0 {
		t.Fatalf("%v %+v", err, r.Elements)
	}
	if e := b.ecrituresZB(); len(e) != 0 || planningParNom(b, f.Namespace+"/"+f.Planning) == nil {
		t.Errorf("simulation : aucune écriture attendue %v", e)
	}
	for _, e := range r.Elements {
		if e.Type == "tache" && e.Cle == f.Planning && e.Action == SimuleCre {
			t.Error("pas de création simulée : le planning serait renommé")
		}
	}
}
