# GitHub Actions du deployer

Six actions composites sont disponibles pour déclencher les opérations du deployer depuis un workflow GitHub.

| Action | Usage |
|---|---|
| [`deployer`](deployer.md) | Déployer une ressource, vérifier sa santé et, si nécessaire, revenir à l'ancienne valeur. |
| [`sauvegardes`](sauvegardes.md) | Simuler ou appliquer une synchronisation des sauvegardes. |
| [`crons`](crons.md) | Synchroniser les checks Healthchecks.io et publier leurs URL dans un dépôt privé. |
| [`traefik`](traefik.md) | Synchroniser des fichiers Traefik sur les serveurs ciblés. |
| [`traefik-proxy`](traefik-proxy.md) | Mettre à jour les compose du proxy Traefik avec retour arrière automatique. |
| [`cluster`](cluster.md) | Prévisualiser ou redémarrer les membres d'un cluster. |

Commencez par la [mise en place commune](installation.md).
