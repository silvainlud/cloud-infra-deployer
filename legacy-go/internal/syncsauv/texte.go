package syncsauv

import (
	"fmt"
	"sort"
	"strings"
)

var emoji = map[string]string{Cree: "✅", MisAJour: "✏️", Inchange: "⏭️", Orphelin: "👻", Supprime: "🗑️", Echec: "❌", SimuleCre: "🆕", SimuleMaj: "📝"}

// Texte : rapport lisible (terminal).
func (r *Rapport) Texte() string {
	var b strings.Builder
	mode := "APPLICATION"
	if r.DryRun {
		mode = "SIMULATION (aucune écriture)"
	}
	fmt.Fprintf(&b, "Synchronisation des sauvegardes : %s · jobs.yaml %s\n", mode, r.SHA256[:min(12, len(r.SHA256))])
	for _, e := range r.Elements {
		d := ""
		if e.Detail != "" {
			d = " (" + e.Detail + ")"
		}
		if e.ProjetID != "" {
			d += " [namespace " + e.Namespace + ", projet " + e.ProjetID + "]"
		}
		fmt.Fprintf(&b, "  %s %-11s %-34s %s%s\n", emoji[e.Action], e.Type, e.Cle, e.Action, d)
	}
	for _, p := range r.Projets {
		fmt.Fprintf(&b, "  🩺 projet Healthchecks %s (%s) : %s %s · jobs : %s\n", p.Nom, p.Namespace, p.ID, p.Lien, strings.Join(p.Jobs, ", "))
	}
	for _, o := range r.Identifiants {
		fmt.Fprintf(&b, "  🔑 %s : %s\n", o.Job, o.Origine)
	}
	for _, a := range r.Avertir {
		fmt.Fprintf(&b, "  ⚠️ %s\n", a)
	}
	c := r.Compte()
	var k []string
	for a := range c {
		k = append(k, a)
	}
	sort.Strings(k)
	var parts []string
	for _, a := range k {
		parts = append(parts, fmt.Sprintf("%d %s", c[a], a))
	}
	fmt.Fprintf(&b, "Bilan : %s\n", strings.Join(parts, " · "))
	return b.String()
}

// Markdown : résumé de job GitHub.
func (r *Rapport) Markdown() string {
	var b strings.Builder
	titre := "Synchronisation des sauvegardes"
	if r.DryRun {
		titre += " (simulation)"
	}
	fmt.Fprintf(&b, "### %s\n\n| Type | Élément | Namespace | Action | Détail |\n|---|---|---|---|---|\n", titre)
	for _, e := range r.Elements {
		ns := e.Namespace
		if e.ProjetID != "" {
			ns += " (projet `" + e.ProjetID + "`)"
		}
		fmt.Fprintf(&b, "| %s | `%s` | %s | %s %s | %s |\n", e.Type, e.Cle, ns, emoji[e.Action], e.Action, e.Detail)
	}
	for _, p := range r.Projets {
		if p.Lien != "" {
			fmt.Fprintf(&b, "\n🩺 Projet Healthchecks « %s » (%s) : [%s](%s) · jobs : %s\n", p.Nom, p.Namespace, p.ID, p.Lien, strings.Join(p.Jobs, ", "))
		} else {
			fmt.Fprintf(&b, "\n🩺 Projet Healthchecks « %s » (%s) : `%s` · jobs : %s\n", p.Nom, p.Namespace, p.ID, strings.Join(p.Jobs, ", "))
		}
	}
	for _, o := range r.Identifiants {
		fmt.Fprintf(&b, "\n🔑 `%s` : %s\n", o.Job, o.Origine)
	}
	for _, a := range r.Avertir {
		fmt.Fprintf(&b, "\n⚠️ %s\n", a)
	}
	return b.String()
}
