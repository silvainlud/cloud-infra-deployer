package syncsauv

import (
	"errors"
	"fmt"
	"slices"
	"sort"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/diag"
	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

// Phase Zerobyte : dépôts restic (S3), volumes, destinations de notification « generic » (ping Healthchecks), plannings et rattachements.
// Les objets créés par le deployer se reconnaissent à leur nom : volumes et destinations commencent par « cloud-infra/ » ; un planning est
// géré s'il porte le préfixe d'un namespace connu ET une destination « cloud-infra/… ». Seuls ces objets peuvent être supprimés (option
// SupprimerOrphelins) ; les dépôts ne le sont jamais (les snapshots y vivent).

const aCreer = "(à créer)"

func nomDestination(f sauvegardes.FichierPlan, suffixe string) string {
	return sauvegardes.PrefixeObjetGere + "ping-" + f.Slug + "/" + suffixe
}

func versRetention(r sauvegardes.Retention) zerobyte.Retention {
	return zerobyte.Retention{KeepHourly: r.Horaires, KeepDaily: r.Quotidiennes, KeepWeekly: r.Hebdomadaires, KeepMonthly: r.Mensuelles, KeepYearly: r.Annuelles}
}

func memesListes(a, b []string) bool {
	a, b = slices.Clone(a), slices.Clone(b)
	slices.Sort(a)
	slices.Sort(b)
	return slices.Equal(a, b)
}

func (s *synchro) zerobyte() {
	zc := s.d.Zerobyte
	lg := s.o.journal()
	depots, err := zc.Depots(s.ctx)
	if err != nil {
		s.echec("depot", "(liste)", "", err)
		return
	}
	fichiers := slices.Clone(s.p.Fichiers)
	sort.Slice(fichiers, func(i, j int) bool { return fichiers[i].Cle < fichiers[j].Cle })
	if !s.creerPlannings {
		// Première étape : seul le dépôt restic est lu et éventuellement créé. Rien d'autre n'est lu ni écrit côté Zerobyte (aucune suppression).
		s.zbDepots(fichiers, depots)
		s.zbPremiereEtape(fichiers)
		lg.Info("📁 Zerobyte terminé (plannings non créés : " + sauvegardes.VarCreerPlannings + "=false)")
		return
	}
	volumes, err := zc.Volumes(s.ctx)
	if err != nil {
		s.echec("volume", "(liste)", "", err)
		return
	}
	dests, err := zc.Destinations(s.ctx)
	if err != nil {
		s.echec("destination", "(liste)", "", err)
		return
	}
	plannings, err := zc.Plannings(s.ctx)
	if err != nil {
		s.echec("tache", "(liste)", "", err)
		return
	}

	// Migration du nommage « <namespace>/<nom> » → « <nom> » : renommage sur place des plannings gérés (aucun doublon, historique conservé).
	if !s.zbMigrerNoms(fichiers, plannings) {
		return
	}
	// Collision : un planning non géré porte déjà le nom d'un job. Jamais adopté ni écrasé : erreur avant toute écriture, ou (RETIRER_ANCIENS=true)
	// passage en [OLD] AVANT la création des nouveaux.
	var collisions []string
	for _, f := range fichiers {
		for _, p := range plannings {
			if p.Name == f.Planning && !gere(p) {
				collisions = append(collisions, f.Planning)
			}
		}
	}
	if len(collisions) > 0 && !s.retirerAnciens {
		for _, nom := range collisions {
			s.echec("tache", nom, "", fmt.Errorf("un planning existant non géré porte déjà le nom %q : renommez-le dans Zerobyte, ou activez %s=true pour le passer en [OLD] (rien n'a été écrit dans Zerobyte)", nom, sauvegardes.VarRetirerAnciens))
		}
		return
	}
	idDepot := s.zbDepots(fichiers, depots)
	idVolume := s.zbVolumes(volumes)
	idDest := s.zbDestinations(fichiers, dests)
	pourCreation := plannings
	if s.retirerAnciens && len(collisions) > 0 {
		pourCreation = nil
		vc := map[string]bool{}
		for _, nom := range collisions {
			vc[nom] = true
		}
		s.zbAnciens(plannings, vc, true)
		for _, p := range plannings {
			if !(vc[p.Name] && !gere(p)) { // les anciens renommés libèrent leur nom pour les nouveaux plannings
				pourCreation = append(pourCreation, p)
			}
		}
	}
	voulus := s.zbPlannings(fichiers, pourCreation, dests, idDepot, idVolume, idDest)
	s.zbOrphelins(plannings, volumes, dests, voulus, idVolume, idDest)
	if s.retirerAnciens {
		// Après la création et la mise à jour des nouveaux plannings : les anciens ne sont coupés qu'une fois les nouveaux en place.
		s.zbAnciens(plannings, voulus, false)
	}
	lg.Info("📁 Zerobyte terminé")
}

// zbPremiereEtape : rapport de ce qui serait créé avec ZEROBYTE_CREER_PLANNINGS=true (rien n'est lu ni écrit).
func (s *synchro) zbPremiereEtape(fichiers []sauvegardes.FichierPlan) {
	s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("plannings non créés (%s=false) : seuls le dépôt restic et les checks Healthchecks sont synchronisés ; passer la variable à true pour créer les volumes, plannings et destinations de ping", sauvegardes.VarCreerPlannings))
	for _, v := range s.p.Volumes {
		s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("plannings non créés (%s=false) : créerait le volume %s", sauvegardes.VarCreerPlannings, v.Nom))
	}
	for _, f := range fichiers {
		ping := "(uuid du check à créer)"
		if u := s.uuidFichier(f); u != "" {
			ping = s.p.HCPingURL + "/" + u
		}
		suff := "/fail"
		if f.PingDebut {
			suff = "/start, /fail"
		}
		s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("plannings non créés (%s=false) : créerait le planning %s (cron %s, volume %s) ; pings %s + %s", sauvegardes.VarCreerPlannings, f.Planning, f.Cron, f.Volume, ping, suff))
	}
}

// ---- dépôts ----

func (s *synchro) zbDepots(fichiers []sauvegardes.FichierPlan, existants []zerobyte.Depot) map[string]string {
	ids := map[string]string{}
	vus := map[string]bool{}
	for _, f := range fichiers {
		cle := f.Stockage
		if vus[cle] {
			continue
		}
		vus[cle] = true
		var plan *sauvegardes.StockagePlan
		for i := range s.p.Stockages {
			if s.p.Stockages[i].Cle == cle {
				plan = &s.p.Stockages[i]
			}
		}
		if plan == nil {
			s.echec("depot", cle, f.Namespace, errors.New("stockage absent du plan"))
			continue
		}
		if plan.BucketFiles == "" {
			s.echec("depot", cle, f.Namespace, fmt.Errorf("stockage %q : buckets.files non défini : aucun dépôt Zerobyte n'est créé tant que le bucket de Zerobyte n'est pas défini", cle))
			continue
		}
		// Garde-fou : jamais le bucket d'un dépôt Databasus déclaré (Zerobyte n'a pas de préfixe S3 : son dépôt restic occuperait sa racine).
		if conflit := s.bucketDeDatabasus(plan.Endpoint, plan.BucketFiles); conflit != "" {
			s.echec("depot", cle, f.Namespace, fmt.Errorf("le bucket %s est celui de Databasus (stockage %q) : Databasus et Zerobyte doivent avoir chacun leur bucket ; aucun dépôt Zerobyte n'est initialisé dedans", plan.BucketFiles, conflit))
			continue
		}
		ex := trouverDepot(existants, cle, plan)
		if ex != nil && ex.Name != cle {
			// Dépôt trouvé par un autre nom (casse, espaces) ou, en secours, par son bucket : utilisé tel quel, jamais modifié (pas même la
			// compression : seul le dépôt portant exactement le nom du stockage est géré).
			if strings.EqualFold(strings.TrimSpace(ex.Name), cle) {
				s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("dépôt Zerobyte %q : trouvé sous le nom %q (casse ou espaces) : utilisé tel quel, jamais modifié ; renommez-le %q dans Zerobyte pour que le deployer le gère", cle, ex.Name, cle))
			} else {
				s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("dépôt Zerobyte %q : le dépôt existant %q pointe déjà vers ce bucket (%s) : utilisé tel quel, jamais modifié ; renommez-le %q dans Zerobyte pour que le deployer le gère (compression comprise)", cle, ex.Name, plan.BucketFiles, cle))
			}
			ids[cle] = ex.ShortID
			s.ajoute(Element{Type: "depot", Cle: cle, Action: Inchange, Detail: "dépôt existant « " + ex.Name + " » réutilisé"})
			continue
		}
		if ex == nil {
			id := aCreer
			creation := "dépôt restic S3 " + plan.BucketFiles + " (mot de passe : " + sauvegardes.VarResticMdp(cle) + ")"
			if !s.o.DryRun {
				d, avert, adopte, err := s.creerDepot(cle, plan)
				if err != nil {
					s.echec("depot", cle, f.Namespace, err)
					continue
				}
				if avert != "" {
					s.r.Avertir = append(s.r.Avertir, avert)
				}
				if adopte {
					creation = "dépôt restic existant adopté (" + sauvegardes.VarAdopterDepot + "=true)"
				}
				id = d.ShortID
			}
			ids[cle] = id
			s.ajoute(Element{Type: "depot", Cle: cle, Action: s.simule(true), Detail: creation})
			continue
		}
		ids[cle] = ex.ShortID
		var d []string
		if ex.Type != "s3" {
			d = append(d, "type "+ex.Type)
		}
		if strings.TrimRight(ex.Config.Endpoint, "/") != strings.TrimRight(plan.Endpoint, "/") {
			d = append(d, "endpoint")
		}
		if ex.Config.Bucket != plan.BucketFiles {
			d = append(d, "bucket")
		}
		if plan.Region != "" && ex.Config.Region != plan.Region {
			d = append(d, "région")
		}
		e := Element{Type: "depot", Cle: cle, Action: Inchange}
		if len(d) > 0 {
			// Un dépôt n'est jamais modifié (config, secrets) : le mot de passe restic et les snapshots y sont liés. Divergence signalée seulement.
			e.Detail = "diverge de jobs.yaml (" + strings.Join(d, ", ") + ") : non modifié, à corriger dans Zerobyte"
			s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("dépôt Zerobyte %q : %s", cle, e.Detail))
		}
		// Seule exception : le mode de compression, réglage sans lien avec les secrets ni les données déjà écrites (seuls les prochains
		// snapshots sont compressés autrement). Dépôt reconnu par son nom (celui du stockage de jobs.yaml) : un dépôt historique d'un autre nom n'est jamais touché.
		if voulu := plan.Compression; voulu != "" && ex.CompressionMode != "" && ex.CompressionMode != voulu {
			if !s.o.DryRun {
				if err := s.d.Zerobyte.MajCompressionDepot(s.ctx, ex.ShortID, voulu); err != nil {
					s.echec("depot", cle, f.Namespace, err)
					continue
				}
			}
			e.Action = s.simule(false)
			if e.Detail != "" {
				e.Detail += " ; "
			}
			e.Detail += "compression " + ex.CompressionMode + " → " + voulu
		}
		s.ajoute(e)
	}
	return ids
}

// ---- volumes ----

type refVolume struct {
	short string
	id    int
}

func (s *synchro) zbVolumes(existants []zerobyte.Volume) map[string]refVolume {
	ids := map[string]refVolume{}
	var machines []zerobyte.Machine
	machinesLues := false
	var erreurMachines error
	vols := slices.Clone(s.p.Volumes)
	sort.Slice(vols, func(i, j int) bool { return vols[i].Nom < vols[j].Nom })
	for _, v := range vols {
		var ex *zerobyte.Volume
		for i := range existants {
			if existants[i].Name == v.Nom {
				ex = &existants[i]
			}
		}
		// Racine de confiance de la machine distante (libellé = identifiant de la racine du plan).
		var machine zerobyte.Machine
		racine := zerobyte.RacineMachine{}
		if v.Machine != "" {
			if !machinesLues {
				m, err := s.d.Zerobyte.Machines(s.ctx)
				machines, machinesLues, erreurMachines = m, true, err
			}
			if erreurMachines != nil {
				cause := fmt.Sprintf("liste des machines Zerobyte indisponible (%s) : activez ENABLE_REMOTE_AGENTS=true sur Zerobyte (data2) puis redéployez, puis enrôlez la machine %q (Zerobyte → Settings → Machines, code à usage unique valable 15 minutes)", diag.Reduit(erreurMachines, s.o.Op), v.Machine)
				if s.o.DryRun {
					ids[v.Nom] = refVolume{short: aCreer}
				}
				s.agentIndisponible(v.Nom, cause)
				continue
			}
			trouvee := false
			for _, m := range machines {
				if m.Name != v.Machine {
					continue
				}
				machine = m
				for _, r := range m.TrustedRoots {
					if r.Label == v.RacineID {
						racine, trouvee = r, true
					}
				}
			}
			if machine.ID == "" || !trouvee {
				if ex == nil {
					var dispo []string
					for _, r := range machine.TrustedRoots {
						dispo = append(dispo, r.Label)
					}
					cause := fmt.Sprintf("machine %q introuvable dans Zerobyte (agent non enrôlé : Settings → machines, puis ZEROBYTE_AGENT_ROOTS côté agent)", v.Machine)
					if machine.ID != "" {
						cause = fmt.Sprintf("racine %q absente de la machine %q (racines : %s)", v.RacineID, v.Machine, strings.Join(dispo, ", "))
					}
					if s.o.DryRun {
						// Agent pas encore enrôlé : simulation possible, application impossible.
						ids[v.Nom] = refVolume{short: aCreer}
						s.ajoute(Element{Type: "volume", Cle: v.Nom, Action: SimuleCre, Detail: "à créer sur la machine " + v.Machine + " ; prérequis manquant : " + cause})
						continue
					}
					if machine.ID == "" {
						cause += " : enrôlez la machine " + fmt.Sprintf("%q", v.Machine) + " (code à usage unique valable 15 minutes)"
					}
					s.agentIndisponible(v.Nom, cause)
					continue
				}
			}
			if machine.ID != "" && machine.Status == "offline" && ex == nil {
				s.agentIndisponible(v.Nom, fmt.Sprintf("machine %q hors ligne (état %s) : démarrez l'agent puis relancez", v.Machine, machine.Status))
				continue
			}
		}
		if ex != nil {
			ids[v.Nom] = refVolume{short: ex.ShortID, id: ex.ID}
			ok := false
			if v.Machine == "" {
				ok = ex.SourceKind == "managed" && ex.Config.Path == v.Racine
			} else {
				ok = ex.SourceLocation != nil && ex.SourceLocation.Machine == v.Machine && (racine.Label == "" || ex.SourceLocation.Location == racine.Label || ex.SourceLocation.Location == racine.ID) && cheminRacine(ex.SourceLocation)
			}
			if !ok {
				s.echec("volume", v.Nom, "", errors.New("le volume existe mais pointe ailleurs que la racine attendue (non modifiable par l'API) : supprimez-le dans Zerobyte pour qu'il soit recréé"))
				continue
			}
			s.ajoute(Element{Type: "volume", Cle: v.Nom, Action: Inchange})
			continue
		}
		detail := "répertoire " + v.Racine
		corps := zerobyte.CreationVolume{SourceKind: "managed", Name: v.Nom, Config: &zerobyte.ConfigVolume{Backend: "directory", Path: v.Racine}}
		if v.Machine != "" {
			detail = "racine " + racine.Label + " de la machine " + v.Machine
			corps = zerobyte.CreationVolume{SourceKind: "filesystem", Name: v.Nom, AgentID: machine.ID, TrustedRootID: racine.ID}
		}
		ref := refVolume{short: aCreer}
		if !s.o.DryRun {
			c, err := s.d.Zerobyte.CreerVolume(s.ctx, corps)
			if err != nil {
				s.echec("volume", v.Nom, "", err)
				continue
			}
			ref = refVolume{short: c.ShortID, id: c.ID}
		}
		ids[v.Nom] = ref
		s.ajoute(Element{Type: "volume", Cle: v.Nom, Action: s.simule(true), Detail: detail})
	}
	return ids
}

// agentIndisponible : la machine distante d'un volume n'est pas prête. Les jobs qui l'utilisent ne sont pas synchronisés (avertissement visible dans
// le rapport et le résumé, jamais un succès silencieux) ; les autres jobs continuent.
func (s *synchro) agentIndisponible(volume, cause string) {
	if s.agentIndispo == nil {
		s.agentIndispo = map[string]string{}
	}
	s.agentIndispo[volume] = cause
	var jobs []string
	for _, f := range s.p.Fichiers {
		if f.Volume == volume {
			jobs = append(jobs, f.Planning)
		}
	}
	s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("non synchronisé : volume %s, job(s) %s : %s", volume, strings.Join(jobs, ", "), cause))
}

// ---- destinations (pings Healthchecks) ----

func (s *synchro) uuidFichier(f sauvegardes.FichierPlan) string { return s.uuids[f.Slug] }

func (s *synchro) zbDestinations(fichiers []sauvegardes.FichierPlan, existantes []zerobyte.Destination) map[string]int {
	ids := map[string]int{}
	for _, f := range fichiers {
		base := ""
		if u := s.uuidFichier(f); u != "" {
			base = s.p.HCPingURL + "/" + u
		}
		avec := func(suffixe string) string {
			if base == "" {
				return ""
			}
			return base + suffixe
		}
		pings := []struct{ suffixe, url string }{{"ok", base}, {"fail", avec("/fail")}}
		if f.PingDebut {
			pings = append(pings, struct{ suffixe, url string }{"start", avec("/start")})
		}
		for _, d := range pings {
			nom := nomDestination(f, d.suffixe)
			cfg := zerobyte.ConfigDestination{Type: "generic", URL: d.url, Method: "POST"}
			var ex *zerobyte.Destination
			for i := range existantes {
				if existantes[i].Name == nom {
					ex = &existantes[i]
				}
			}
			if d.url == "" && !s.o.DryRun {
				s.echec("destination", nom, f.Namespace, errors.New("uuid du check Healthchecks inconnu : le check n'a pas pu être créé ou lu (voir l'élément check)"))
				continue
			}
			if ex == nil {
				if !s.o.DryRun {
					c, err := s.d.Zerobyte.CreerDestination(s.ctx, nom, cfg)
					if err != nil {
						s.echec("destination", nom, f.Namespace, err)
						continue
					}
					ids[nom] = c.ID
				}
				s.ajoute(Element{Type: "destination", Cle: nom, Namespace: f.Namespace, Action: s.simule(true), Detail: "POST vers le check " + f.Slug})
				continue
			}
			ids[nom] = ex.ID
			var diff []string
			if ex.Type != "generic" {
				diff = append(diff, "type")
			}
			if d.url != "" && ex.Config.URL != d.url {
				diff = append(diff, "url")
			}
			if ex.Config.Method != "POST" {
				diff = append(diff, "méthode")
			}
			if !ex.Enabled {
				diff = append(diff, "activation")
			}
			if len(diff) == 0 {
				s.ajoute(Element{Type: "destination", Cle: nom, Namespace: f.Namespace, Action: Inchange})
				continue
			}
			if !s.o.DryRun {
				if _, err := s.d.Zerobyte.MajDestination(s.ctx, ex.ID, nom, cfg); err != nil {
					s.echec("destination", nom, f.Namespace, err)
					continue
				}
			}
			s.ajoute(Element{Type: "destination", Cle: nom, Namespace: f.Namespace, Action: s.simule(false), Detail: strings.Join(diff, ", ")})
		}
	}
	return ids
}

// ---- plannings ----

func (s *synchro) zbPlannings(fichiers []sauvegardes.FichierPlan, existants []zerobyte.Planning, dests []zerobyte.Destination,
	idDepot map[string]string, idVolume map[string]refVolume, idDest map[string]int) map[string]bool {
	voulus := map[string]bool{}
	nomsDest := map[int]string{}
	for _, d := range dests {
		nomsDest[d.ID] = d.Name
	}
	for _, f := range fichiers {
		voulus[f.Planning] = true
		dep, vol := idDepot[f.Stockage], idVolume[f.Volume]
		if _, indispo := s.agentIndispo[f.Volume]; indispo {
			continue // signalé « non synchronisé » avec sa cause par zbVolumes
		}
		if dep == "" || vol.short == "" {
			s.echec("tache", f.Planning, f.Namespace, errors.New("dépôt ou volume indisponible (voir les éléments précédents)"))
			continue
		}
		ret := versRetention(f.Retention)
		corps := zerobyte.CorpsPlanning{Name: f.Planning, VolumeID: vol.short, RepositoryID: dep, Enabled: true, CronExpression: f.Cron,
			Retention: &ret, ExcludePatterns: f.Exclure, IncludePaths: f.IncludePaths}
		var ex *zerobyte.Planning
		for i := range existants {
			if existants[i].Name == f.Planning {
				ex = &existants[i]
			}
		}
		aff := s.affectationsVoulues(f, idDest)
		if ex == nil {
			detail := fmt.Sprintf("cron %s (fuseau du conteneur Zerobyte), %d chemin(s), rétention %s", f.Cron, len(f.IncludePaths), libelleRetention(ret))
			if !s.o.DryRun {
				p, err := s.d.Zerobyte.CreerPlanning(s.ctx, corps)
				if err != nil {
					s.echec("tache", f.Planning, f.Namespace, err)
					continue
				}
				if err := s.d.Zerobyte.DefinirAffectations(s.ctx, p.ShortID, aff); err != nil {
					s.echec("tache", f.Planning, f.Namespace, fmt.Errorf("planning créé, rattachement des pings : %w", err))
					continue
				}
			}
			s.ajoute(Element{Type: "tache", Cle: f.Planning, Namespace: f.Namespace, Action: s.simule(true), Detail: detail})
			continue
		}
		var diff []string
		if ex.CronExpression != f.Cron {
			diff = append(diff, "cron")
		}
		got := zerobyte.Retention{}
		if ex.Retention != nil {
			got = *ex.Retention
		}
		got.KeepLast = 0
		if got != ret {
			diff = append(diff, "rétention")
		}
		if !memesListes(ex.IncludePaths, f.IncludePaths) {
			diff = append(diff, "chemins")
		}
		if !memesListes(ex.ExcludePatterns, f.Exclure) {
			diff = append(diff, "exclusions")
		}
		if !ex.Enabled {
			diff = append(diff, "activation")
		}
		if dep != aCreer && ex.RepositoryID != dep {
			diff = append(diff, "dépôt")
		}
		if vol.id != 0 && ex.VolumeID != vol.id {
			s.echec("tache", f.Planning, f.Namespace, errors.New("le planning existe sur un autre volume (non modifiable par l'API) : supprimez-le dans Zerobyte pour qu'il soit recréé"))
			continue
		}
		// Rattachements : conserve ceux qui ne sont pas gérés par le deployer (la liste est remplacée en bloc).
		courant, err := s.d.Zerobyte.Affectations(s.ctx, ex.ShortID)
		if err != nil {
			s.echec("tache", f.Planning, f.Namespace, err)
			continue
		}
		final := aff
		for _, c := range courant {
			if !strings.HasPrefix(nomsDest[c.DestinationID], sauvegardes.PrefixeObjetGere) {
				final = append(final, c)
			}
		}
		if !memesAffectations(courant, final) || slices.ContainsFunc(final, func(a zerobyte.Affectation) bool { return a.DestinationID == 0 }) {
			diff = append(diff, "pings")
		}
		if len(diff) == 0 {
			s.ajoute(Element{Type: "tache", Cle: f.Planning, Namespace: f.Namespace, Action: Inchange})
			continue
		}
		if !s.o.DryRun {
			if slices.Contains(diff, "cron") || len(diff) > 1 || diff[0] != "pings" {
				if _, err := s.d.Zerobyte.MajPlanning(s.ctx, ex.ShortID, corps); err != nil {
					s.echec("tache", f.Planning, f.Namespace, err)
					continue
				}
			}
			if slices.Contains(diff, "pings") {
				if err := s.d.Zerobyte.DefinirAffectations(s.ctx, ex.ShortID, final); err != nil {
					s.echec("tache", f.Planning, f.Namespace, err)
					continue
				}
			}
		}
		s.ajoute(Element{Type: "tache", Cle: f.Planning, Namespace: f.Namespace, Action: s.simule(false), Detail: strings.Join(diff, ", ")})
	}
	return voulus
}

// affectationsVoulues : le ping de succès (succès et avertissement), celui d'échec et, si voulu, celui de début (événement start d'une
// destination de notification : jamais un webhook pre, dont l'échec annulerait la sauvegarde).
func (s *synchro) affectationsVoulues(f sauvegardes.FichierPlan, idDest map[string]int) []zerobyte.Affectation {
	a := []zerobyte.Affectation{
		{DestinationID: idDest[nomDestination(f, "ok")], NotifierSucces: true, NotifierAlerte: true},
		{DestinationID: idDest[nomDestination(f, "fail")], NotifierEchec: true},
	}
	if f.PingDebut {
		a = append(a, zerobyte.Affectation{DestinationID: idDest[nomDestination(f, "start")], NotifierDebut: true})
	}
	return a
}

func memesAffectations(a, b []zerobyte.Affectation) bool {
	tri := func(l []zerobyte.Affectation) []zerobyte.Affectation {
		l = slices.Clone(l)
		sort.Slice(l, func(i, j int) bool { return l[i].DestinationID < l[j].DestinationID })
		return l
	}
	return slices.Equal(tri(a), tri(b))
}

func libelleRetention(r zerobyte.Retention) string {
	var p []string
	for _, n := range []struct {
		l string
		v int
	}{{"h", r.KeepHourly}, {"j", r.KeepDaily}, {"s", r.KeepWeekly}, {"m", r.KeepMonthly}, {"a", r.KeepYearly}} {
		if n.v > 0 {
			p = append(p, fmt.Sprintf("%d%s", n.v, n.l))
		}
	}
	return strings.Join(p, "/")
}

// ---- orphelins ----

func (s *synchro) zbOrphelins(plannings []zerobyte.Planning, volumes []zerobyte.Volume, dests []zerobyte.Destination, voulus map[string]bool, idVolume map[string]refVolume, idDest map[string]int) {
	supprimer := s.o.SupprimerOrphelins && !s.o.DryRun
	voulusDest := map[string]bool{}
	for _, f := range s.p.Fichiers {
		voulusDest[nomDestination(f, "ok")], voulusDest[nomDestination(f, "fail")] = true, true
		if f.PingDebut {
			voulusDest[nomDestination(f, "start")] = true
		}
	}
	voulusVol := map[string]bool{}
	for _, v := range s.p.Volumes {
		voulusVol[v.Nom] = true
	}
	for _, p := range plannings {
		if voulus[p.Name] || !gere(p) {
			continue // planning voulu, ou créé à la main : jamais touché
		}
		s.orphelin("tache", p.Name, "", supprimer, func() error { return s.d.Zerobyte.SupprimerPlanning(s.ctx, p.ShortID) })
	}
	for _, d := range dests {
		if strings.HasPrefix(d.Name, sauvegardes.PrefixeObjetGere) && !voulusDest[d.Name] {
			s.orphelin("destination", d.Name, "", supprimer, func() error { return s.d.Zerobyte.SupprimerDestination(s.ctx, d.ID) })
		}
	}
	for _, v := range volumes {
		if strings.HasPrefix(v.Name, sauvegardes.PrefixeObjetGere) && !voulusVol[v.Name] {
			s.orphelin("volume", v.Name, "", supprimer, func() error { return s.d.Zerobyte.SupprimerVolume(s.ctx, v.ShortID) })
		}
	}
}

func (s *synchro) orphelin(typ, cle, ns string, supprimer bool, f func() error) {
	e := Element{Type: typ, Cle: cle, Namespace: ns, Action: Orphelin, Detail: "créé par le deployer, absent de jobs.yaml"}
	if supprimer {
		if err := f(); err != nil {
			s.echec(typ, cle, ns, err)
			return
		}
		e.Action = Supprime
	}
	s.ajoute(e)
}

// trouverDepot : dépôt de ce stockage par nom exact, puis par nom à la casse et aux espaces près, puis (secours) par backend, endpoint et bucket.
func trouverDepot(existants []zerobyte.Depot, cle string, plan *sauvegardes.StockagePlan) *zerobyte.Depot {
	for i := range existants {
		if existants[i].Name == cle {
			return &existants[i]
		}
	}
	for i := range existants {
		if strings.EqualFold(strings.TrimSpace(existants[i].Name), cle) {
			return &existants[i]
		}
	}
	for i := range existants {
		d := existants[i]
		if d.Type == "s3" && strings.TrimRight(d.Config.Endpoint, "/") == strings.TrimRight(plan.Endpoint, "/") && d.Config.Bucket == plan.BucketFiles {
			return &existants[i]
		}
	}
	return nil
}

// dejaInitialise : restic refuse d'initialiser un dépôt déjà présent (« repository master key and config already initialized »).
func dejaInitialise(err error) bool {
	var h *zerobyte.ErreurAPI
	if !errors.As(err, &h) {
		return false
	}
	m := strings.ToLower(h.Message)
	return strings.Contains(m, "already initialized") || strings.Contains(m, "config already exists")
}

// creerDepot crée le dépôt Zerobyte. Si le bucket contient déjà un dépôt restic : échec explicite, ou adoption (isExistingRepository, même
// mot de passe) quand ZEROBYTE_ADOPTER_DEPOT_EXISTANT=true. Après une erreur de création, la liste est relue : Zerobyte peut avoir enregistré
// l'entrée malgré la réponse (état ambigu rapporté, jamais ignoré). Rien n'est supprimé, ni dans le bucket ni dans Zerobyte.
func (s *synchro) creerDepot(cle string, plan *sauvegardes.StockagePlan) (zerobyte.Depot, string, bool, error) {
	nouveau := func(existant bool) (zerobyte.Depot, error) {
		return s.d.Zerobyte.CreerDepot(s.ctx, zerobyte.CreationDepot{Name: cle, CompressionMode: plan.Compression, Config: zerobyte.ConfigDepot{
			Backend: "s3", Endpoint: plan.Endpoint, Bucket: plan.BucketFiles, Region: plan.Region,
			AccessKeyID: s.o.env(sauvegardes.VarS3Acces(cle)), SecretAccessKey: s.o.env(sauvegardes.VarS3Secret(cle)),
			CustomPassword: s.o.env(sauvegardes.VarResticMdp(cle)), IsExisting: existant}})
	}
	d, err := nouveau(false)
	if err == nil {
		return d, "", false, nil
	}
	if dejaInitialise(err) {
		if !s.adopterDepot {
			return zerobyte.Depot{}, "", false, fmt.Errorf("le bucket %s contient déjà un dépôt restic (config et clés à la racine) : Zerobyte ne peut pas l'initialiser une seconde fois. Trois issues : (1) vider le contenu restic du bucket (fichier config, dossiers keys, data, index, snapshots, locks) puis relancer — le deployer ne supprime jamais rien dans le bucket ; (2) adopter le dépôt existant : %s=true, avec %s égal au MÊME mot de passe que celui qui l'a initialisé (un autre mot de passe fait échouer l'adoption) ; (3) donner un bucket propre à Zerobyte (il n'a pas de préfixe S3). Aucune entrée n'a été créée dans Zerobyte", plan.BucketFiles, sauvegardes.VarAdopterDepot, sauvegardes.VarResticMdp(cle))
		}
		d, err = nouveau(true)
		if err != nil {
			return zerobyte.Depot{}, "", false, fmt.Errorf("adoption du dépôt restic existant du bucket %s impossible (mot de passe %s différent de celui du dépôt, ou clés S3 sans droit de lecture ?) : %w", plan.BucketFiles, sauvegardes.VarResticMdp(cle), err)
		}
		return d, fmt.Sprintf("dépôt Zerobyte %q : un dépôt restic existait déjà dans le bucket %s : adopté tel quel (isExistingRepository, %s=true) ; repasser la variable à false ensuite", cle, plan.BucketFiles, sauvegardes.VarAdopterDepot), true, nil
	}
	if l, e := s.d.Zerobyte.Depots(s.ctx); e == nil {
		for i := range l {
			if l[i].Name == cle {
				return l[i], fmt.Sprintf("dépôt Zerobyte %q : la création a renvoyé une erreur (%s) mais l'entrée existe maintenant : utilisée telle quelle, à vérifier dans Zerobyte", cle, err), false, nil
			}
		}
	}
	return zerobyte.Depot{}, "", false, err
}

// bucketDeDatabasus : nom du stockage dont le bucket Databasus (même endpoint) est ce bucket, ou "".
func (s *synchro) bucketDeDatabasus(endpoint, bucket string) string {
	for _, st := range s.p.Stockages {
		if st.Bucket != "" && st.Bucket == bucket && strings.TrimRight(st.Endpoint, "/") == strings.TrimRight(endpoint, "/") {
			return st.Cle
		}
	}
	return ""
}

// cheminRacine : le volume relu désigne bien la racine de confiance elle-même (relativePath vide : chemin = emplacement, sans sous-dossier).
// Zerobyte présente path = location[/relativePath] ; un « / » final ou initial est toléré.
func cheminRacine(e *zerobyte.EmplacementVolume) bool {
	return e.Path == "" || strings.Trim(e.Path, "/") == strings.Trim(e.Location, "/")
}
