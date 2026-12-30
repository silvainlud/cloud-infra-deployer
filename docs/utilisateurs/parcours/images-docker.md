# Suivre les images Docker

La page **Images Docker** inventorie les références `image:` des fichiers Compose du dépôt d'infrastructure, cherche les versions plus récentes dans les registres publics, résout les tags pilotés par variable et analyse les vulnérabilités avec Trivy. La référence Compose est déclarative : l'interface ne vérifie pas que l'image active dans Coolify lui correspond.

L'inventaire est informatif. Il ne déploie rien et ne modifie ni les ressources Coolify ni le dépôt. Seul l'assistant (voir plus bas) peut proposer une pull request, sur demande d'un opérateur.

## Chargement et actualisation

La page s'affiche immédiatement avec ce que le cache contient (aucun appel réseau à l'ouverture). Chaque traitement a son propre état : **en attente**, **en cours**, **disponible**, **périmé** (résultat conservé mais dernière actualisation en échec ou trop ancienne) ou **erreur**. Une erreur sur une image ou un registre n'empêche pas d'afficher les autres. Tant qu'un traitement est en cours, la page se relit toute seule.

- Le bouton **Actualiser** (opérateur) relance toutes les images ; le bouton de chaque ligne ne relance que cette image.
- Une actualisation périodique tourne au démarrage puis toutes les `DEPLOYER_DOCKER_IMAGES_INTERVAL` (24 h par défaut ; une valeur invalide empêche le démarrage). Un échec récent n'est pas rejoué en boucle.
- Le cache est Redis (`DEPLOYER_REDIS_URL`), non durable : sa perte ne perd aucune donnée de référence. Sans Redis, un cache mémoire est utilisé et signalé dans la page.

## Règles : `docker-images.yaml`

Fichier facultatif à la racine du dépôt lu. Un champ inconnu, une valeur invalide ou un doublon est refusé avec son chemin.

```yaml
version: 1
defaults:
  min_age: 2d          # âge minimal d'un tag avant suggestion (m, h, d ; 0d = pas d'attente)
images:
  postgres:
    max_update: minor  # major | minor | patch | none
    min_age: 7d
  ghcr.io/immich-app/immich-server:
    max_update: patch
    scan: false        # désactive l'analyse de vulnérabilités
```

La clé est le dépôt d'image sans tag (`postgres` = `docker.io/library/postgres`). Sans `min_age`, 2 jours s'appliquent ; la page indique l'origine de la valeur (intégrée, `defaults` ou image).

`max_update` borne la suggestion par rapport à la version déclarée : `major` (tout), `minor` (même majeure), `patch` (même majeure et mineure), `none` (pas de recherche).

## Choix de la version

Les tags comptent un à trois composants numériques, avec ou sans `v` (`16`, `16.2`, `v16.2.1`), plus une variante éventuelle (préfixe ou suffixe, par exemple `-alpine`) : seules les versions de la **même variante** sont comparées. Le classement privilégie la précision (trois composants avant deux, etc.), puis la version, puis la forme avec ou sans `v` de la déclaration ; une version moins précise n'est jamais suggérée si une version plus précise de la même série existe. Le tag `latest` est « à jour par convention » : cela ne prouve pas qu'une version immuable soit à jour. Un tag opaque, un digest ou un dépôt piloté par variable n'est pas comparé.

Une version publiée depuis moins que l'âge minimal n'est pas suggérée (état « version trop récente »). Docker Hub et Quay fournissent les dates de publication ; GitHub Container Registry les fournit par l'API GitHub Packages, avec le jeton `DEPLOYER_GHCR_TOKEN` (le jeton doit avoir la permission `read:packages` et accéder au paquet : un jeton « fine-grained » ne suffit pas, il faut un jeton classique) ; sans date, l'âge est signalé comme non vérifiable. Pour un dépôt de plus de 60 000 tags (la liste du registre est alphabétique), seuls les tags les plus récemment publiés sont lus, classés par date (ghcr.io avec le jeton, Docker Hub).

## Tags pilotés par une variable

Pour `image: app:${VERSION}`, la valeur est cherchée dans cet ordre : application du deployer (`ressources.yaml`) dont la variable est sans ambiguïté, puis variable de la ressource Coolify de la stack, sinon l'entrée est ignorée avec un avertissement. Les valeurs masquées ou sensibles ne sont jamais affichées et rendent l'entrée « non résolue ». L'origine de la valeur est indiquée.

## Vulnérabilités

Un worker Trivy distinct (`trivy-worker`, API HTTP authentifiée, sans accès à la socket Docker) analyse l'image identifiée par son **digest et sa plateforme** (`linux/amd64` par défaut). La référence courante et la version suggérée sont analysées séparément. Le SBOM est utilisé d'abord quand `TRIVY_WORKER_SBOM_TRUST=subject-digest` ; sinon, ou en cas d'échec, l'image est analysée (repli indiqué). Sans worker configuré (`DEPLOYER_TRIVY_WORKER_URL` et `DEPLOYER_TRIVY_WORKER_TOKEN`), l'inventaire fonctionne sans analyse.

## Fiche de détail

Cliquer sur le nom d'un service ouvre sa page de détail (`/images-docker/<stack>/<service>`, hors modale), les images étant regroupées par stack avec un logo selon l'image : ressource (serveur, stack, fichier, lien Coolify), référence, avertissements, analyses et **historique Git** des changements de la référence. Les dates sont celles des commits : elles ne prouvent ni un déploiement ni une mise en production. Un clone superficiel ou un fichier renommé limite l'historique, et la fiche l'affiche.

## Assistant de pull request (opérateur)

**Préciser des versions** ouvre une page dédiée (`/images-docker/assistant`) qui propose les entrées en `latest` ou en tag numérique à moins de trois composants. Pour chacune : versions candidates, valeur pré-remplie et modifiable, aperçu de la ligne et du diff par fichier (commentaires et mise en forme conservés). Une version trop récente ou hors `max_update` demande une confirmation explicite ; une version absente du registre, d'une autre variante ou antérieure est refusée ; une référence pilotée par variable ou par digest n'est jamais modifiée. Avant publication, les fichiers sont relus : si une déclaration a changé depuis l'aperçu, rien n'est publié. Une seule pull request est créée (branche `images-docker/…`, mêmes variables `DEPLOY_GITHUB_*` que les confirmations) ; elle n'est ni fusionnée ni déployée.

## Variables d'environnement

| Variable | Rôle |
| --- | --- |
| `DEPLOYER_DOCKER_IMAGES_INTERVAL` | fréquence d'actualisation (`30m`, `24h`, `2d`), 24 h par défaut |
| `DEPLOYER_DOCKER_IMAGES_SCAN_CONCURRENCY` | analyses simultanées, 2 par défaut (32 au plus) |
| `DEPLOYER_DOCKER_IMAGES_PLATFORM` | plateforme analysée, `linux/amd64` |
| `DEPLOYER_REDIS_URL` | cache Redis non durable |
| `DEPLOYER_TRIVY_WORKER_URL` / `_TOKEN` / `_ALLOW_HTTP` | worker Trivy (jeton de 32 caractères au moins ; HTTP seulement en boucle locale ou avec `_ALLOW_HTTP`) |

Côté worker : `TRIVY_WORKER_TOKEN`, `TRIVY_WORKER_LISTEN`, `TRIVY_BIN`, `TRIVY_CACHE_DIR`, `TRIVY_WORKER_TIMEOUT`, `TRIVY_WORKER_MAX_CONCURRENT`, `TRIVY_WORKER_SBOM_TRUST` (`off` | `subject-digest`). L'image se construit avec `deploy/Dockerfile.trivy-worker`.

## Redis et worker Trivy en local

`make dev` démarre Redis et le worker Trivy (`compose.yaml`, ports publiés sur `127.0.0.1` seulement) ; `make undev` les arrête. Les variables correspondantes sont en commentaire dans `.env.local.example` (`DEPLOYER_REDIS_URL=redis://127.0.0.1:6379`, `DEPLOYER_TRIVY_WORKER_URL=http://127.0.0.1:8090` et le jeton de développement). En production, le workflow de release publie l'image du worker sous `ghcr.io/<propriétaire>/trivy-worker` (mêmes tags que les autres images, sans redéploiement automatique).

## Registres pris en charge

Les images de **Docker Hub** (`docker.io`, y compris les références sans nom de registre) sont toujours comparées et analysées. `ghcr.io` l'est dès que `DEPLOYER_GHCR_TOKEN` est défini : un jeton GitHub avec le seul droit `read:packages`, en variable secrète de l'application deployer (dans `.env.local` en local). Le même jeton doit être donné au worker Trivy sous le nom `TRIVY_WORKER_GHCR_TOKEN` (le `compose.yaml` local le fait tout seul) ; il n'est utilisé que pour `ghcr.io` et n'apparaît jamais dans les journaux.

Les images des autres registres (`quay.io`, registres privés) et celles de `ghcr.io` sans jeton affichent le statut « Registre exclu » : aucune requête n'est faite vers ce registre et elles ne sont pas analysées. Les dates de publication des tags GHCR viennent de l'API GitHub Packages (jeton classique `read:packages`) ; si elles sont indisponibles, les versions suggérées portent un avertissement d'âge non vérifiable (l'assistant le rappelle sans l'exiger).
