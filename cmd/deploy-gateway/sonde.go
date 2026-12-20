package main

import (
	"context"
	"log/slog"
	"sort"
	"time"

	"github.com/silvainlud/cloud-infra-deployer/internal/config"
	"github.com/silvainlud/cloud-infra-deployer/internal/server"
)

// sondeRessources vérifie au démarrage que chaque uuid du fichier existe dans Coolify (GET application) et journalise
// un avertissement sinon. Informatif : n'empêche jamais le démarrage (Coolify peut démarrer après le proxy).
// Retourne les alias en défaut.
func sondeRessources(ctx context.Context, cfg *config.Config, clients map[string]server.Coolify, log *slog.Logger) []string {
	alias := make([]string, 0, len(cfg.Ressources))
	for a := range cfg.Ressources {
		alias = append(alias, a)
	}
	sort.Strings(alias)
	var ko []string
	for _, a := range alias {
		r := cfg.Ressources[a]
		cctx, cancel := context.WithTimeout(ctx, 10*time.Second)
		_, err := clients[r.Serveur].Sante(cctx, r.UUID)
		cancel()
		if err != nil {
			ko = append(ko, a)
			log.Warn("sonde au démarrage : ressource Coolify injoignable ou uuid inconnu", "alias", a, "serveur", r.Serveur, "erreur", err.Error())
		} else {
			log.Info("sonde au démarrage : ressource Coolify trouvée", "alias", a)
		}
	}
	return ko
}
