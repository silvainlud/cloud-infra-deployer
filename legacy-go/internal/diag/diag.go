// Package diag sépare ce qui reste dans les journaux de la gateway (cause technique complète) de ce qui est renvoyé à l'appelant
// (code stable, message court, identifiant d'opération). Les erreurs de configuration actionnables (variable introuvable, canal
// manquant…) ne passent pas par ici : elles restent détaillées dans le résumé.
package diag

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"net"
	"strings"

	"github.com/silvainlud/cloud-infra-deployer/internal/coolify"
	"github.com/silvainlud/cloud-infra-deployer/internal/databasus"
	"github.com/silvainlud/cloud-infra-deployer/internal/healthchecks"
)

// Codes stables renvoyés à l'action.
const (
	DelaiDepasse      = "delai_depasse"
	Annule            = "annule"
	Reseau            = "reseau_indisponible"
	EchecDatabasus    = "echec_databasus"
	EchecHealthchecks = "echec_healthchecks"
	EchecCoolify      = "echec_coolify"
	EchecInterne      = "echec_interne"
)

// Classer renvoie le code et le message court d'une erreur technique ; technique=false pour une erreur de configuration
// (qui garde son détail dans le résumé).
func Classer(err error) (code, message string, technique bool) {
	var (
		da *databasus.ErreurAPI
		hc *healthchecks.ErreurHTTP
		co *coolify.ErreurHTTP
		ne net.Error
	)
	switch {
	case err == nil:
		return "", "", false
	case errors.Is(err, context.DeadlineExceeded):
		return DelaiDepasse, "délai dépassé", true
	case errors.Is(err, context.Canceled):
		return Annule, "opération annulée", true
	case errors.As(err, &da):
		return EchecDatabasus, "échec de l'appel à Databasus", true
	case errors.As(err, &hc):
		return EchecHealthchecks, "échec de l'appel à Healthchecks", true
	case errors.As(err, &co), errors.Is(err, coolify.ErrIndisponible):
		return EchecCoolify, "échec de l'appel à Coolify", true
	case errors.As(err, &ne):
		if ne.Timeout() {
			return DelaiDepasse, "délai dépassé", true
		}
		return Reseau, "service injoignable", true
	}
	return "", "", false
}

// Annotee : erreur technique accompagnée d'une note actionnable et non sensible (ex. « ancienne configuration restaurée »), conservée
// dans le message court renvoyé à l'appelant.
type Annotee struct {
	Err  error
	Note string
}

func (a *Annotee) Error() string { return a.Err.Error() + " ; " + a.Note }
func (a *Annotee) Unwrap() error { return a.Err }

// Reduit : texte court pour l'appelant, qui renvoie vers les journaux ; une erreur de configuration est renvoyée telle quelle.
func Reduit(err error, op string) string {
	code, msg, tech := Classer(err)
	if !tech {
		return err.Error()
	}
	note := ""
	var a *Annotee
	if errors.As(err, &a) {
		note = " ; " + a.Note
	}
	return fmt.Sprintf("%s [%s]%s : voir les logs de la gateway (opération %s)", msg, code, note, op)
}

// Journaliser écrit la cause complète dans les journaux de la gateway : ⏱️ pour un délai, ❌ sinon. Rien d'autre qu'un message d'erreur
// de client (jamais de secret, de corps de requête ni de jeton).
func Journaliser(lg *slog.Logger, op, phase, ressource string, err error, attrs ...any) {
	if lg == nil || err == nil {
		return
	}
	code, _, tech := Classer(err)
	em := "❌"
	if code == DelaiDepasse {
		em = "⏱️"
	}
	var co *coolify.ErreurHTTP
	if errors.As(err, &co) {
		attrs = append(attrs, "methode", co.Methode, "chemin", co.Chemin, "http", co.Code, "indice", strings.TrimPrefix(co.Indice(), ". Indice : "))
	}
	a := append([]any{"operation", op, "phase", phase, "ressource", ressource, "code", code, "technique", tech, "erreur", err.Error()}, attrs...)
	lg.Error(em+" "+phase+" : "+ressource, a...)
}
