package syncsauv

import (
	"encoding/json"
	"fmt"
	"strings"
	"testing"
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
	if cfg["accessKeyId"] != s3Acces || cfg["secretAccessKey"] != s3Secret || cfg["customPassword"] != mdpRestic || cfg["endpoint"] != "https://s3.example.test" || cfg["bucket"] != "databasus" {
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
		if p["name"] == "media/Paperless : documents" {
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
	// Avertissement : pas de préfixe S3 chez Zerobyte.
	trouve := false
	for _, a := range r.Avertir {
		trouve = trouve || strings.Contains(a, "RACINE du bucket")
	}
	if !trouve {
		t.Errorf("avertissement sur la racine du bucket attendu : %v", r.Avertir)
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
		if p["name"] == "media/Immich : photos" {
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
	b.zb.Plannings = append(b.zb.Plannings, map[string]any{"id": 9003, "shortId": "bORPH", "name": "media/Ancien", "volumeId": 1, "repositoryId": "r000001", "enabled": true, "cronExpression": "0 1 * * *"})
	b.zb.Affectations[9003] = []map[string]any{{"destinationId": 9001, "notifyOnFailure": true}}
	b.zb.Plannings = append(b.zb.Plannings, map[string]any{"id": 9004, "shortId": "bMAIN", "name": "media/Fait main", "volumeId": 1, "repositoryId": "r000001", "enabled": true, "cronExpression": "0 1 * * *"})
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
	if !orph["media/Ancien"] || !orph["cloud-infra/ping-ancien/ok"] || orph["media/Fait main"] || orph["Mon alerte"] {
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
	if !strings.Contains(strings.Join(noms, "|"), "media/Fait main") || strings.Contains(strings.Join(noms, "|"), "media/Ancien") {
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
	for _, motif := range []string{"media/Paperless : documents", "cloud-infra/local/hdd", "/start, /fail"} {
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
