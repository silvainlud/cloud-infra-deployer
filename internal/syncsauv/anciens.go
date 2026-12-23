package syncsauv

import (
	"fmt"
	"sort"
	"strings"
	"unicode/utf16"

	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

// Migration : retrait des anciennes sauvegardes Zerobyte (ZEROBYTE_RETIRER_ANCIENS=true).
// Un planning est « ancien » s'il n'est pas voulu par jobs.yaml, n'a pas le préfixe « <namespace>/ » d'un namespace connu et n'a aucune
// destination « cloud-infra/… ». Pour chacun : notifications retirées, désactivation, destinations devenues inutiles supprimées, puis renommage
// avec le préfixe « [OLD] ». Aucun planning, dépôt, volume, snapshot ni miroir n'est supprimé ou modifié autrement. Idempotent.

const (
	prefixeAncien  = "[OLD] "
	longueurNomMax = 128 // BACKUP_SCHEDULE_NAME_MAX_LENGTH de Zerobyte (unités UTF-16)
	typeAncien     = "ancien"
	typeAncienDest = "ancien-destination"
)

func longueurUTF16(s string) int { return len(utf16.Encode([]rune(s))) }

// nomAncien : « [OLD] <nom> », tronqué à la longueur maximale de Zerobyte ; tronque indique si le nom a été raccourci.
func nomAncien(nom string) (cible string, tronque bool) {
	if strings.HasPrefix(nom, prefixeAncien) {
		return nom, false
	}
	cible = prefixeAncien + nom
	if longueurUTF16(cible) <= longueurNomMax {
		return cible, false
	}
	r := []rune(nom)
	for len(r) > 0 && longueurUTF16(prefixeAncien+string(r)) > longueurNomMax {
		r = r[:len(r)-1]
	}
	return prefixeAncien + strings.TrimRight(string(r), " "), true
}

// EstAncien : le planning n'est géré ni par jobs.yaml ni par le deployer.
func estAncien(p zerobyte.Planning, voulus map[string]bool, ns map[string]bool) bool {
	if voulus[p.Name] {
		return false
	}
	if pre, _, ok := strings.Cut(p.Name, "/"); ok && ns[pre] {
		return false
	}
	for _, n := range p.Notifications {
		if strings.HasPrefix(n.Name, sauvegardes.PrefixeObjetGere) {
			return false
		}
	}
	return true
}

// ListerAnciens : plannings et destinations touchés par la migration (utilisé aussi par le diagnostic, en lecture seule).
func ListerAnciens(p *sauvegardes.Plan, plannings []zerobyte.Planning, voulus map[string]bool) (anciens []zerobyte.Planning, destinations map[int]string) {
	ns := map[string]bool{}
	for _, n := range p.Namespaces {
		ns[n.Cle] = true
	}
	legacy := map[int]bool{}
	for _, pl := range plannings {
		if estAncien(pl, voulus, ns) {
			anciens = append(anciens, pl)
			legacy[pl.ID] = true
		}
	}
	sort.Slice(anciens, func(i, j int) bool { return anciens[i].Name < anciens[j].Name })
	usage := map[int][]int{}
	for _, pl := range plannings {
		for _, n := range pl.Notifications {
			usage[n.DestinationID] = append(usage[n.DestinationID], pl.ID)
		}
	}
	destinations = map[int]string{}
	for _, pl := range anciens {
		for _, n := range pl.Notifications {
			if strings.HasPrefix(n.Name, sauvegardes.PrefixeObjetGere) {
				continue
			}
			tous := true
			for _, id := range usage[n.DestinationID] {
				tous = tous && legacy[id]
			}
			if tous {
				destinations[n.DestinationID] = n.Name
			}
		}
	}
	return anciens, destinations
}

func (s *synchro) zbAnciens(plannings []zerobyte.Planning, voulus map[string]bool) {
	anciens, supprimables := ListerAnciens(s.p, plannings, voulus)
	pris := map[string]bool{}
	for _, p := range plannings {
		pris[p.Name] = true
	}
	if len(anciens) > 0 {
		mode := "appliqué"
		if s.o.DryRun {
			mode = "simulation"
		}
		s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("anciens plannings Zerobyte (%s=true, %s) : %d planning(s) non géré(s) par le deployer", sauvegardes.VarRetirerAnciens, mode, len(anciens)))
	}
	echoues := map[int]bool{}
	for _, p := range anciens {
		cible, tronque := nomAncien(p.Name)
		var etapes []string
		if len(p.Notifications) > 0 {
			etapes = append(etapes, fmt.Sprintf("%d notification(s) retirée(s)", len(p.Notifications)))
		}
		if p.Enabled {
			etapes = append(etapes, "désactivé")
		}
		if cible != p.Name {
			etapes = append(etapes, "renommé en « "+cible+" »")
			if tronque {
				etapes = append(etapes, "nom tronqué à "+fmt.Sprint(longueurNomMax)+" caractères")
				s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("ancien planning %q : le nom avec le préfixe [OLD] dépasse %d caractères, tronqué", p.Name, longueurNomMax))
			}
		}
		if len(etapes) == 0 {
			s.ajoute(Element{Type: typeAncien, Cle: p.Name, Action: Inchange})
			continue
		}
		if cible != p.Name && pris[cible] {
			echoues[p.ID] = true
			s.echec(typeAncien, p.Name, "", fmt.Errorf("renommage impossible : un planning nommé %q existe déjà (rien n'a été modifié pour ce planning)", cible))
			continue
		}
		if !s.o.DryRun {
			zc := s.d.Zerobyte
			if len(p.Notifications) > 0 {
				if err := zc.DefinirAffectations(s.ctx, p.ShortID, []zerobyte.Affectation{}); err != nil {
					echoues[p.ID] = true
					s.echec(typeAncien, p.Name, "", fmt.Errorf("retrait des notifications : %w", err))
					continue
				}
			}
			if p.Enabled {
				if err := zc.ActiverPlanning(s.ctx, p.ShortID, false); err != nil {
					echoues[p.ID] = true
					s.echec(typeAncien, p.Name, "", fmt.Errorf("désactivation : %w", err))
					continue
				}
			}
			if cible != p.Name {
				q := p
				q.Enabled = false
				if err := zc.RenommerPlanning(s.ctx, q, cible); err != nil {
					echoues[p.ID] = true
					s.echec(typeAncien, p.Name, "", fmt.Errorf("renommage : %w", err))
					continue
				}
				pris[cible] = true
			}
		}
		s.ajoute(Element{Type: typeAncien, Cle: p.Name, Action: s.simule(false), Detail: strings.Join(etapes, ", ")})
	}
	// Destinations : supprimées seulement si tous les plannings qui les utilisent sont des anciens déjà traités avec succès.
	ids := make([]int, 0, len(supprimables))
	for id := range supprimables {
		ids = append(ids, id)
	}
	sort.Ints(ids)
	usage := map[int][]zerobyte.Planning{}
	for _, p := range plannings {
		for _, n := range p.Notifications {
			usage[n.DestinationID] = append(usage[n.DestinationID], p)
		}
	}
	for _, id := range ids {
		nom := supprimables[id]
		bloque := false
		for _, p := range usage[id] {
			bloque = bloque || echoues[p.ID]
		}
		if bloque {
			s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("destination de notification %q conservée : le retrait de l'un de ses plannings a échoué", nom))
			continue
		}
		e := Element{Type: typeAncienDest, Cle: nom, Action: s.simule(false), Detail: "destination de notification d'anciens plannings, plus utilisée : supprimée"}
		if !s.o.DryRun {
			if err := s.d.Zerobyte.SupprimerDestination(s.ctx, id); err != nil {
				s.echec(typeAncienDest, nom, "", err)
				continue
			}
			e.Action = Supprime
		}
		s.ajoute(e)
	}
	// Destinations d'anciens plannings gardées parce qu'un planning non ancien les utilise.
	gardees := map[int]bool{}
	for _, p := range anciens {
		for _, n := range p.Notifications {
			if _, ok := supprimables[n.DestinationID]; ok || gardees[n.DestinationID] || strings.HasPrefix(n.Name, sauvegardes.PrefixeObjetGere) {
				continue
			}
			gardees[n.DestinationID] = true
			s.r.Avertir = append(s.r.Avertir, fmt.Sprintf("destination de notification %q conservée : encore utilisée par un planning géré ou hors migration", n.Name))
		}
	}
}
