package config

import (
	"fmt"
	"regexp"
	"strings"
)

// Valeurs par défaut et plafond du bloc crons.
const (
	CronsMaximumDefaut = 20
	CronsMaximumMax    = 200
)

// Crons : périmètre des crons Healthchecks qu'un dépôt peut déclarer pour une ressource (bloc « crons » de la ressource).
// Le namespace (donc le projet Healthchecks et la clé HC_API_KEY_<NS>) est imposé ici, jamais choisi par le dépôt appelant.
type Crons struct {
	// Namespace : doit figurer dans sauvegardes.namespaces (la clé d'API du projet Healthchecks y existe déjà).
	Namespace string `yaml:"namespace"`
	// Maximum de crons par ressource (défaut 20).
	Maximum int `yaml:"maximum"`
	// Workflows : facultatif ; restreint job_workflow_ref (« .github/workflows/x.yml@refs/heads/main », comme sauvegardes.workflows).
	Workflows []string `yaml:"workflows"`
}

var reWorkflowCrons = regexp.MustCompile(`^\.github/workflows/[A-Za-z0-9_.-]+\.ya?ml@refs/[A-Za-z0-9_./-]+$`)

func (c *Crons) valider(s *Sauvegardes) []string {
	var e []string
	switch {
	case s == nil:
		e = append(e, "la section sauvegardes est obligatoire (clé d'API et URL de Healthchecks)")
	case !reNamespace.MatchString(c.Namespace):
		e = append(e, fmt.Sprintf("namespace %q invalide", c.Namespace))
	case !s.NamespaceAutorise(c.Namespace):
		e = append(e, fmt.Sprintf("namespace %q absent de sauvegardes.namespaces", c.Namespace))
	}
	if c.Maximum == 0 {
		c.Maximum = CronsMaximumDefaut
	}
	if c.Maximum < 1 || c.Maximum > CronsMaximumMax {
		e = append(e, fmt.Sprintf("maximum : 1 à %d", CronsMaximumMax))
	}
	for _, w := range c.Workflows {
		if !reWorkflowCrons.MatchString(w) || strings.Contains(w, "..") || strings.Contains(w, "*") {
			e = append(e, fmt.Sprintf("workflow %q invalide (.github/workflows/<fichier>.yml@<ref exacte>)", w))
		}
	}
	return e
}

// WorkflowAutorise : sans liste, tout workflow du dépôt (déjà contraint par dépôt, ref et environnement) est accepté ; sinon le
// job_workflow_ref (« proprio/depot/.github/workflows/x.yml@ref ») doit correspondre exactement, casse ignorée.
func (c *Crons) WorkflowAutorise(depot, jobWorkflowRef string) bool {
	if len(c.Workflows) == 0 {
		return true
	}
	suite, ok := strings.CutPrefix(strings.ToLower(jobWorkflowRef), strings.ToLower(depot)+"/")
	if !ok {
		return false
	}
	for _, w := range c.Workflows {
		if strings.ToLower(w) == suite {
			return true
		}
	}
	return false
}
