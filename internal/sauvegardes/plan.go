package sauvegardes

import (
	"fmt"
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
	if p.Version != 1 {
		add("version de plan %d inconnue", p.Version)
	}
	if p.SHA256 != "" && !reSha.MatchString(p.SHA256) {
		add("sha256 invalide")
	}
	if len(p.Jobs) == 0 || len(p.Jobs) > MaxJobs || len(p.Namespaces) > MaxNamespaces {
		add("nombre de jobs (1 à %d) ou de namespaces (≤ %d) hors bornes", MaxJobs, MaxNamespaces)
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
		if len(j.Canaux) > 20 || (len(j.Canaux) > 0 && !j.CanauxDefinis) {
			add("job %q : canaux (0 à 20) attendus", j.Cle)
		}
		for _, c := range j.Canaux {
			if c.ID != "" {
				if !reUUID.MatchString(c.ID) || !reTypeCanal.MatchString(c.Type) {
					add("job %q : canal invalide", j.Cle)
				}
				continue
			}
			if strings.TrimSpace(c.Nom) == "" || strings.Contains(c.Nom, ",") || !reTexte.MatchString(c.Nom) || !reTypeCanal.MatchString(c.Type) {
				add("job %q : canal invalide", j.Cle)
			}
		}
	}
	st := map[string]bool{}
	for _, s := range p.Stockages {
		if !reCle.MatchString(s.Cle) || s.Type != "s3" || !reTexte.MatchString(s.Endpoint) || !reTexte.MatchString(s.Bucket) || s.Bucket == "" || !reTexte.MatchString(s.Region) || !reTexte.MatchString(s.Prefix) {
			add("stockage %q invalide", s.Cle)
		}
		st[s.Cle] = true
	}
	vus, slugs := map[string]bool{}, map[string]bool{}
	for _, j := range p.Jobs {
		l := "job " + j.Cle + " : "
		switch {
		case !reCle.MatchString(j.Cle) || vus[j.Cle]:
			add("%snom invalide ou en double", l)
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
	if len(e) > 0 {
		return fmt.Errorf("plan invalide : %s", strings.Join(e, " ; "))
	}
	return nil
}

var reFuseau = regexp.MustCompile(`^(UTC|[A-Za-z]+(/[A-Za-z_+-]+){1,2})$`)

func fuseauInconnu(z string) bool {
	_, err := time.LoadLocation(z)
	return err != nil
}
