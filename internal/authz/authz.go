// Package authz applique la liste blanche (dépôt, ref, environnement) du fichier ressources.yaml.
package authz

import (
	"errors"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/oidc"
)

// ErrNonAutorise est volontairement unique : alias inconnu et refus ne se distinguent pas.
var ErrNonAutorise = errors.New("non autorisé")

// Autoriser retourne la ressource si les claims correspondent à sa liste blanche.
func Autoriser(c *config.Config, cl *oidc.Claims, alias string) (*config.Ressource, error) {
	r, ok := c.Ressources[alias]
	if !ok || cl == nil {
		return nil, ErrNonAutorise
	}
	if !r.DepotAutorise(cl.Repository) || !r.RefAutorisee(cl.Ref) || !r.EnvironnementAutorise(cl.Environment) {
		return nil, ErrNonAutorise
	}
	// le workflow doit venir du même propriétaire que le dépôt appelant
	owner, _, _ := strings.Cut(cl.Repository, "/")
	if owner == "" || !strings.HasPrefix(strings.ToLower(cl.JobWorkflowRef), strings.ToLower(owner)+"/") {
		return nil, ErrNonAutorise
	}
	return &r, nil
}
