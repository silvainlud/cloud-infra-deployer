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
	r, _, err := AutoriserDetail(c, cl, alias)
	return r, err
}

// AutoriserDetail ajoute la raison précise du refus, destinée au journal d'audit : elle ne doit jamais être renvoyée au
// client (alias inconnu et refus restent indiscernables côté appelant).
func AutoriserDetail(c *config.Config, cl *oidc.Claims, alias string) (*config.Ressource, string, error) {
	r, ok := c.Ressources[alias]
	if !ok || cl == nil {
		return nil, "alias inconnu : " + court(alias), ErrNonAutorise
	}
	if !r.DepotAutorise(cl.Repository) {
		return nil, "dépôt non listé pour cette ressource : " + court(cl.Repository), ErrNonAutorise
	}
	if !r.RefAutorisee(cl.Ref) {
		return nil, "ref non autorisée : " + court(cl.Ref) + " (autorisées : " + strings.Join(r.Refs, ", ") + ")", ErrNonAutorise
	}
	if !r.EnvironnementAutorise(cl.Environment) {
		return nil, "environnement non autorisé : " + court(cl.Environment) + " (autorisés : " + strings.Join(r.Environnements, ", ") + ")", ErrNonAutorise
	}
	// le workflow doit venir du même propriétaire que le dépôt appelant
	owner, _, _ := strings.Cut(cl.Repository, "/")
	if owner == "" || !strings.HasPrefix(strings.ToLower(cl.JobWorkflowRef), strings.ToLower(owner)+"/") {
		return nil, "job_workflow_ref d'un autre propriétaire : " + court(cl.JobWorkflowRef), ErrNonAutorise
	}
	return &r, "", nil
}

// AutoriserCrons ajoute à AutoriserDetail l'exigence d'un bloc `crons` dans la ressource et, s'il liste des workflows, que le
// job_workflow_ref y figure. Même discrétion : la raison n'est destinée qu'au journal d'audit.
func AutoriserCrons(c *config.Config, cl *oidc.Claims, alias string) (*config.Ressource, string, error) {
	r, raison, err := AutoriserDetail(c, cl, alias)
	if err != nil {
		return nil, raison, err
	}
	if r.Crons == nil {
		return nil, "ressource sans bloc crons : " + court(alias), ErrNonAutorise
	}
	if !r.Crons.WorkflowAutorise(cl.Repository, cl.JobWorkflowRef) {
		return nil, "workflow non autorisé pour les crons : " + court(cl.JobWorkflowRef), ErrNonAutorise
	}
	return r, "", nil
}

func court(s string) string {
	if len(s) > 80 {
		return s[:80] + "…"
	}
	return s
}
