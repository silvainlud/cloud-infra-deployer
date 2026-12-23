package sauvegardes

import (
	"fmt"
	"path"
	"regexp"
	"strings"
	"time"
)

const (
	MaxJobs       = 200
	MaxNamespaces = 50
)

var (
	reHote  = regexp.MustCompile(`^[A-Za-z0-9]([A-Za-z0-9._-]{0,251}[A-Za-z0-9])?$`)
	reBase  = regexp.MustCompile(`^[A-Za-z0-9_.$-]{0,128}$`)
	reTexte = regexp.MustCompile(`^[^\x00-\x1f]{0,255}$`)
	reSha   = regexp.MustCompile(`^[0-9a-f]{64}$`)
)

// Controler vérifie la forme d'un plan reçu d'un appelant non fiable (gateway) : bornes, jeux de caractères, valeurs
// énumérées. Les noms servent à fabriquer des noms de variables d'environnement (secrets) : ils sont donc très contraints.
// Les URL du plan ne sont pas contrôlées ici : la gateway les remplace par sa propre configuration.
func (p *Plan) Controler() error {
	var e []string
	add := func(f string, a ...any) { e = append(e, fmt.Sprintf(f, a...)) }
	if p.Version != VersionPlan {
		add("version de plan %d inconnue", p.Version)
	}
	if p.SHA256 != "" && !reSha.MatchString(p.SHA256) {
		add("sha256 invalide")
	}
	if len(p.Jobs)+len(p.Fichiers) == 0 || len(p.Jobs) > MaxJobs || len(p.Fichiers) > MaxJobs || len(p.Namespaces) > MaxNamespaces || len(p.Volumes) > MaxJobs {
		add("nombre de jobs (1 à %d par type) ou de namespaces (≤ %d) hors bornes", MaxJobs, MaxNamespaces)
		return fmt.Errorf("plan invalide : %s", strings.Join(e, " ; "))
	}
	ns := map[string]bool{}
	for _, n := range p.Namespaces {
		if !reCle.MatchString(n.Cle) || strings.TrimSpace(n.Nom) == "" || !reTexte.MatchString(n.Nom) || !reTexte.MatchString(n.Description) || !reTexte.MatchString(n.Workspace) || !reTexte.MatchString(n.ProjetHC) || (n.ProjetHCID != "" && !reUUID.MatchString(n.ProjetHCID)) {
			add("namespace %q invalide", n.Cle)
		}
		ns[n.Cle] = true
	}
	for _, j := range p.Jobs {
		if len(j.Identifiants.Ressources) == 0 || len(j.Identifiants.Ressources) > 6 {
			add("job %q : ressources Coolify (coolify.yaml) obligatoires", j.Cle)
		}
		for _, rl := range j.Identifiants.Ressources {
			if !reLienSrv.MatchString(rl.Serveur) || !reLienUUID.MatchString(rl.UUID) || (rl.Type != "application" && rl.Type != "service" && rl.Type != "database") {
				add("job %q : ressource Coolify invalide", j.Cle)
			}
		}
		if len(j.Identifiants.Utilisateur) > 12 || len(j.Identifiants.MotDePasse) > 12 || !reTexte.MatchString(j.Identifiants.UtilisateurDeclare) {
			add("job %q : identifiants invalides", j.Cle)
		}
		for _, n := range append(append([]string{}, j.Identifiants.Utilisateur...), j.Identifiants.MotDePasse...) {
			if !reVarCoolify.MatchString(n) {
				add("job %q : nom de variable d'identifiants invalide", j.Cle)
			}
		}
		controlerCanaux(add, "job "+j.Cle, j.Canaux, j.CanauxDefinis)
	}
	st := map[string]bool{}
	bk := map[string]StockagePlan{}
	for _, s := range p.Stockages {
		if s.Compression != "" && s.Compression != "off" && s.Compression != "auto" && s.Compression != "max" {
			add("stockage %q : compression invalide", s.Cle)
		}
		if !reCle.MatchString(s.Cle) || s.Type != "s3" || !reTexte.MatchString(s.Endpoint) || !reTexte.MatchString(s.Bucket) || !reTexte.MatchString(s.BucketFiles) || !reTexte.MatchString(s.Region) || !reTexte.MatchString(s.Prefix) {
			add("stockage %q invalide", s.Cle)
		}
		if s.Bucket != "" && s.Bucket == s.BucketFiles {
			add("stockage %q : Databasus et Zerobyte doivent avoir chacun leur bucket", s.Cle)
		}
		bk[s.Cle] = s
		st[s.Cle] = true
	}
	for _, j := range p.Jobs {
		if s, ok := bk[j.Stockage]; ok && s.Bucket == "" {
			add("job %q : le stockage %q n'a pas de bucket Databasus", j.Cle, j.Stockage)
		}
	}
	for _, fp := range p.Fichiers {
		if s, ok := bk[fp.Stockage]; ok && s.BucketFiles == "" {
			add("job files %q : le stockage %q n'a pas de bucket Zerobyte (buckets.files)", fp.Cle, fp.Stockage)
		}
	}
	vus, slugs := map[string]bool{}, map[string]bool{}
	for _, j := range p.Jobs {
		l := "job " + j.Cle + " : "
		switch {
		case !reCle.MatchString(j.Cle) || vus[j.Cle]:
			add("%snom invalide ou en double", l)
		case strings.TrimSpace(j.Nom) == "" || !reTexte.MatchString(j.Nom) || len([]rune(j.Nom)) > 100:
			add("%slibellé (nom) invalide", l)
		case !ns[j.Namespace]:
			add("%snamespace %q absent du plan", l, j.Namespace)
		case !st[j.Stockage]:
			add("%sstockage %q absent du plan", l, j.Stockage)
		case !reSlug.MatchString(j.Slug) || slugs[j.Slug]:
			add("%sslug invalide ou en double", l)
		case j.Type != "postgres" && j.Type != "mongodb":
			add("%stype %q inconnu", l, j.Type)
		case !reHote.MatchString(j.Hote):
			add("%shôte invalide", l)
		case j.Chemin == "passerelle" && !HoteTailnetValide(j.Hote):
			add("%shôte de passerelle : une IP tailnet (100.64.0.0/10) est exigée, pas un nom", l)
		case j.Port < 1 || j.Port > 65535:
			add("%sport invalide", l)
		case !reBase.MatchString(j.Base):
			add("%snom de base invalide", l)
		case ValiderCron(j.Cron) != nil || (j.CronLocal != "" && ValiderCron(j.CronLocal) != nil):
			add("%scron invalide", l)
		case !reFuseau.MatchString(j.Fuseau) || fuseauInconnu(j.Fuseau):
			add("%sfuseau invalide", l)
		case j.GraceSec < 60 || j.GraceSec > 31536000:
			add("%sgrâce hors bornes", l)
		case j.Retention.Vide() || j.Retention.negatif():
			add("%srétention vide", l)
		case j.CompteLectureSeule != "creer" && j.CompteLectureSeule != "aucun" && j.CompteLectureSeule != "utiliser_existant":
			add("%scompte_lecture_seule invalide", l)
		}
		vus[j.Cle], slugs[j.Slug] = true, true
	}
	p.controlerFichiers(add, ns, st, slugs)
	if len(e) > 0 {
		return fmt.Errorf("plan invalide : %s", strings.Join(e, " ; "))
	}
	return nil
}

// controlerCanaux : bornes et forme des canaux d'alerte d'un job (même contrôle pour les deux types de jobs).
func controlerCanaux(add func(string, ...any), job string, canaux []CanalAlerte, definis bool) {
	if len(canaux) > 20 || (len(canaux) > 0 && !definis) {
		add("%s : canaux (0 à 20) attendus", job)
	}
	for _, c := range canaux {
		if c.ID != "" {
			if !reUUID.MatchString(c.ID) || !reTypeCanal.MatchString(c.Type) {
				add("%s : canal invalide", job)
			}
			continue
		}
		if strings.TrimSpace(c.Nom) == "" || strings.Contains(c.Nom, ",") || !reTexte.MatchString(c.Nom) || !reTypeCanal.MatchString(c.Type) {
			add("%s : canal invalide", job)
		}
	}
}

var reMachine = regexp.MustCompile(`^[A-Za-z0-9][A-Za-z0-9 ._-]{0,63}$`)

// controlerFichiers : forme des jobs `files` et des volumes du plan (plan reçu d'un appelant non fiable). Les chemins n'ont jamais de
// « .. » ni de « / » initial : ils sont relatifs à la racine d'un volume.
func (p *Plan) controlerFichiers(add func(string, ...any), ns, st, slugs map[string]bool) {
	vols := map[string]bool{}
	for _, v := range p.Volumes {
		l := "volume " + v.Nom + " : "
		switch {
		case !strings.HasPrefix(v.Nom, PrefixeObjetGere) || !reTexte.MatchString(v.Nom) || len(v.Nom) > 128 || vols[v.Nom]:
			add("%snom invalide ou en double (préfixe %s)", l, PrefixeObjetGere)
		case v.Machine != "" && !reMachine.MatchString(v.Machine):
			add("%smachine invalide", l)
		case !strings.HasPrefix(v.Racine, "/") || path.Clean(v.Racine) != v.Racine || v.Racine == "/" || !reTexte.MatchString(v.Racine) || strings.Contains(v.Racine, ".."):
			add("%sracine invalide", l)
		case !reRacineID.MatchString(v.RacineID):
			add("%sidentifiant de racine invalide", l)
		}
		vols[v.Nom] = true
	}
	vus, noms := map[string]bool{}, map[string]bool{}
	for _, j := range p.Fichiers {
		l := "fichiers " + j.Cle + " : "
		switch {
		case !reCle.MatchString(j.Cle) || vus[j.Cle]:
			add("%snom invalide ou en double", l)
		case strings.TrimSpace(j.Nom) == "" || !reTexte.MatchString(j.Nom) || len([]rune(j.Nom)) > 100:
			add("%slibellé (nom) invalide", l)
		case !ns[j.Namespace]:
			add("%snamespace %q absent du plan", l, j.Namespace)
		case j.Planning != j.Namespace+"/"+j.Nom || len([]rune(j.Planning)) > 128 || noms[j.Planning]:
			add("%snom de planning invalide ou en double", l)
		case !st[j.Stockage]:
			add("%sstockage %q absent du plan", l, j.Stockage)
		case !reSlug.MatchString(j.Slug) || slugs[j.Slug]:
			add("%sslug invalide ou en double", l)
		case !vols[j.Volume]:
			add("%svolume %q absent du plan", l, j.Volume)
		case j.Machine != "" && !reMachine.MatchString(j.Machine):
			add("%smachine invalide", l)
		case len(j.IncludePaths) == 0 || len(j.IncludePaths) > 100 || len(j.Sources) > 100:
			add("%sbornes des sources hors limites", l)
		case ValiderCron(j.Cron) != nil:
			add("%scron invalide", l)
		case !reFuseau.MatchString(j.Fuseau) || fuseauInconnu(j.Fuseau):
			add("%sfuseau invalide", l)
		case j.GraceSec < 60 || j.GraceSec > 31536000:
			add("%sgrâce hors bornes", l)
		case j.Retention.Vide() || j.Retention.negatif():
			add("%srétention vide", l)
		case j.Avant != "" && j.Avant != "sqlite" && j.Avant != "garage-meta":
			add("%savant invalide", l)
		case len(j.Exclure) > 100:
			add("%sbornes des exclusions hors limites", l)
		}
		for _, c := range j.IncludePaths {
			if c == "" || strings.HasPrefix(c, "/") || strings.Contains(c, "\x00") || !reTexte.MatchString(c) || path.Clean(c) != c || c == ".." || strings.HasPrefix(c, "../") {
				add("%schemin à inclure invalide", l)
				break
			}
		}
		for _, x := range j.Exclure {
			if strings.TrimSpace(x) == "" || !reTexte.MatchString(x) {
				add("%smotif d'exclusion invalide", l)
				break
			}
		}
		controlerCanaux(add, "fichiers "+j.Cle, j.Canaux, j.CanauxDefinis)
		vus[j.Cle], noms[j.Planning], slugs[j.Slug] = true, true, true
	}
}

var reFuseau = regexp.MustCompile(`^(UTC|[A-Za-z]+(/[A-Za-z_+-]+){1,2})$`)

func fuseauInconnu(z string) bool {
	_, err := time.LoadLocation(z)
	return err != nil
}
