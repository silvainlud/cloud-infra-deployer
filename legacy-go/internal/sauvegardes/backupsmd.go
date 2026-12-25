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

// ligneZB : une ligne de BACKUPS.md dont l'outil est Zerobyte (« ZB »), avec le serveur de la section où elle se trouve.
type ligneZB struct {
	Serveur, Stack, Chemin, Outil, Slug string
}

// lireLignesZB extrait les lignes dont la colonne « Outil » commence par ZB ; le serveur vient du titre de section « ## data2.silvain.eu ».
func lireLignesZB(chemin string) ([]ligneZB, error) {
	b, err := os.ReadFile(chemin)
	if err != nil {
		return nil, err
	}
	var out []ligneZB
	serveur := ""
	for _, l := range strings.Split(string(b), "\n") {
		if t, ok := strings.CutPrefix(l, "## "); ok {
			serveur, _, _ = strings.Cut(strings.TrimSpace(t), ".")
			continue
		}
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
		if !strings.HasPrefix(c[4], "ZB") {
			continue
		}
		out = append(out, ligneZB{Serveur: serveur, Stack: c[0], Chemin: strings.Trim(c[1], "` "), Outil: c[4], Slug: strings.Trim(c[7], "` ")})
	}
	return out, nil
}

// controlerBackupsMDFichiers : contrôle inverse des jobs `files` (avertissements). Chaque ligne « ZB » de BACKUPS.md doit être couverte par un job
// dont une source est dans la même stack (même serveur) ; chaque job doit avoir son slug de check dans BACKUPS.md.
func controlerBackupsMDFichiers(r *Resultat, f *Fichier, depot string) {
	if len(f.Jobs.Files) == 0 {
		return
	}
	lignes, err := lireLignesZB(filepath.Join(depot, "BACKUPS.md"))
	if err != nil {
		return // déjà signalé par ControlerBackupsMD
	}
	stacks := map[string]bool{}
	slugs := map[string]string{}
	for k, j := range f.Jobs.Files {
		slugs[j.Check.Slug] = k
		for _, d := range j.Sources {
			if s, err := ParserSourceFichier(d); err == nil {
				stacks[s.Serveur+"/"+s.Stack] = true
			}
		}
	}
	vus := map[string]bool{}
	for _, l := range lignes {
		vus[l.Slug] = true
		couvert := false
		cle := l.Serveur + "/" + l.Stack
		for s := range stacks {
			couvert = couvert || s == cle || strings.HasPrefix(s, cle+"/") || strings.HasPrefix(cle, s+"/")
		}
		switch {
		case couvert:
		case strings.Contains(strings.ToLower(l.Outil), "à créer"):
			r.add(Info, "", "BACKUPS.md : %s (%s) est marqué « %s » : aucun job `files` ne le sauvegarde encore", cle, l.Chemin, l.Outil)
		default:
			r.add(Avertissement, "", "BACKUPS.md : %s (%s) est marqué ZB mais aucun job `files` de jobs.yaml n'a de source dans cette stack", cle, l.Chemin)
		}
	}
	for slug, job := range slugs {
		if !vus[slug] {
			r.add(Avertissement, job, "le check %q du job `files` n'apparaît pas dans BACKUPS.md (colonne Check d'une ligne ZB, à mettre à jour)", slug)
		}
	}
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
	controlerBackupsMDFichiers(r, f, depot)
	slugs := map[string]string{}
	stacks := map[string]bool{}
	for k, j := range f.Jobs.Database {
		slugs[j.Check.Slug] = k
		if s, err := ParserSource(j.Source); err == nil {
			stacks[s.Serveur+"/"+s.Stack] = true
		}
	}
	// Une réplique sauvegardée n'est un problème que si elle est la SEULE sauvegarde de la base : un dump du primaire (ligne « DB » non réplique de la même
	// stack) reste la référence.
	primaire := map[string]bool{}
	for _, l := range lignes {
		if !strings.Contains(strings.ToLower(l.Type), "réplique") && strings.HasPrefix(l.Outil, "DB") {
			primaire[l.Stack] = true
		}
	}
	vus := map[string]bool{}
	for _, l := range lignes {
		vus[l.Slug] = true
		replique := strings.Contains(strings.ToLower(l.Type), "réplique")
		if replique && strings.HasPrefix(l.Outil, "DB") && !primaire[l.Stack] {
			r.add(Avertissement, "", "BACKUPS.md : %s est une réplique déclarée comme seule sauvegarde (« %s », aucun dump d'un primaire dans BACKUPS.md pour cette stack) : une réplique copie les suppressions", l.Stack, l.Outil)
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
