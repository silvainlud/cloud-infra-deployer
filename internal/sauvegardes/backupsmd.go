package sauvegardes

import (
	"os"
	"path/filepath"
	"strings"
)

// ligneBackups : une ligne de tableau de BACKUPS.md concernant une base de données.
type ligneBackups struct {
	Stack, Type, Outil, Slug string
}

// lireBackupsMD extrait les lignes dont la colonne « Type » commence par « base de données » (ou « base »).
func lireBackupsMD(chemin string) ([]ligneBackups, error) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return nil, err
	}
	var out []ligneBackups
	for _, l := range strings.Split(string(b), "\n") {
		if !strings.HasPrefix(l, "|") {
			continue
		}
		c := strings.Split(strings.Trim(l, "| \t"), "|")
		if len(c) < 8 {
			continue
		}
		for i := range c {
			c[i] = strings.TrimSpace(c[i])
		}
		typ := strings.ToLower(c[3])
		if !strings.HasPrefix(typ, "base de données") {
			continue
		}
		out = append(out, ligneBackups{Stack: c[0], Type: c[3], Outil: c[4], Slug: strings.Trim(c[7], "` ")})
	}
	return out, nil
}

// ControlerBackupsMD : contrôle inverse (avertissements seulement). Chaque base de BACKUPS.md doit avoir un job
// (rapprochement par slug de check, puis par stack) ; un job sans ligne ou une réplique déclarée comme sauvegarde est signalé.
func ControlerBackupsMD(r *Resultat, f *Fichier, depot string) {
	chemin := filepath.Join(depot, "BACKUPS.md")
	lignes, err := lireBackupsMD(chemin)
	if err != nil {
		r.add(Info, "", "BACKUPS.md introuvable (%s) : contrôle inverse ignoré", chemin)
		return
	}
	slugs := map[string]string{}
	stacks := map[string]bool{}
	for k, j := range f.Jobs {
		slugs[j.Check.Slug] = k
		if s, err := ParserSource(j.Source); err == nil {
			stacks[s.Serveur+"/"+s.Stack] = true
		}
	}
	vus := map[string]bool{}
	for _, l := range lignes {
		vus[l.Slug] = true
		replique := strings.Contains(strings.ToLower(l.Type), "réplique")
		if replique && strings.HasPrefix(l.Outil, "DB") {
			r.add(Avertissement, "", "BACKUPS.md : %s est une réplique déclarée comme sauvegardée (« %s ») : une réplique copie les suppressions", l.Stack, l.Outil)
		}
		if _, ok := slugs[l.Slug]; !ok && !replique {
			r.add(Avertissement, "", "BACKUPS.md : la base %s (check %q) n'a pas de job dans jobs.yaml", l.Stack, l.Slug)
		}
	}
	for slug, job := range slugs {
		if !vus[slug] {
			r.add(Avertissement, job, "le check %q n'apparaît pas dans BACKUPS.md (à mettre à jour)", slug)
		}
	}
}
