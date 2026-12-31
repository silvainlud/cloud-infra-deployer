# Images Docker : configuration (administrateur)

Documentation d'exploitation de la page **Images Docker** : fichier de règles, variables d'environnement, Redis, worker Trivy et registres. Le guide destiné aux utilisateurs de l'application est `docs/utilisateurs/parcours/images-docker.md`.

Les règles `docker-images.yaml` (propres au dépôt d'infrastructure) sont décrites dans le guide utilisateur.

## Variables d'environnement

| Variable | Rôle |
| --- | --- |
| `DEPLOYER_DOCKER_IMAGES_AUTO` | `1` rétablit l'analyse périodique en mode local (`DEPLOYER_AUTH_DEV=1`), où elle est coupée : chaque redémarrage la relancerait ; le bouton « Actualiser » reste disponible |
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

## Comportement des registres

- Les tags comptent un à trois composants numériques ; les empreintes de commit (`sha-…`) ne sont jamais des versions.
- Dates de publication : Docker Hub et Quay les fournissent ; ghcr.io les fournit par l'API GitHub Packages avec `DEPLOYER_GHCR_TOKEN` (jeton classique `read:packages`, un jeton « fine-grained » ne suffit pas). Pour un dépôt de plus de 60 000 tags, seuls les tags les plus récemment publiés sont lus (ghcr.io avec le jeton, Docker Hub).
- Une limitation de débit (HTTP 429 ou 503) est retentée jusqu'à 4 fois en respectant `Retry-After` (30 s au plus).
- Si la lecture par date est impossible sur un dépôt énorme (jeton refusé par l'API GitHub, paquet d'une organisation sans accès), le deployer lit seulement les tags de version dans la liste alphabétique du registre (ceux qui commencent par un chiffre, puis par `v`), sans dates : la page l'indique et l'âge des versions est alors non vérifiable.
- **Docker Hub : limite de requêtes anonymes** (erreur « too many requests », HTTP 429) : renseigner `DEPLOYER_DOCKERHUB_USERNAME` et `DEPLOYER_DOCKERHUB_TOKEN` (jeton d'accès Docker Hub en lecture seule). Le deployer les envoie uniquement à `auth.docker.io` pour lire les tags et les manifestes ; le compose les transmet au worker Trivy (`TRIVY_WORKER_DOCKERHUB_USERNAME` et `_TOKEN`), qui ne s'en sert que pour les images `docker.io` (la base de vulnérabilités est téléchargée sans identifiant). Sans compte, les téléchargements sont limités par adresse IP (environ 100 par 6 heures). Dans tous les cas, le worker retente jusqu'à deux fois, après 20 puis 40 secondes, une analyse refusée pour limite de téléchargements.
