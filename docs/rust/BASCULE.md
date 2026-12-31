# Bascule du proxy Go vers l'image Rust

Checklist ordonnée et **réversible**. Le dépôt cloud-infra contient aujourd'hui la stack mère **`src/project/deployer`**, encore découpée en deux sous-stacks (`api` et `ui`), chacune sa
ressource Coolify (voir « Cloud-infra : une seule stack » ci-dessous) sur project.silvain.eu (détail et fichiers : `src/project/deployer/README.md` de cloud-infra, qui fait foi pour les compose,
`stack.env`, `.env.example`, `endpoint.md` et `KEYCLOAK-CLIENT.md`) :

**Une seule stack.** L'interface, l'API des tâches et le proxy GitHub tournent dans le même processus (`deployer-web serve`, plus de `DEPLOYER_MODE`, plus de
sous-commande `gateway`) : une ressource Coolify, un conteneur, une base SQLite. Deux domaines saisis dans Coolify (un par service, aucun label Traefik), l'interface passant par un service Caddy pour que `private-app` s'y applique seul plus tard :

| Domaine | Port du conteneur | Accès |
|---|---|---|
| `https://api.deploy.project.silvain.eu:8081` sur le service `deployer` (appelé par GitHub : `/api/tasks`, jeton OIDC) | `DEPLOY_LISTEN` (8081) | public |
| `https://deploy.project.silvain.eu:8080` sur le service `caddy` (interface, `/api/*`, `/auth/*`) | `DEPLOYER_LISTEN` (8080) | Keycloak (`private-app` ajouté plus tard sur `caddy`) |

Image Rust (`cloud-infra-deployer-rs`) ; le proxy Go (`deploy-gateway`) reste en service tant que la bascule n'est pas validée (§2).

L'image Rust est publiée à côté de l'image Go (`ghcr.io/silvainlud/cloud-infra-deployer-rs`, `…/traefik-writer-rs`, mêmes tags `vX.Y.Z` et `X.Y.Z`) et
**n'est jamais redéployée automatiquement** : le job `redeployer` de `release.yml` ne touche que l'image Go (clé de ressource `deploy-gateway` de
`src/project/deployer/api/config/ressources.yaml` et variable `TAG_VERSION_DEPLOY_GATEWAY`, **inchangées** : à renommer avec ce dépôt, pas avant). La
production reste sur Go tant que chaque étape ci-dessous n'est pas validée. Il n'y a **plus de domaine d'essai** (`deploy-rs`) ni de copie
temporaire du proxy : le proxy Rust se valide par la bascule elle-même, avec retour arrière (§3) ; l'interface, elle, se valide en entier avant.

**Contrat des actions.** Les actions (`actions/*@v2`) soumettent désormais des tâches (`POST /api/tasks`, puis `GET /api/tasks/{id}/result`) au lieu des routes `/v1/*` : elles ne parlent plus qu'au service Rust (le proxy Go ne sert pas `/api/tasks`). La version de l'action et l'image déployée sur `api.deploy.project.silvain.eu` doivent donc changer ensemble ; les anciens contrats `/v1/*` n'existent plus côté Rust.

Ce document ne modifie pas cloud-infra.

## 0. Prérequis (à faire une fois, sans effet sur la production)

1. **Keycloak** : client `deployer` et groupes `deployer-viewers` / `deployer-admins` (`src/project/deployer/ui/KEYCLOAK-CLIENT.md`).
2. **DNS Headscale** : `deploy.project.silvain.eu` sous `domaines.project` de `commun/headscale/ips-tailnet.yaml` puis `make dns` ; ACL des utilisateurs
   autorisés à joindre `100.64.0.13`. DNS public vers project pour le certificat.
3. **Images** : la première release qui contient `publier-rs` publie `cloud-infra-deployer-rs:vX.Y.Z` (privée ; le jeton `read:packages` déjà
   enregistré dans Coolify convient). Vérifier dans l'onglet *Packages* du dépôt avant de continuer.
4. **Jetons** : par équipe Coolify, un jeton **en lecture** pour `ui` (`read`, `read:sensitive`), distinct de celui d'`api` ; jeton Git en lecture seule sur
   cloud-infra (`CLOUD_INFRA_READ_TOKEN`, `Contents: read`, ce seul dépôt) pour la synchronisation intégrée de `ui`.
5. **Sauvegarde du volume** : `docs/rust/SQLITE-CLOUD-INFRA.md` (job `files-deployer`, namespace `silvain-eu-cloud-provider`) **avant** le premier démarrage en production.

Notes de conception : la stack lit à la fois la configuration Keycloak et celle du proxy (`DEPLOY_OWNER_IDS`, `ressources.yaml`, jetons Coolify). Une seule base SQLite
(`/app-data/deployer`, lecture-écriture, jamais `:ro`) : voir `SQLITE-CLOUD-INFRA.md` et `CONCEPTION.md`.
`DEPLOYER_AUTH_DEV` ne doit **jamais** être défini en production. Cloud-infra arrive sur project par la synchronisation intégrée du service (`git fetch` à la demande, indépendant des
déploiements Coolify) ; repli : « Preserve Repository » avec montage `../../..:/cloud-infra:ro` et `CLOUD_INFRA_DIR=/cloud-infra`.

**Fraîcheur du clone lu** (en-tête de l'interface : SHA court, âge, infobulle avec sujet, date et worktree). Le service relit le dépôt à chaque requête (le lien
`current` de git-sync est résolu à chaque lecture, aucun cache ne survit à une bascule ; le seul cache, celui de l'état Coolify du diagramme, est invalidé dès que le SHA
change). Variables :

| Variable | Défaut | Rôle |
|---|---|---|
| `DEPLOYER_REPO_MAX_AGE` | `15m` | au-delà, bandeau « Données périmées » (secondes, ou `90s`, `15m`, `2h`) |
| `DEPLOYER_REPO_GIT_URL` | (absent : pas de synchronisation intégrée) | dépôt à lire, sans identifiants dans l'adresse. Active la synchronisation intégrée : le service fait lui-même un `git fetch` en lecture seule, sans sidecar. Alors **`CLOUD_INFRA_DIR` est le dossier de travail** (`repo.git`, `worktrees/<sha>`, `current`) et le dépôt lu est `<CLOUD_INFRA_DIR>/current` : une seule variable de chemin (volume `/data/repo` conseillé). Sans cette variable, `CLOUD_INFRA_DIR` est un clone existant, lu tel quel |
| `DEPLOYER_REPO_GIT_BRANCH` | `main` | branche suivie |
| `DEPLOYER_REPO_GIT_TOKEN` | (absent) | jeton `Contents: read` sur ce seul dépôt (`CLOUD_INFRA_READ_TOKEN`) ; envoyé dans un en-tête par l'environnement du processus git, jamais dans une adresse ni un journal |
| `DEPLOYER_REPO_SYNC_INTERVAL` | `15m` | minuteur de secours si le webhook est manqué (`0` le coupe) |
| `DEPLOYER_REPO_WEBHOOK_SECRET` | (absent : webhook refusé) | active `POST /api/depot/webhook` (webhook GitHub `push`, signature `X-Hub-Signature-256`) |

**Remplacement du sidecar `git-sync`.** La synchronisation se déclenche à la demande : bouton « Synchroniser maintenant » (opérateur, soumet la tâche `depot-synchronisation` par `POST /api/tasks` puis ouvre son exécution), webhook GitHub `push`
(Settings → Webhooks, charge utile `application/json`, secret = `DEPLOYER_REPO_WEBHOOK_SECRET`, adresse publique de `/api/depot/webhook`, la seule route sans session : elle
exige la signature et répond 202 sans attendre), minuteur lent de secours, et au démarrage. Le sidecar interrogeait toutes les 2 minutes pour rien et git-sync v4 n'a pas de webhook
entrant. Chaque révision est extraite dans `worktrees/<sha>` puis le lien `current` est basculé de façon atomique (les deux derniers worktrees sont conservés pour les lectures en cours) ;
un échec (réseau, jeton) laisse le clone courant intact et la fraîcheur (`age_secondes`) se compte depuis la **dernière synchronisation réussie**, même sans nouveau commit (et non depuis la date du dernier commit) : le bandeau « Données périmées » apparaît au-delà de `DEPLOYER_REPO_MAX_AGE` sans synchronisation réussie. `DEPLOY_GITSYNC_URL` (ancien relais) n'existe plus. L'image contient `git`.
Migration : retirer `deployer-ui-git-sync` du compose, monter un volume sur `/data/repo`, définir `CLOUD_INFRA_DIR=/data/repo` et les variables ci-dessus.
sans `git`, c'est la date de dernière mise à jour du clone, signalée comme telle.

## Cloud-infra : une seule stack (à faire, ce dépôt ne le modifie pas)

Le découpage `deployer/api` + `deployer/ui` n'a plus de raison d'être : un seul conteneur `deployer`, lancé sans `DEPLOYER_MODE`, sert l'interface sur 8080 et le proxy sur 8081.
Dans cloud-infra :

1. Fusionner `src/project/deployer/{api,ui}` en `src/project/deployer/` : un `compose.yaml` (service `deployer`, volume `/app-data/deployer:/data`, un service `caddy` (Caddyfile dans `config/`) :
   domaines saisis dans Coolify : `deploy.project…:8081` sur `deployer`, `deployer.project…:8080` sur `caddy`), un `stack.env` (variables des deux sous-stacks, sans
   `DEPLOYER_MODE` ni `DEPLOYER_INSTANCE`), `config/` (`ressources.yaml`, `traefik.yaml`), un seul `.env.example`, un seul `README.md`, `KEYCLOAK-CLIENT.md` et `endpoint.md`.
2. Healthcheck : `["CMD", "/usr/local/bin/deployer-web", "sante"]` (sonde `DEPLOYER_LISTEN`).
3. Une seule ressource Coolify : conserver celle de l'ancien `deploy-gateway` (même domaine appelé par GitHub), y ajouter le domaine de l'interface ; supprimer la ressource `ui`.
4. Le sidecar `git-sync` disparaît (voir « Remplacement du sidecar » ci-dessus) ; le sidecar d'instantané SQLite reste dans la stack unique.
5. `reseau.yaml` : un seul nœud `project/deployer` (puis `make diagramme`).

## Ordre des opérations

1. Publier les images `-rs` (prérequis 3). 2. Créer la ressource Coolify `deployer/ui` et valider l'interface (§1). 3. Basculer `deployer/api` (§2). 4. Surveiller (§2, étape 4).
5. Dans une release **dédiée**, passer `redeployer` à l'image Rust (§2, étape 5). 6. Supprimer `legacy-go/` (§4).

## 1. Validation de l'interface (`project/deployer/ui`, aucun risque pour la production)

Ressource Coolify : Base Directory `/src/project/deployer`, Docker Compose Location `/ui/compose.yaml`, « Preserve Repository » activé. Chaque case est cochée
avec une preuve (lien du run, extrait de journal sans secret). Arrêt à la première anomalie.

- [ ] Conteneurs `deployer-ui`, `deployer-sqlite-snapshot` `healthy` ; `https://deploy.project.silvain.eu/healthz` → 200 depuis le VPN, **403 hors tailnet**.
- [ ] Connexion Keycloak : un membre de `deployer-admins` est opérateur, de `deployer-viewers` lecteur, un autre compte → 403.
- [ ] Le diagramme montre l'état de `main` : un commit de test dans cloud-infra apparaît en moins de 3 minutes (git-sync) sans redéploiement (webhook : quelques secondes ; sinon minuteur de secours).
- [ ] **Diagnostic** (`deployer-web diagnostic-sauvegardes` dans le conteneur) : variables Coolify lues, références `{{team.X}}` résolues, aucune valeur affichée.
- [ ] Onglet **Sauvegardes** : états Databasus, Zerobyte et Healthchecks, puis *simulation* de synchronisation ; comparer avec le rapport de
  `actions/sauvegardes` côté Go (mêmes éléments `cree`/`inchange`/`orphelin`). N'appliquer que si la simulation est identique.
- [ ] Redémarrage du conteneur : l'historique est conservé ; une opération en cours devient « échec (interrompue par un redémarrage) ».
- [ ] Copie cohérente SQLite produite par le sidecar (`/app-data/deployer/sauvegarde/deployer.db`) et job `files-deployer` visible dans Healthchecks.

## 2. Bascule du proxy (`project/deployer/api`)

Chemins du dépôt cloud-infra : `src/project/deployer/api/{compose.yaml,stack.env,config/ressources.yaml,config/traefik.yaml}`. La sous-stack garde la ressource
Coolify, le domaine et le conteneur `deploy-gateway` de l'ancienne stack. Les modifications exactes sont décrites dans `src/project/deployer/api/README.md`
(« Bascule vers l'image Rust », non appliquée) ; en résumé :

1. Fenêtre calme (aucun déploiement GitHub en cours). Noter le tag Go en production (variable Coolify `TAG_VERSION_DEPLOY_GATEWAY`).
2. `compose.yaml` : image `ghcr.io/silvainlud/cloud-infra-deployer-rs:<tag>`, `user: "10001:10001"` (65532 dans l'image Go : revoir le propriétaire de
   `/app-data/deploy-gateway/state`), volume `/app-data/deployer:/data` (**même dossier que `ui`**, jamais `:ro`), healthcheck
   `["CMD", "/usr/local/bin/deployer-web", "sante"]`. `stack.env` : `DEPLOY_LISTEN=0.0.0.0:8080` pour garder le port et le domaine de l'image Go tant que l'interface n'est pas dans la même stack
   (ne **pas** définir `DEPLOYER_MODE` : il est refusé), `DEPLOY_STATE_DIR=/state` (import unique de l'ancien état Go).
3. Valider tout de suite après le redéploiement :
   - [ ] `GET https://deploy.project.silvain.eu/healthz` → 200 et `version` attendue ; `/api/me` → 404 (aucune interface sur ce port).
   - [ ] **Déploiement de test** : `actions/deployer` sur **une ressource sans risque**, rollback activé ; Deployment GitHub, idempotence (même `cle_idempotence`, même résultat).
   - [ ] **Sauvegardes** : `actions/sauvegardes` en simulation via le proxy, rapport identique à celui du Go.
   - [ ] **Traefik** : `actions/traefik` en simulation (lecture seule) ; **crons** : validation (pull request) puis synchronisation sur un dépôt de test.
   - [ ] Base partagée : le déploiement de test apparaît dans les dernières exécutions de l'accueil ; un redémarrage de l'interface ne marque pas en échec le déploiement en cours du proxy.
   - [ ] Redémarrage du conteneur : l'état d'idempotence est conservé (SQLite) ; aucun secret dans `docker logs`.
4. Surveiller 24 h : déploiements réels, `/healthz`, journaux, sauvegarde du volume.
5. `release.yml` redéploie encore la ressource `deploy-gateway` avec l'image Go : dans une release **dédiée** (jamais en même temps que la bascule),
   publier l'image Rust comme image principale du `redeployer`.

## 3. Retour arrière (à tout moment avant l'étape finale)

Critères : `/healthz` du proxy en échec plus de 5 min, un déploiement de production qui échoue pour une cause propre au proxy, une divergence du
rapport de sauvegardes avec le Go, une fuite de secret dans un journal ou une réponse, une corruption de la base SQLite.

1. **Proxy** : repasser `project/deployer/api` à l'image Go (tag noté en §2, étape 1, `TAG_VERSION_DEPLOY_GATEWAY`), rétablir l'ancien `stack.env` et redéployer.
   Le dossier d'état n'est pas détruit (le Go relit `etat.json`) ; les opérations en vol côté Rust sont terminées par Coolify : relire leur état dans Coolify.
2. **Interface** : indépendante du proxy, elle peut rester en service ; sinon arrêter la sous-stack `deployer/ui` (ne pas supprimer `/app-data/deployer` : il porte aussi la base du proxy).

## 4. Étape finale : supprimer `legacy-go/`

**État (décommissionnement partiel).** Déjà fait : les actions `crons` et `sauvegardes` n'utilisent plus Go (`cargo run -p deployer-web -- valider-… / ecrire-crons`) ;
les fixtures lues par les tests Rust sont copiées dans `rust/domain/testdata/{editeur,traefik,sauvegardes}` ; `legacy-go/cmd/dev`, les cibles `make dev-gateway`/`run`
et le Go du devcontainer sont retirés. **Reste (bloquant tant que la production est sur l'image Go)** : `legacy-go/` (sources, `go.mod`, Dockerfiles), la construction et la
publication des images Go dans `release.yml` (job `publier`, `tests` avec `go vet`/`go test`), le job `redeployer` (déploie `TAG_VERSION_DEPLOY_GATEWAY`), `ci.yml` (jobs `go`, `image-go`),
et le job `validation` de `sync-sauvegardes.yml` de cloud-infra, qui lance encore le Go via `legacy-go` de ce dépôt. À faire dans l'ordre ci-dessous une fois ces points basculés.

À faire seulement après plusieurs jours en production sur Rust sans retour arrière :

1. `release.yml` : supprimer `IMAGE`/`IMAGE_WRITER` Go, la construction depuis `legacy-go/`, les étapes `go vet`/`go test`, et faire de `publier-rs`
   la publication principale ; adapter `redeployer` à l'image Rust. `ci.yml` : supprimer le job `go` et les builds `legacy-go/`.
2. `actions/crons` et `actions/sauvegardes` : remplacer `go run ./cmd/deploy-gateway …` par le binaire Rust (`deployer-web valider-crons`,
   `ecrire-crons`, `valider-sauvegardes`), et retirer `setup-go`.
3. Rust : déplacer les fixtures encore lues dans `legacy-go/internal/*/testdata` (sauvegardes, traefik, éditeur `.golden`) vers `rust/**/testdata`.
4. Makefile (`legacy-test`, `dev`, `run`), `.devcontainer` (image Go, `go mod download`), README et `docs/rust/PARITE.md` : retirer les mentions Go.
5. `git rm -r legacy-go/` en un commit, après avoir créé un tag `legacy-go-final` pour pouvoir le retrouver.
6. cloud-infra : retirer l'ancienne configuration Go de `project/deployer/api` (HEADSCALE-ACL, spécifications) ; le dossier reste, avec l'image Rust. La clé de ressource
   `deploy-gateway` de `ressources.yaml` et `TAG_VERSION_DEPLOY_GATEWAY` se renomment alors avec `release.yml`.
