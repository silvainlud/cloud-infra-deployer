package sauvegardes

// Jobs `files` (Zerobyte) : résolution des sources contre les compose du dépôt, regroupement par volume, plan envoyé à la gateway.
// Spécification : cloud-infra/docs/specs/sauvegardes.md.

import (
	"encoding/json"
	"fmt"
	"path"
	"regexp"
	"slices"
	"sort"
	"strings"
)

// VersionPlan : version du plan envoyé à la gateway (2 : `fichiers`, `volumes`, `nom`).
const VersionPlan = 2

// PrefixeObjetGere : marque des objets Zerobyte créés par le deployer (volumes, destinations de notification) : seuls ceux-là peuvent être
// supprimés par lui. Les dépôts restic ne sont jamais supprimés.
const PrefixeObjetGere = "cloud-infra/"

// Sidecar d'instantané : un service de la stack porte ce label, de valeur « sqlite » ou « garage-meta ».
const LabelInstantane = "cloud-infra.sauvegarde.instantane"

// SourceFichier : une source d'un job `files`, résolue.
type SourceFichier struct {
	Declaree string `json:"source"`          // « <serveur>/<stack>#<service>:<chemin dans le conteneur> »
	Hote     string `json:"chemin_hote"`     // déduit du bind mount du compose
	Vu       string `json:"chemin_zerobyte"` // chemin vu par Zerobyte (ou par l'agent)
	Relatif  string `json:"relatif"`         // includePath : relatif à la racine du volume
}

// VolumePlan : un volume Zerobyte, un par machine et racine de disque (le chemin des sources est relatif à cette racine).
type VolumePlan struct {
	Nom string `json:"nom"` // cloud-infra/<machine|local>/<racine>
	// Machine : nom de la machine (agent distant) dans Zerobyte ; vide = agent local de data2.
	Machine  string `json:"machine,omitempty"`
	Racine   string `json:"racine"`    // chemin de la racine vu par la machine (volume managé `directory` pour l'agent local)
	RacineID string `json:"racine_id"` // identifiant de la racine de confiance de l'agent distant (volume `filesystem`) ; informatif en local
}

// FichierPlan : un job `files` résolu.
type FichierPlan struct {
	Cle           string          `json:"cle"`
	Nom           string          `json:"nom"`
	Planning      string          `json:"planning"` // nom du planning Zerobyte : le nom du job (sans namespace)
	Namespace     string          `json:"namespace"`
	Stockage      string          `json:"stockage"`
	Slug          string          `json:"slug"`
	Volume        string          `json:"volume"` // VolumePlan.Nom
	Machine       string          `json:"machine,omitempty"`
	Sources       []SourceFichier `json:"sources"`
	IncludePaths  []string        `json:"include_paths"`
	Exclure       []string        `json:"exclure,omitempty"`
	Cron          string          `json:"cron"` // lu par Zerobyte dans le fuseau de son conteneur : jamais converti en UTC
	Fuseau        string          `json:"fuseau"`
	GraceSec      int             `json:"grace_secondes"`
	CanauxDefinis bool            `json:"canaux_definis"`
	Canaux        []CanalAlerte   `json:"canaux"`
	Retention     Retention       `json:"retention"`
	AChaud        bool            `json:"a_chaud,omitempty"`
	Avant         string          `json:"avant,omitempty"`
	// PingDebut : ping Healthchecks /start par une destination de notification Zerobyte (événement start), jamais par un webhook pre.
	PingDebut bool `json:"ping_debut,omitempty"`
}

var (
	reSourceFichier = regexp.MustCompile(`^([a-z0-9-]+)/([A-Za-z0-9._/-]+)#([A-Za-z0-9._-]+):(/[^\s:]*)$`)
	reRacineID      = regexp.MustCompile(`^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$`)
)

// SourceDeFichier : « <serveur>/<stack>#<service>:<chemin> » décomposé.
type SourceDeFichier struct {
	Source
	Chemin string // chemin dans le conteneur, nettoyé
}

func ParserSourceFichier(v string) (SourceDeFichier, error) {
	m := reSourceFichier.FindStringSubmatch(v)
	if m == nil {
		return SourceDeFichier{}, fmt.Errorf("source %q invalide (attendu <serveur>/<stack>#<service>:<chemin dans le conteneur>)", v)
	}
	cp := path.Clean(m[4])
	if cp == "/" {
		return SourceDeFichier{}, fmt.Errorf("source %q : la racine du conteneur n'est pas une source", v)
	}
	return SourceDeFichier{Source: Source{Serveur: m[1], Stack: strings.Trim(m[2], "/"), Service: m[3]}, Chemin: cp}, nil
}

// racineSource : montage de Zerobyte (ou de l'agent) sous lequel se trouve un chemin hôte.
type racineSource struct {
	Hote      string // chemin hôte du montage
	Conteneur string // chemin du montage côté Zerobyte / agent
	ID        string
}

func idRacine(chemin string) string {
	id := strings.Trim(strings.NewReplacer("/", "-", "_", "-").Replace(strings.TrimPrefix(chemin, "/mnt/")), "-")
	if id == "" {
		id = "racine"
	}
	return id
}

func racinesDeMontages(ms []Montage, seulementMnt bool) []racineSource {
	var out []racineSource
	for _, m := range ms {
		if m.Nature != MontageBind {
			continue
		}
		if seulementMnt && !strings.HasPrefix(m.Conteneur, "/mnt/") {
			continue
		}
		out = append(out, racineSource{Hote: m.Hote, Conteneur: m.Conteneur, ID: idRacine(m.Conteneur)})
	}
	return out
}

// trouverRacine : racine la plus spécifique qui contient le chemin hôte.
func trouverRacine(racines []racineSource, hote string) (racineSource, bool) {
	var best racineSource
	trouve := false
	for _, r := range racines {
		h := strings.TrimSuffix(r.Hote, "/")
		if hote == h || strings.HasPrefix(hote, h+"/") {
			if !trouve || len(h) > len(best.Hote) {
				best, trouve = r, true
			}
		}
	}
	return best, trouve
}

func listeRacines(rs []racineSource) string {
	var l []string
	for _, r := range rs {
		l = append(l, r.Hote+" → "+r.Conteneur)
	}
	if len(l) == 0 {
		return "aucune"
	}
	return strings.Join(l, ", ")
}

// libelleMachine : nom du volume pour une machine.
func libelleMachine(m string) string {
	if m == "" {
		return "local"
	}
	return m
}

// outilFichiers : contexte résolu de Zerobyte pour l'analyse des jobs `files`.
type outilFichiers struct {
	ok       bool
	serveur  string
	racines  []racineSource // montages /mnt/... du service zerobyte (agent local)
	tz       string
	origines []string // WEBHOOK_ALLOWED_ORIGINS
}

func (r *Resultat) analyserOutilZerobyte(f *Fichier, o Options, plan *Plan) outilFichiers {
	var out outilFichiers
	if len(f.Jobs.Files) == 0 {
		return out
	}
	srv, stack, err := ParserStack(f.Zerobyte.Stack)
	if err != nil {
		r.add(Erreur, "", "zerobyte.stack : %v (section zerobyte obligatoire pour jobs.files)", err)
		return out
	}
	c, svc, err := chargerService(o.Depot, srv, stack, f.Zerobyte.Service)
	if err != nil {
		r.add(Erreur, "", "zerobyte : %v", err)
		return out
	}
	out.serveur = srv
	out.ok = true
	env := c.Env(svc)
	out.tz = env["TZ"]
	for _, v := range strings.FieldsFunc(env["WEBHOOK_ALLOWED_ORIGINS"], func(r rune) bool { return r == ',' || r == ' ' }) {
		out.origines = append(out.origines, strings.TrimRight(v, "/"))
	}
	out.racines = racinesDeMontages(c.Montages(svc), true)
	if len(out.racines) == 0 {
		r.add(Erreur, "", "zerobyte : le service %s ne monte aucune source sous /mnt/ (volumes: /mnt/hdd:/mnt/hdd, /app-data:/mnt/app-data…) : rien à sauvegarder", f.Zerobyte.Service)
		out.ok = false
	}
	plan.ZerobyteURL = f.Zerobyte.URL
	if plan.ZerobyteURL == "" {
		plan.ZerobyteURL = DeduireURL(dossierStack(o.Depot, srv, stack), f.Zerobyte.Service)
	}
	// Le fuseau de jobs.yaml doit être celui du conteneur : Zerobyte lit ses cron dans son TZ (cron-parser, tz = fuseau du processus).
	fuseau := fuseauDefaut(f)
	switch {
	case out.tz == "":
		r.add(Avertissement, "", "zerobyte : TZ absent du compose : Zerobyte lirait ses cron en UTC alors que jobs.yaml les écrit en %s", fuseau)
	case out.tz != fuseau:
		r.add(Erreur, "", "zerobyte : TZ=%s du conteneur différent de defauts.fuseau (%s) : les cron des jobs `files` sont lus dans le fuseau du conteneur (sans conversion), le check Healthchecks serait décalé", out.tz, fuseau)
	}
	return out
}

// analyserFichiers valide les jobs `files` et alimente plan.Fichiers et plan.Volumes. slugs, canalNS et noms sont partagés avec les
// jobs `database` : mêmes slugs de check pour tout le fichier.
func (r *Resultat) analyserFichiers(f *Fichier, o Options, plan *Plan, slugs, canalNS, noms map[string]string, env func(string) (string, bool)) {
	if len(f.Jobs.Files) == 0 {
		return
	}
	ou := r.analyserOutilZerobyte(f, o, plan)
	creer, errCreer := CreerPlannings(env)
	retirer, errRetirer := RetirerAnciens(env)
	if adopter, err := AdopterDepotExistant(env); err != nil {
		r.add(Erreur, "", "%v", err)
	} else if adopter {
		r.add(Avertissement, "", "%s=true : si le bucket contient déjà un dépôt restic, il sera enregistré dans Zerobyte tel quel (mot de passe RESTIC_<STOCKAGE>_PASSWORD identique à celui qui l'a initialisé) au lieu d'être initialisé ; à repasser à false ensuite", VarAdopterDepot)
	}
	if errRetirer != nil {
		r.add(Erreur, "", "%v", errRetirer)
	}
	if errCreer == nil && errRetirer == nil && retirer && !creer {
		r.add(Erreur, "", "%s=true avec %s=false refusé : on couperait les anciennes sauvegardes sans que les nouvelles existent (passer d'abord %s à true)", VarRetirerAnciens, VarCreerPlannings, VarCreerPlannings)
	} else if retirer {
		r.add(Avertissement, "", "%s=true : à l'application, les plannings Zerobyte non gérés par le deployer seront désactivés, privés de leurs notifications, renommés « [OLD] … » et leurs destinations de notification devenues inutiles supprimées (sauvegarde existante de Zerobyte conseillée)", VarRetirerAnciens)
	}
	if errCreer != nil {
		r.add(Erreur, "", "%v", errCreer)
	} else if !creer {
		r.add(Info, "", "%s=false (ou absente) : première étape, la synchronisation ne créera que le dépôt restic et les checks Healthchecks des jobs `files` ; aucun volume, planning ni destination Zerobyte", VarCreerPlannings)
	}
	if rt := f.Defauts.Files.Retention; rt != nil && (rt.Vide() || rt.negatif()) {
		r.add(Erreur, "", "defauts.files.retention : au moins un niveau positif est obligatoire")
	}
	// Domaine de ping : les destinations de notification de Zerobyte l'exigent dans WEBHOOK_ALLOWED_ORIGINS.
	if ou.ok && plan.HCPingURL != "" {
		oPing := origine(plan.HCPingURL)
		autorise := false
		for _, a := range ou.origines {
			autorise = autorise || strings.EqualFold(a, oPing)
		}
		if !autorise {
			r.add(Erreur, "", "zerobyte : WEBHOOK_ALLOWED_ORIGINS (%s) ne contient pas l'origine du ping Healthchecks %s : Zerobyte refuserait les destinations de notification", strings.Join(ou.origines, ","), oPing)
		}
	}
	// Agents distants
	type agentRes struct {
		serveur string
		racines []racineSource
		machine string
		compose bool
		ok      bool
	}
	agents := map[string]*agentRes{}
	for _, k := range sortedKeys(f.Agents) {
		a := f.Agents[k]
		ar := &agentRes{machine: a.Machine}
		agents[k] = ar
		if ar.machine == "" {
			ar.machine = k
		}
		if !reCle.MatchString(k) {
			r.add(Erreur, "", "agent %q : identifiant invalide (minuscules, chiffres, tirets)", k)
			continue
		}
		srv, stack, err := ParserStack(a.Stack)
		if err != nil {
			r.add(Erreur, "", "agent %q : %v", k, err)
			continue
		}
		ar.serveur, ar.ok = srv, true
		c, err := LireCompose(dossierStack(o.Depot, srv, stack))
		if err != nil {
			r.add(Avertissement, "", "agent %q : la stack %s n'existe pas encore (%v) : à créer (image zerobyte-agent de la même version que le serveur, ENABLE_REMOTE_AGENTS=true sur Zerobyte) avant d'appliquer les jobs qui l'utilisent ; les chemins sont supposés identiques sur l'agent", k, a.Stack, err)
			continue
		}
		svc := c.Services[a.Service]
		if svc == nil {
			r.add(Erreur, "", "agent %q : service %q absent de %s", k, a.Service, c.Chemin)
			ar.ok = false
			continue
		}
		ar.compose = true
		// Les dossiers d'état de l'agent (configuration enrôlée, cache restic) sont montés en écriture : ce ne sont pas des racines à sauvegarder.
		for _, rs := range racinesDeMontages(c.Montages(svc), false) {
			if rs.Conteneur != "/var/lib/zerobyte-agent" && rs.Conteneur != "/var/cache/zerobyte-agent" {
				ar.racines = append(ar.racines, rs)
			}
		}
		if len(ar.racines) == 0 {
			r.add(Erreur, "", "agent %q : le service %s ne monte aucun chemin hôte : rien à sauvegarder", k, a.Service)
			ar.ok = false
		}
		// ZEROBYTE_AGENT_ROOTS (JSON) : doit déclarer chaque racine (id et chemin) utilisée par les jobs.
		if brut := c.Env(svc)["ZEROBYTE_AGENT_ROOTS"]; brut != "" {
			var racines []struct{ ID, Path string }
			if err := json.Unmarshal([]byte(brut), &racines); err != nil {
				r.add(Erreur, "", "agent %q : ZEROBYTE_AGENT_ROOTS n'est pas du JSON valide", k)
			} else {
				for _, rs := range ar.racines {
					trouve := false
					for _, x := range racines {
						trouve = trouve || (x.ID == rs.ID && x.Path == rs.Conteneur)
					}
					if !trouve {
						r.add(Avertissement, "", "agent %q : ZEROBYTE_AGENT_ROOTS ne déclare pas la racine {\"id\":%q,\"path\":%q} (montage %s) : Zerobyte refuserait le volume", k, rs.ID, rs.Conteneur, rs.Hote)
					}
				}
			}
		}
	}
	vols := map[string]VolumePlan{}
	desactives := 0
	planningsVus := map[string]string{}
	for _, cle := range f.NomsFichiers() {
		j := f.Jobs.Files[cle]
		fp := FichierPlan{Cle: cle, Nom: strings.TrimSpace(j.Nom), Namespace: j.Namespace, Fuseau: fuseauDefaut(f), Cron: j.Cron, AChaud: j.AChaud, Avant: j.Avant, Exclure: slices.Clone(j.Exclure)}
		if !reCle.MatchString(cle) {
			r.add(Erreur, cle, "nom de job invalide (minuscules, chiffres, tirets)")
		}
		verifierNom(r, cle, "files", fp.Nom, j.Namespace, noms)
		if _, ok := f.Namespaces[j.Namespace]; !ok {
			r.add(Erreur, cle, "namespace %q non défini", j.Namespace)
		}
		fp.Planning = fp.Nom
		if autre, dup := planningsVus[fp.Planning]; dup {
			r.add(Erreur, cle, "nom %q déjà porté par le job files %s : les noms de plannings Zerobyte sont uniques (sans namespace)", fp.Nom, autre)
		}
		planningsVus[fp.Planning] = cle
		fp.PingDebut = PingDebut(j, f.Defauts.Files)
		if len([]rune(fp.Planning)) > 128 {
			r.add(Erreur, cle, "nom du planning %q trop long (128 caractères au plus)", fp.Planning)
		}
		// stockage
		fp.Stockage = j.Stockage
		if fp.Stockage == "" {
			fp.Stockage = f.Defauts.Stockage
		}
		if st, ok := f.Stockages[fp.Stockage]; !ok {
			r.add(Erreur, cle, "stockage %q non défini", fp.Stockage)
		} else if st.Type != "s3" {
			r.add(Erreur, cle, "stockage %q : seul le type s3 est pris en charge par Zerobyte", fp.Stockage)
		}
		// rétention : jamais vide (un planning Zerobyte sans rétention n'oublie jamais rien : le dépôt grossirait sans fin)
		switch {
		case j.Retention != nil:
			fp.Retention = *j.Retention
		case f.Defauts.Files.Retention != nil:
			fp.Retention = *f.Defauts.Files.Retention
		}
		if fp.Retention.Vide() || fp.Retention.negatif() {
			r.add(Erreur, cle, "rétention absente ou vide : définissez retention ou defauts.files.retention (au moins un niveau positif ; un planning sans rétention ne supprime jamais rien)")
		}
		if err := ValiderCron(j.Cron); err != nil {
			r.add(Erreur, cle, "%v", err)
		}
		ck := r.resoudreCheck(f, cle, j.Namespace, j.Check, f.Defauts.Files.Check, slugs, canalNS)
		fp.Slug, fp.GraceSec, fp.Canaux, fp.CanauxDefinis = ck.Slug, ck.GraceSec, ck.Canaux, ck.Definis
		if j.Avant != "" && j.Avant != "sqlite" && j.Avant != "garage-meta" {
			r.add(Erreur, cle, "avant: %q inconnu (sqlite ou garage-meta)", j.Avant)
		}
		for _, x := range j.Exclure {
			if strings.TrimSpace(x) == "" || !reTexte.MatchString(x) {
				r.add(Erreur, cle, "exclure : motif vide ou invalide")
			}
		}
		if o.VerifierSecrets && j.EstActif() {
			noms := []string{VarAPIHC(j.Namespace), VarZerobyteAPI}
			if st, ok := f.Stockages[fp.Stockage]; ok && st.Type == "s3" {
				noms = append(noms, VarS3Acces(fp.Stockage), VarS3Secret(fp.Stockage), VarResticMdp(fp.Stockage))
			}
			for _, n := range noms {
				if v, ok := env(n); !ok || v == "" {
					r.add(Erreur, cle, "variable d'environnement %s absente", n)
				}
			}
		}
		if !j.EstActif() {
			desactives++
			r.add(Info, cle, "job `files` désactivé (actif: false) : décrit mais non synchronisé")
			continue
		}
		if len(j.Sources) == 0 {
			r.add(Erreur, cle, "sources : au moins une source « <serveur>/<stack>#<service>:<chemin> » est obligatoire")
			continue
		}
		if !ou.ok {
			continue
		}
		// machine
		var agent *agentRes
		if j.Agent != "" {
			agent = agents[j.Agent]
			if agent == nil {
				r.add(Erreur, cle, "agent %q absent de la section agents", j.Agent)
				continue
			}
			if !agent.ok {
				r.add(Erreur, cle, "agent %q invalide (voir les erreurs de la section agents)", j.Agent)
				continue
			}
			fp.Machine = agent.machine
		}
		var racine *racineSource
		aChaudRequis, aBase := false, false
		sidecarVu := map[string]bool{}
		okJob := true
		vu := map[string]bool{}
		for _, decl := range j.Sources {
			src, err := ParserSourceFichier(decl)
			if err != nil {
				r.add(Erreur, cle, "%v", err)
				okJob = false
				continue
			}
			if agent == nil && src.Serveur != ou.serveur {
				r.add(Erreur, cle, "source %s : sur le serveur %q, alors que le Zerobyte local est sur %q ; ajoutez agent: pour une machine distante", decl, src.Serveur, ou.serveur)
				okJob = false
				continue
			}
			if agent != nil && src.Serveur != agent.serveur {
				r.add(Erreur, cle, "source %s : sur le serveur %q, alors que l'agent %q est sur %q", decl, src.Serveur, j.Agent, agent.serveur)
				okJob = false
				continue
			}
			c, svc, err := chargerService(o.Depot, src.Serveur, src.Stack, src.Service)
			if err != nil {
				r.add(Erreur, cle, "source %s : %v", decl, err)
				okJob = false
				continue
			}
			hote, err := CheminHote(c.Montages(svc), src.Chemin)
			if err != nil {
				r.add(Erreur, cle, "source %s : %v", decl, err)
				okJob = false
				continue
			}
			var rs racineSource
			var trouve bool
			switch {
			case agent == nil:
				rs, trouve = trouverRacine(ou.racines, hote)
				if !trouve {
					r.add(Erreur, cle, "source %s : le chemin hôte %s n'est sous aucun montage de Zerobyte (%s)", decl, hote, listeRacines(ou.racines))
				}
			case agent.compose:
				rs, trouve = trouverRacine(agent.racines, hote)
				if !trouve {
					r.add(Erreur, cle, "source %s : le chemin hôte %s n'est sous aucun montage de l'agent %s (%s)", decl, hote, j.Agent, listeRacines(agent.racines))
				}
			default: // agent pas encore créé : chemins identiques, racine = premier segment
				seg := strings.SplitN(strings.TrimPrefix(hote, "/"), "/", 2)[0]
				rs, trouve = racineSource{Hote: "/" + seg, Conteneur: "/" + seg, ID: idRacine("/" + seg)}, seg != ""
			}
			if !trouve {
				okJob = false
				continue
			}
			if racine != nil && racine.Conteneur != rs.Conteneur {
				r.add(Erreur, cle, "sources sur deux racines (%s et %s) : scindez le job (un job = une machine et une racine de disque)", racine.Conteneur, rs.Conteneur)
				okJob = false
				continue
			}
			racine = &rs
			vue := path.Clean(rs.Conteneur + strings.TrimPrefix(hote, strings.TrimSuffix(rs.Hote, "/")))
			rel := strings.TrimPrefix(vue, strings.TrimSuffix(rs.Conteneur, "/")+"/")
			if vue == strings.TrimSuffix(rs.Conteneur, "/") {
				r.add(Erreur, cle, "source %s : couvre toute la racine %s ; désignez un sous-dossier", decl, rs.Conteneur)
				okJob = false
				continue
			}
			if !vu[rel] {
				vu[rel] = true
				fp.IncludePaths = append(fp.IncludePaths, rel)
			}
			fp.Sources = append(fp.Sources, SourceFichier{Declaree: decl, Hote: hote, Vu: vue, Relatif: rel})
			// copie à chaud d'un répertoire de données de base
			if MoteurDeImage(svc.Image) != "" {
				aBase = true
				aChaudRequis = true
			}
			// instantané cohérent requis (sidecar du compose de la stack)
			// garage-meta : l'instantané automatique de Garage (metadata_auto_snapshot_interval, répertoire meta/snapshots) est la copie cohérente ;
			// la base vive (meta/db.lmdb) est exclue d'office : une copie à chaud de LMDB est incohérente.
			if j.Avant == "garage-meta" && path.Base(src.Chemin) == "meta" {
				fp.Exclure = append(fp.Exclure, rel+"/db.lmdb")
			}
			if cleAvant := src.Serveur + "/" + src.Stack; j.Avant == "garage-meta" && !sidecarVu[cleAvant] && !sidecarInstantane(c, j.Avant) {
				sidecarVu[cleAvant] = true // une seule erreur par stack, même si plusieurs sources en viennent
				r.add(Erreur, cle, "avant: %s : le compose de %s/%s ne porte aucun service avec le label %s=%s (label sur le service garage et metadata_auto_snapshot_interval dans garage.toml, instantané : voir docs/specs/sauvegardes.md) ; ou désactivez le job (actif: false) en attendant", j.Avant, src.Serveur, src.Stack, LabelInstantane, j.Avant)
				okJob = false
			}
		}
		sort.Strings(fp.IncludePaths)
		if j.Avant == "sqlite" && okJob {
			r.add(Info, cle, "avant: sqlite : base SQLite copiée à chaud, sans sidecar d'instantané (mode WAL : la copie est celle d'un arrêt brutal, récupérable au redémarrage de la base)")
		}
		if aChaudRequis && !j.AChaud {
			r.add(Avertissement, cle, "une source est un répertoire de données de base (PostgreSQL/MongoDB) copié en marche : cohérent seulement « après crash », jamais garanti (le dump Databasus reste la référence) ; ajoutez a_chaud: true pour accepter ce risque")
		}
		if j.AChaud && !aBase {
			r.add(Info, cle, "a_chaud: true sans source de base de données : sans effet")
		}
		if j.AChaud && aBase {
			r.add(Info, cle, "volume de base de données copié à chaud (a_chaud: true) : le dump Databasus reste la sauvegarde de référence")
		}
		if !okJob || racine == nil {
			continue
		}
		v := VolumePlan{Nom: PrefixeObjetGere + libelleMachine(fp.Machine) + "/" + racine.ID, Machine: fp.Machine, Racine: racine.Conteneur, RacineID: racine.ID}
		if !reRacineID.MatchString(racine.ID) {
			r.add(Erreur, cle, "racine %q : identifiant invalide", racine.ID)
			continue
		}
		if prev, dup := vols[v.Nom]; dup && prev.Racine != v.Racine {
			r.add(Erreur, cle, "volume %s : deux racines différentes (%s, %s)", v.Nom, prev.Racine, v.Racine)
			continue
		}
		vols[v.Nom] = v
		fp.Volume = v.Nom
		plan.Fichiers = append(plan.Fichiers, fp)
	}
	for _, k := range sortedKeys(vols) {
		plan.Volumes = append(plan.Volumes, vols[k])
	}
	if len(plan.Fichiers) > 0 && plan.ZerobyteURL == "" {
		r.add(Avertissement, "", "zerobyte : URL de l'API introuvable (endpoint.md de la stack, ligne « | %s | » avec un domaine https) : la gateway utilise zerobyte_url de sa configuration", f.Zerobyte.Service)
	}
	if o.VerifierSecrets && len(plan.Fichiers) > 0 {
		if v, ok := env(VarZerobyteAPI); !ok || v == "" {
			r.add(Erreur, "", "variable d'environnement %s absente", VarZerobyteAPI)
		}
	}
	_ = desactives
}

// sidecarInstantane : un service de la stack porte le label d'instantané de ce type.
func sidecarInstantane(c *Compose, avant string) bool {
	for _, s := range c.Services {
		if s != nil && s.Labels[LabelInstantane] == avant {
			return true
		}
	}
	return false
}

// controlerVariablesFichiers : variables propres aux jobs `files` déclarées dans l'environnement du service de la gateway.
func controlerVariablesFichiers(f *Fichier, o Options, r *Resultat, plan *Plan) {
	if len(plan.Fichiers) == 0 {
		return
	}
	d := f.Deployer
	if d.Stack == "" {
		d.Stack = "project/deploy-gateway"
	}
	if d.Service == "" {
		d.Service = "deploy-gateway"
	}
	srv, stack, err := ParserStack(d.Stack)
	if err != nil {
		return // déjà signalé par controlerVariablesGateway
	}
	_, svc, e := chargerService(o.Depot, srv, stack, d.Service)
	if e != nil {
		return
	}
	vus := map[string]bool{}
	attendues := []string{VarZerobyteAPI, VarCreerPlannings, VarRetirerAnciens, VarAdopterDepot}
	for _, fp := range plan.Fichiers {
		if !vus[fp.Stockage] {
			vus[fp.Stockage] = true
			attendues = append(attendues, VarS3Acces(fp.Stockage), VarS3Secret(fp.Stockage), VarResticMdp(fp.Stockage))
		}
	}
	for _, v := range attendues {
		if _, ok := svc.Environment[v]; !ok {
			r.add(Erreur, "", "variable %s non déclarée dans l'environnement du service %s (%s) : ajoutez-la à compose.yaml (jobs `files`)", v, d.Service, d.Stack)
		}
	}
}
