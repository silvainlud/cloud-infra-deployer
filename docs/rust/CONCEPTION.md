# Deployer en Rust : conception

## Architecture hexagonale

```
web (adaptateur entrant : axum, sessions, OIDC)  ─┐
adapters (sortants : disque, Coolify, stockage)  ─┼─▶ application (ports + cas d'usage) ─▶ domain (règles pures)
```

| Crate | Rôle | Dépend de |
|---|---|---|
| `domain` | catalogue des stacks, modèle `reseau.yaml`, runs/traces/rapports, constats, rôles, `check_consistency`, et pour le proxy de déploiement : `ressources.yaml` (validation), autorisation des revendications GitHub, état des déploiements, critère de santé, limiteur (tout pur) | rien |
| `application` | ports `InfraRepo`, `CoolifyReader`, `RunStore`, `Clock` ; `RunService`, `QueryService`, trait `Pipeline` ; proxy : ports `CoolifyDeployer`, `TokenVerifier`, `DeployStateStore`, `Journal`, `DeploymentService`, faux en mémoire (`deploy::fakes`) | domain |
| `adapters` | `FsInfraRepo` (lecture seule), `HttpCoolify` (GET), `FsRunStore`, `OidcClient` ; proxy : `HttpCoolifyDeployer`, `GithubOidcVerifier` + `HttpJwks`, `FsDeployStateStore`, `TracingJournal` | domain, application |
| `web` | routes JSON, sessions, fichiers statiques, routeur du proxy `/v1/*`, sous-commandes CLI, composition root (`main.rs`) | tout |

Une nouvelle pipeline = une implémentation de `Pipeline` enregistrée dans `main.rs`. Un nouveau système externe = un port dans `application` + un adaptateur.

## API (toutes sous session, sauf `/healthz` et `/auth/*`)

| Route | Rôle requis | Usage |
|---|---|---|
| `GET /healthz` | aucun | version |
| `GET /auth/login`, `/auth/callback`, `POST /auth/logout` | aucun | OIDC code + PKCE S256 |
| `GET /api/me` | session | identité et rôle |
| `GET /api/pipelines` | viewer | pipelines disponibles |
| `POST /api/pipelines/{id}/runs` | operator | lancement (202 + id), en-tête `X-Requested-With: deployer` |
| `GET /api/runs`, `/api/runs/{id}` | viewer | historique, traces, rapport |
| `GET /api/diagram` | viewer | diagramme, catalogue, constats du dernier rapport |

## Proxy de déploiement GitHub (`/v1/*`)

Même contrat que le `deploy-gateway` Go, pour que l'action `actions/deployer` fonctionne sans changement : mêmes routes, mêmes codes d'erreur JSON (`code` + `message`), mêmes variables d'environnement, même `ressources.yaml` (version 1). Ces routes ne passent **pas** par la session Keycloak : elles sont servies par un second routeur (`gateway_router`), authentifié par le jeton OIDC de GitHub Actions (RS256, JWKS en cache, `iss`, `aud`, `exp`/`nbf` ±60 s, `repository_owner_id` de confiance).

| Route | Usage |
|---|---|
| `POST /v1/deployments` | écrit la variable de la ressource, déclenche Coolify (202, ou 200 en rejeu idempotent) |
| `GET /v1/deployments/{id}` | état (interroge Coolify tant que le déploiement n'est pas terminé) |
| `POST /v1/deployments/{id}/rollback` | rétablit l'ancienne valeur |

Règles : corps limité à 8 Ko, champs inconnus refusés, un déploiement actif par ressource, limitation de débit par dépôt et par ressource, état d'idempotence conservé 24 h (table `deploy_state` de la base SQLite), journal d'audit sans jeton. Statuts : `en_attente`, `en_cours`, `termine`, `echec`, `annule`, `delai_depasse`, `restaure`.

Chaque déploiement est aussi un **run** de l'historique de l'interface (pipeline `deploiement`, déclencheur `github` + acteur), avec ses traces et un rapport.

Variables : `DEPLOY_LISTEN`, `DEPLOY_RESSOURCES_FILE`, `DEPLOY_STATE_DIR`, `DEPLOY_OIDC_ISSUER`, `DEPLOY_OIDC_JWKS_URL`, `DEPLOY_OIDC_AUDIENCE`, `DEPLOY_OWNER_ID` / `DEPLOY_OWNER_IDS` (obligatoire), `DEPLOY_COOLIFY_ENVS_PATH`, `DEPLOY_RATE_REPO`, `DEPLOY_RATE_RESSOURCE`, `DEPLOY_SANTE_GRACE`, `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN`.

Démarrage : `deployer-web gateway [ressources.yaml]` remplace `deploy-gateway serve` (port 8080). `deployer-web serve` (défaut) sert l'interface et, si `DEPLOY_RESSOURCES_FILE` est défini, le proxy sur son propre port (`DEPLOY_LISTEN`, 8081 par défaut) : l'interface reste derrière le VPN, le proxy est exposé à GitHub.

Sous-commandes : `valider <ressources.yaml>`, `diagnostic <alias> [ressources.yaml]` (lecture seule de Coolify), `valider-sauvegardes`, `sync-sauvegardes`, `diagnostic-sauvegardes`, `valider-crons`, `ecrire-crons` (voir ci-dessous), `sante` (sonde `/healthz` sur `DEPLOY_LISTEN`), `version`.

## Sauvegardes (`/v1/sauvegardes/*` et commandes locales)

- **Domaine** (`domain/src/backups/`) : `plan` (plan résolu, `Plan::check` pour un plan reçu), `jobs` (`jobs.yaml` v2 strict, durées, sources), `compose` (lecture minimale d'un compose : réseaux, alias, ports, environnement, montages), `lien` (`.coolify.yaml`), `resolve` (`analyze` : plan, verrou des ports de passerelle, diagnostics), `generate` (verrou, `serve.json`, contrôle inverse de `BACKUPS.md`), `depot` (port de lecture du dépôt, `MemDepot` pour les tests). Aucun accès disque.
- **Application** (`application/src/backups/`) : ports Databasus, Healthchecks, Zerobyte, lecture des variables Coolify ; `synchronize` (idempotent, simulation par défaut) ; `BackupManager` (une opération à la fois, clé d'idempotence, délai).
- **Adaptateurs** : clients HTTP (`databasus_http`, `healthchecks_http`, `zerobyte_http`), `FsDepot` (lecture du dépôt cloud-infra).
- **Routes** : `POST /v1/sauvegardes/syncs` (corps ≤ 512 Kio, 202/400/403/409/413), `GET /v1/sauvegardes/syncs/{id}`.
- **Commandes** : `valider-sauvegardes <jobs.yaml> --depot <cloud-infra> [--secrets] [--plan f] [--generer]`, `sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--dry-run=false] [--supprimer-orphelins] [--rapport f]`, `diagnostic-sauvegardes [ressources.yaml]`. Les tests de résolution réutilisent le dépôt de test Go (`legacy-go/internal/sauvegardes/testdata`).

## Traefik (`/v1/traefik/*`, binaire `traefik-writer`)

- **Domaine** (`domain::traefik`) : lot de fichiers dynamiques (`Batch`, JSON `fichiers` en base64, 32 fichiers, 64 Kio par fichier, 256 Kio au total, clés privées refusées, certificats PEM contrôlés, références `/traefik/dynamic/…` vérifiées), `TraefikConfig` (`traefik.yaml`, claims épinglés pour les volets fichiers et proxy), `ProxyConfig` (compose du proxy).
- **Application** (`application::traefik`) : `TraefikManager` (synchronisation, restauration, mise à jour du proxy avec retour arrière, verrou global à bail persisté dans `<état>/traefik.lock`, reprise des services `traefik-sync-*` orphelins au démarrage), port `TraefikCoolify` (adaptateur `HttpCoolifyDeployer`, double en mémoire `FakeTraefikCoolify` qui exécute le vrai `FsWriter`).
- **Routes** : `POST /v1/traefik/syncs`, `GET /v1/traefik/syncs/{id}`, `POST /v1/traefik/restaurations`, `GET /v1/traefik/etat`, `POST /v1/traefik/proxy`, `GET /v1/traefik/proxy/{id}` (corps ≤ 512 Kio, 202/400/403/409/413/429).
- **Configuration** : `DEPLOY_TRAEFIK_FILE` (traefik.yaml) et `DEPLOY_TRAEFIK_COOLIFY` (équipe Coolify, avec `COOLIFY_<NOM>_URL` / `_TOKEN`) ; sans elles les routes ne sont pas montées.
- **Binaire `traefik-writer`** (crate `traefik-writer`, remplace `legacy-go/cmd/traefik-writer`) : exécuté dans le service Coolify éphémère ; `appliquer`, `restaurer <id>`, `lister`, `version`, variables `CIBLE`, `HISTORIQUE`, `HISTORIQUE_MAX`, `FICHIERS_B64` ; dernière ligne de stdout = résultat JSON.

## Crons (`/v1/crons/*` et commandes locales)

- **Domaine** (`domain::crons`) : `crons.yaml` strict (`CronsFile`), validation (`validate`, expression cinq champs, durées `1h30m`/`2j`, fuseaux IANA, chemins properties/dotenv/yaml), `Plan` avec empreinte sha256 (JSON canonique identique à celui du Go) et `Plan::check` (revalidation complète côté gateway), `targets` (valeurs à écrire par destination), éditeur de fichiers (`apply_writes` : properties, dotenv, yaml ; édition minimale, idempotente). Les sorties de l'éditeur sont comparées aux fichiers `legacy-go/internal/editeur/testdata/*.golden` du Go.
- **Application** (`application::crons`) : `synchronize` (upsert par slug, reprise par UUID, pause, purge bornée par les deux tags de propriété, gardes plan vide / plus de la moitié) et `CronsManager` (une synchronisation par ressource, 20 opérations gardées en mémoire, URL de ping réservées au dépôt qui a lancé la demande).
- **Adaptateurs** : `adapters::crons_fs` (confinement sous la racine du dépôt, liens symboliques compris, écriture conservant les droits).
- **Routes** : `POST /v1/crons/syncs` (corps ≤ 64 Kio, simulation par défaut, 202/400/403/409/413/429), `GET /v1/crons/syncs/{id}` ; montées dès qu'une ressource a un bloc `crons` et que `sauvegardes` fournit les URL Healthchecks ; clé `HC_API_KEY_<NAMESPACE>` dans l'environnement de la gateway.
- **Commandes** : `valider-crons <crons.yaml> [--racine d] [--ressource a] [--maximum n] [--plan f]`, `ecrire-crons <crons.yaml> --reponse r.json [--racine d] [--sortie f]` (n'affiche jamais les valeurs écrites).

## Stockage SQLite

Runs, traces, rapports **et** état d'idempotence du proxy de déploiement sont dans une seule base SQLite (`DEPLOYER_DB_PATH`, défaut `$DEPLOYER_DATA_DIR/deployer.db`, soit `/data/deployer.db` dans l'image). Adaptateurs : `SqliteRunStore` (port `RunStore`) et `SqliteDeployStateStore` (port `DeployStateStore`) sur une `SqliteDb` (rusqlite `bundled`, une connexion protégée par un verrou, appels asynchrones via `spawn_blocking`). `MemRunStore` reste pour les tests.

- **Pragmas** : WAL, `foreign_keys=ON`, `busy_timeout=10s`, `synchronous=NORMAL`.
- **Modèle** : `runs` (id, pipeline, déclencheur, statut, `started_at`, `finished_at`, rapport JSON), `run_events` (une ligne par trace, `ON DELETE CASCADE`), `deploy_state` (une ligne : le document JSON d'idempotence), `imports` (sources JSON déjà importées), `schema_migrations`. Dates en RFC 3339 UTC à 9 décimales (l'ordre du texte est l'ordre chronologique). Index sur `started_at` et sur `(pipeline, started_at)`.
- **Migrations** : fichiers `adapters/migrations/NNNN_nom.sql` embarqués par `include_str!`, appliqués au démarrage dans l'ordre, dans une transaction `EXCLUSIVE` qui relit la version (deux processus qui migrent en même temps : le second attend puis constate que tout est fait), version inscrite dans `schema_migrations`. Une base plus récente que l'application est refusée. Pour changer le schéma : ajouter le fichier suivant et l'entrée de `MIGRATIONS`, jamais modifier une migration publiée.
- **Rétention** : `DEPLOYER_RETENTION_DAYS` (défaut 90) pour les runs, purge au démarrage puis chaque jour ; l'état des déploiements est gardé 24 h.
- **Importation** : au premier démarrage, `runs/*.json` et `etat.json` des anciens dossiers (`DEPLOYER_DATA_DIR`, `DEPLOYER_DATA_DIR/deploy`, `DEPLOY_STATE_DIR`) sont importés une fois (table `imports`) ; les fichiers ne sont ni modifiés ni supprimés, un run déjà en base n'est pas écrasé. En mode `gateway` seul, la base est `DEPLOYER_DB_PATH` ou `DEPLOY_STATE_DIR/deployer.db` ; sans l'un ni l'autre, tout reste en mémoire.
- **Sauvegarde** : copie cohérente avec `sqlite3 deployer.db ".backup /data/sauvegarde/deployer.db"` (ou `VACUUM INTO`, aussi exposé par `SqliteDb::backup_to`) **avant** la sauvegarde de fichiers du volume ; copier le seul fichier `deployer.db` pendant que le service écrit n'est pas fiable (WAL). Voir [SQLITE-CLOUD-INFRA.md](SQLITE-CLOUD-INFRA.md).

### Base partagée entre deux processus

L'interface (`DEPLOYER_MODE=ui`) et le proxy (`gateway`) ouvrent **le même fichier** `deployer.db` (même hôte, même dossier `/app-data/deployer` monté en lecture-écriture dans les deux conteneurs ; jamais `:ro`, jamais un système de fichiers réseau : le WAL a besoin de `-shm`).

| Sujet | Mécanisme |
|---|---|
| Accès concurrent | WAL (lecture pendant écriture), `busy_timeout` 10 s, écritures en transactions courtes `IMMEDIATE`, migrations en `EXCLUSIVE` avec relecture de la version ; une base plus récente que le binaire est refusée (« mettre l'application à jour ») |
| Propriétaire | colonne `instance` (`ui`, `gateway`, `all` ou `DEPLOYER_INSTANCE`) sur `runs` et `operations` |
| Signe de vie | tâche de fond toutes les 20 s : `updated_at` des lignes « en cours » du processus (`touch_alive`) ; `RunService` enregistre aussi le run dès son démarrage |
| Interruption | une ligne « en cours » sans signe de vie depuis plus de 2 min est **présentée** interrompue (`echec`, trace « reprise ») par les lecteurs, sans être réécrite |
| Reprise au démarrage | un processus ne fait échouer que **ses** lignes (`recover_own` pour les runs ; les gestionnaires Traefik, crons et sauvegardes ignorent les opérations d'une autre instance via `is_foreign`) |
| Vues de l'interface | en mode `ui`, `/api/runs`, `/api/traefik` et `/api/crons` lisent la base (`OperationStore::load_view`) ; `all` garde les gestionnaires en mémoire, seuls dans leur processus |
| Verrous « une opération à la fois » | par ressource de déploiement, Traefik et crons : un seul processus (le proxy) les exécute, le verrou en mémoire (et `traefik.lock` sur disque) suffit. **Sauvegardes** : l'interface et le proxy peuvent lancer une synchronisation chacun ; verrou inter-processus à bail dans la table `locks` (`LOCK_BACKUPS`, transaction `IMMEDIATE`, bail = délai de la synchronisation + 2 min, repris s'il expire), refus « une synchronisation est déjà en cours (… tenu par « gateway ») » |
| Purge | les deux processus purgent (idempotent) ; la rétention est celle de chacun |

Limites connues : l'état d'idempotence des déploiements (`deploy_state`, une ligne) n'est écrit que par le proxy ; ne pas lancer deux proxies sur le même dossier (limitation de débit et verrous par ressource sont en mémoire). Tests : `adapters/tests/sqlite_multiprocess.rs` (deux connexions sur un fichier : migration concurrente, lecture pendant écriture, opération et run visibles de l'autre côté, interruption détectée sans réécriture, reprise limitée à ses lignes, verrous), `web/tests/api_shared.rs` (l'API de l'interface montre ce que le proxy a écrit).

## Modèle de traces

`Run { id, pipeline, trigger{kind, actor}, status, started_at, finished_at, events[{at, level, step, message}], report{summary, steps[], findings[]} }`.
Un run en cours est lisible en direct (l'interface l'interroge toutes les secondes) puis persisté en `<DEPLOYER_DATA_DIR>/runs/<id>.json`.
Statut `failed` si l'exécution échoue ou si le rapport contient une erreur.

## Sécurité

- Accès via le VPN Headscale (domaine `private-app`), puis OIDC Keycloak : `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `OIDC_REDIRECT_URL`.
- Rôles par groupes (revendication `groups`) : `DEPLOYER_VIEWER_GROUPS`, `DEPLOYER_OPERATOR_GROUPS` (défauts `deployer-viewers`, `deployer-admins`).
- Jeton d'identité vérifié : RS256 seul, JWKS, `iss`, `aud`, `exp`, `nonce`. Cookie de session opaque, `HttpOnly`, `SameSite=Lax`, `Secure` en HTTPS ; état de connexion à usage unique.
- Le dépôt cloud-infra est monté en lecture seule (`CLOUD_INFRA_DIR`) ; l'API Coolify n'est appelée qu'en GET.
- `DEPLOYER_AUTH_DEV=1` désactive l'authentification : développement local uniquement.
- En ce mode seulement, Swagger UI est servi sur `/api/docs` (spécification : `/api/openapi.json`, écrite à la main dans `rust/web/src/openapi.json`) ; ces routes n'existent pas avec OIDC. Ouvrir `/auth/login` d'abord pour obtenir la session ; l'interface charge Swagger UI depuis unpkg.

## Modes de démarrage (`DEPLOYER_MODE`)

| Mode | Sert | Écoute | Exige | N'exige pas |
|---|---|---|---|---|
| `ui` | interface, `/api/*`, `/auth/*`, Swagger (en dev) | `DEPLOYER_LISTEN` (8080) | `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_REDIRECT_URL` (ou `DEPLOYER_AUTH_DEV=1`) | `DEPLOY_OWNER_IDS`, jetons de déploiement, `ressources.yaml` |
| `gateway` | proxy `/v1/*` seul (déploiements, `/v1/crons`, `/v1/traefik`, `/v1/sauvegardes`) | `DEPLOY_LISTEN` (8081) | `DEPLOY_RESSOURCES_FILE`, `DEPLOY_OWNER_IDS`, `COOLIFY_<NOM>_URL` / `_TOKEN` | tout ce qui est Keycloak ; pas de dépôt cloud-infra |
| `all` (défaut) | les deux : interface sur 8080, proxy sur 8081 si `DEPLOY_RESSOURCES_FILE` est défini | les deux | selon ce qui est activé | |

Une valeur inconnue est refusée au démarrage (code 2). La sonde `deployer-web sante` (HEALTHCHECK de l'image) vise le port du mode.
Les deux processus (`ui` et `gateway`, deux stacks sur le serveur project) partagent **la même base** (`/app-data/deployer`, voir « Base partagée
entre deux processus » ci-dessous) : l'interface voit les déploiements du proxy et les opérations Traefik, crons et sauvegardes qu'il crée.
Tests : `web/tests/modes.rs` (vrai binaire, y compris deux processus qui démarrent ensemble sur le même dossier).

## Lecture du dépôt : synchronisation à la demande (sans sidecar)

Arbitrage : le service lit un clone de cloud-infra, qu'il tient lui-même à jour. Un sidecar `git-sync` interrogeait le dépôt toutes les 2 minutes (bruit, jeton en plus, aucun
webhook entrant en v4). La synchronisation est donc un port (`RepoSync`) appelé à la demande : `DepotService::sync_now()` est le point d'entrée unique, réutilisable par le bouton,
le webhook, le minuteur et l'endpoint de tâches. L'adaptateur `GitCloneSync` (`adapters/src/git_clone_sync.rs`) fait un `git fetch --depth 1` en lecture seule dans un dépôt nu, extrait la
révision dans `worktrees/<sha>` et bascule le lien relatif `current` par `rename` (atomique) ; au plus une synchronisation à la fois, deux worktrees conservés. Déclencheurs : démarrage,
bouton, `POST /api/depot/webhook` (signature HMAC-SHA256 de GitHub, 202 immédiat, seule route sans session), minuteur de secours lent (15 min). Le jeton part dans un en-tête via
l'environnement du processus git et est masqué dans toute erreur. L'ancien relais HTTP (`DEPLOY_GITSYNC_URL`) reste accepté tant que la synchronisation intégrée n'est pas configurée.
Variables : `docs/rust/BASCULE.md`.

## Configuration

Synchronisation Traefik (mêmes variables que le Go, `build_traefik` dans `rust/web/src/gateway_config.rs`) :

| Variable | Rôle | Défaut / obligation |
|---|---|---|
| `DEPLOY_TRAEFIK_FILE` | **chemin** du fichier `traefik.yaml` (projet et environnement Coolify, image du writer, cibles, dépôts et workflows autorisés, historique) ; sa présence **active** `/v1/traefik` | absent = volet désactivé (`/api/traefik` : `actif:false`) ; fichier illisible ou invalide = refus de démarrer. Prod : `/config/traefik.yaml` (monté depuis `src/project/deploy-gateway/config/traefik.yaml`) |
| `DEPLOY_TRAEFIK_COOLIFY` | nom de la paire `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN` (jeton de l'équipe qui voit les deux serveurs) | obligatoire dès que `DEPLOY_TRAEFIK_FILE` est défini ; prod : `INFRA` |

`DEPLOYER_MODE`, `CLOUD_INFRA_DIR`, `DEPLOYER_DATA_DIR`, `DEPLOYER_DB_PATH`, `DEPLOYER_RETENTION_DAYS`, `DEPLOYER_WEB_DIST`, `DEPLOYER_LISTEN`, `COOLIFY_<EQUIPE>_URL` / `COOLIFY_<EQUIPE>_TOKEN` (équipes nommées dans les `.coolify.yaml`).

## Feuille de route

1. (fait) Lecture du dépôt, cohérence, traces, interface, diagrammes, OIDC.
2. (fait) Proxy de déploiement GitHub (OIDC GitHub Actions, `ressources.yaml`) : port `CoolifyDeployer`, runs `deploiement`. Les blocs `sauvegardes` et `crons` de `ressources.yaml` sont interprétés aux étapes 3 et 5.
3. (fait) Synchronisations sauvegardes (Databasus, Zerobyte, Healthchecks) et commandes associées.
4. (fait) Stockage SQLite.
5. (fait) Traefik (synchronisation, restauration, mise à jour du proxy, `traefik-writer`), crons (validation, synchronisation Healthchecks, éditeur de fichiers). Reste : interface web pour Traefik et les crons.
6. Suppression de `legacy-go/`, regroupement des actions dans `actions/`.

## Développer en local

Dans le devcontainer, `DEPLOYER_AUTH_DEV=1` est déjà défini et le dépôt voisin `../cloud-infra` est monté en lecture seule sur `/cloud-infra` (il doit exister à côté de ce dépôt, sinon le conteneur ne démarre pas).

- API : `cargo run -p deployer-web` depuis `rust/` (écoute sur le port 8080).
- Front : `npm run dev` dans `web/` (port 5173, proxy vers l'API) ; `npm run build` produit `web/dist`, servi par l'API.
- Swagger : <http://localhost:8080/api/docs> (mode développement uniquement).
