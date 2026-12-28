# Documentation utilisateur du deployer

Le deployer permet de déclencher des opérations d'infrastructure depuis GitHub Actions ou depuis son interface.

## Commencer

- [Premiers pas](demarrage.md)
- [Naviguer dans l'interface](interface.md)
- [Comprendre les ressources configurées](configuration/ressources.md)
- [Ajouter et paramétrer une application](configuration/deploiement-application.md)
- [Ajouter une sauvegarde](configuration/sauvegarde.md)
- [Configurer un client Keycloak](configuration/client-keycloak.md)
- [Diagnostiquer une opération](diagnostic.md)
- [Mettre en place une GitHub Action](actions/installation.md)
- [Déployer une application](actions/deployer.md)
- [Synchroniser les sauvegardes](actions/sauvegardes.md)
- [Synchroniser les crons](actions/crons.md)
- [Synchroniser Traefik](actions/traefik.md)
- [Mettre à jour le proxy Traefik](actions/traefik-proxy.md)
- [Redémarrer un cluster](actions/cluster.md)

## Parcours dans l'interface

- [Confirmer les éléments incertains](parcours/confirmations.md)
- [Gérer les liaisons Coolify](parcours/conformite.md)
- [Inventorier les images Docker](parcours/images-docker.md)

## Principes

- utilisez une version de référence, idéalement une version majeure comme `@v2` ou un SHA validé ;
- les GitHub Actions demandent un jeton OIDC GitHub avec une durée de vie limitée ;
- chaque opération est exécutée dans un périmètre déclaré dans la configuration du deployer ;
- les résumés, journaux et artefacts doivent être contrôlés avant une opération sensible ;
- les mots de passe et jetons ne sont pas à placer dans les fichiers de configuration du dépôt applicatif.

## Documentation interne

Les documents d'architecture, de migration et de développement sont conservés dans [`docs/rust/`](../rust/). Ils ne font pas partie des procédures destinées aux utilisateurs externes.
