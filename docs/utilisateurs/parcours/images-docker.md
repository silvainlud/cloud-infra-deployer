# Inventorier les images Docker

La page **Images Docker** inventorie les références `image:` des fichiers Compose du dépôt d'infrastructure, puis recherche les tags de version numérique plus récents dans les registres publics pris en charge. La référence Compose est déclarative : l'interface ne vérifie pas que l'image actuellement active dans Coolify lui correspond.

Cette fonctionnalité est strictement informative. Elle ne modifie ni les fichiers, ni les images, ni les ressources Coolify ; elle ne redéploie rien et ne crée pas de pull request.

## Règles de mise à jour

Les règles facultatives sont définies dans `docker-images.yaml`, à la racine du dépôt d'infrastructure lu :

```yaml
version: 1
images:
  postgres:
    max_update: minor
  ghcr.io/immich-app/immich-server:
    max_update: patch
```

La clé est le nom du dépôt d'image, sans tag. `postgres` désigne l'image officielle `docker.io/library/postgres`. Sans règle explicite, aucune restriction n'est appliquée : toute version numérique plus récente peut être suggérée, y compris une montée majeure.

`max_update` indique le changement maximal autorisé par rapport à la version déclarée :

- `major` : changements majeurs, mineurs et correctifs ;
- `minor` : même version majeure, changements mineurs et correctifs ;
- `patch` : même version majeure et mineure, correctifs seulement ;
- `none` : ne pas consulter le registre pour cette image.

Par exemple, `postgres:16.2` avec `max_update: minor` peut suggérer une version plus récente de PostgreSQL 16, mais ne suggérera pas PostgreSQL 17. La colonne « Dernière version numérique » peut afficher une version hors règle ; seule la colonne « Suggestion selon la règle » propose une version autorisée. La règle filtre uniquement les suggestions : elle n'autorise ni ne déclenche une mise à jour.

## Limites de comparaison

Les tags distants ne sont retenus que s'ils correspondent à `X.Y.Z`, `vX.Y.Z`, `X.Y.Z-suffixe` ou `vX.Y.Z-suffixe`, avec trois composants numériques (par exemple `16.2.1`, `v16.2.1` ou `16.2.1-alpine`). La variante suffixée est déterminée par le tag déclaré dans Compose ; les tags suffixés différemment ne sont pas mélangés. Les tags à deux composants et les alias non numériques (`latest`) sont ignorés. Si le registre ne publie pas de tag de la variante attendue, ou si le tag déclaré lui-même est opaque, l'image est signalée comme non comparable. Les références utilisant une variable Compose et les références par digest sont également non comparables.

La vérification anonyme prend en charge Docker Hub, GitHub Container Registry (`ghcr.io`) et Quay (`quay.io`). Les registres privés, les autres registres ou une réponse réseau indisponible sont indiqués comme indisponibles ; aucun identifiant de registre n'est configuré ni demandé par cette fonctionnalité.

Les tags de registre réussis sont mis en cache en mémoire pendant 15 minutes ; les erreurs pendant une minute. Les demandes simultanées pour un même dépôt sont regroupées. La date de génération de l'inventaire est affichée ; une erreur sur un registre n'empêche pas l'affichage des autres images.
