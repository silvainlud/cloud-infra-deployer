package syncsauv

import (
	"fmt"

	"github.com/silvainlud/cloud-infra-deployer/internal/sauvegardes"
	"github.com/silvainlud/cloud-infra-deployer/internal/zerobyte"
)

// Migration du nommage des plannings : l'ancienne version du deployer nommait un planning « <namespace>/<nom> », le nom est maintenant celui du
// job seul. Un planning GÉRÉ (destination ou volume « cloud-infra/… ») dont le nom est « <namespace du job>/<nom du job> » est le planning de ce
// job : il est renommé sur place (PATCH, rétention et historique conservés, les snapshots sont dans le dépôt) puis mis à jour normalement.
// Les noms de volumes (cloud-infra/<machine|local>/<racine>) et de destinations (cloud-infra/ping-<slug>/<ok|fail|start>) n'ont pas changé :
// rien à migrer. Un planning qui ne correspond à aucun job (namespace inconnu, nom inconnu, ou non géré) n'est pas touché : orphelin signalé.

// migrationPlanning : planning existant à renommer.
type migrationPlanning struct {
	Index int // dans la liste lue
	De    string
	Vers  string
	F     sauvegardes.FichierPlan
}

// planMigrationNoms calcule les renommages et les collisions (planning déjà présent sous le nouveau nom, en plus de l'ancien).
func planMigrationNoms(fichiers []sauvegardes.FichierPlan, plannings []zerobyte.Planning) (migrations []migrationPlanning, collisions []string) {
	parNom := map[string][]int{}
	for i, p := range plannings {
		parNom[p.Name] = append(parNom[p.Name], i)
	}
	for _, f := range fichiers {
		ancien := f.Namespace + "/" + f.Planning
		for _, i := range parNom[ancien] {
			if !gere(plannings[i]) {
				continue
			}
			if len(parNom[f.Planning]) > 0 {
				collisions = append(collisions, fmt.Sprintf("planning %q (géré) et planning %q existent tous deux : rien n'est renommé ni écrasé ; supprimez ou renommez l'un des deux dans Zerobyte", ancien, f.Planning))
				continue
			}
			migrations = append(migrations, migrationPlanning{Index: i, De: ancien, Vers: f.Planning, F: f})
		}
	}
	return migrations, collisions
}

// zbMigrerNoms renomme les anciens plannings gérés ; retourne false (sans rien écrire) en cas de collision. Idempotent : après renommage, plus
// aucun planning ne porte l'ancien nom. En simulation, la liste en mémoire est renommée aussi, pour que la suite du rapport ne propose pas de création.
func (s *synchro) zbMigrerNoms(fichiers []sauvegardes.FichierPlan, plannings []zerobyte.Planning) bool {
	migrations, collisions := planMigrationNoms(fichiers, plannings)
	if len(collisions) > 0 {
		for _, c := range collisions {
			s.echec("tache", "(migration du nommage)", "", fmt.Errorf("%s (rien n'a été écrit dans Zerobyte)", c))
		}
		return false
	}
	for _, m := range migrations {
		p := plannings[m.Index]
		if !s.o.DryRun {
			if err := s.d.Zerobyte.RenommerPlanning(s.ctx, p, m.Vers); err != nil {
				s.echec("tache", m.De, m.F.Namespace, fmt.Errorf("renommage en %q : %w", m.Vers, err))
				continue
			}
		}
		plannings[m.Index].Name = m.Vers
		s.ajoute(Element{Type: "tache", Cle: m.Vers, Namespace: m.F.Namespace, Action: s.simule(false), Detail: fmt.Sprintf("renommé de « %s » en « %s » (nommage sans namespace)", m.De, m.Vers)})
	}
	return true
}
