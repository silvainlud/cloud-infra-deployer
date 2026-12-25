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

Sous-commandes : `valider <ressources.yaml>`, `diagnostic <alias> [ressources.yaml]` (lecture seule de Coolify), `valider-sauvegardes`, `sync-sauvegardes`, `diagnostic-sauvegardes` (voir ci-dessous), `sante` (sonde `/healthz` sur `DEPLOY_LISTEN`), `version`.

## Sauvegardes (`/v1/sauvegardes/*` et commandes locales)

- **Domaine** (`domain/src/backups/`) : `plan` (plan résolu, `Plan::check` pour un plan reçu), `jobs` (`jobs.yaml` v2 strict, durées, sources), `compose` (lecture minimale d'un compose : réseaux, alias, ports, environnement, montages), `lien` (`.coolify.yaml`), `resolve` (`analyze` : plan, verrou des ports de passerelle, diagnostics), `generate` (verrou, `serve.json`, contrôle inverse de `BACKUPS.md`), `depot` (port de lecture du dépôt, `MemDepot` pour les tests). Aucun accès disque.
- **Application** (`application/src/backups/`) : ports Databasus, Healthchecks, Zerobyte, lecture des variables Coolify ; `synchronize` (idempotent, simulation par défaut) ; `BackupManager` (une opération à la fois, clé d'idempotence, délai).
- **Adaptateurs** : clients HTTP (`databasus_http`, `healthchecks_http`, `zerobyte_http`), `FsDepot` (lecture du dépôt cloud-infra).
- **Routes** : `POST /v1/sauvegardes/syncs` (corps ≤ 512 Kio, 202/400/403/409/413), `GET /v1/sauvegardes/syncs/{id}`.
- **Commandes** : `valider-sauvegardes <jobs.yaml> --depot <cloud-infra> [--secrets] [--plan f] [--generer]`, `sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--dry-run=false] [--supprimer-orphelins] [--rapport f]`, `diagnostic-sauvegardes [ressources.yaml]`. Les tests de résolution réutilisent le dépôt de test Go (`internal/sauvegardes/testdata`).

## Stockage SQLite

Runs, traces, rapports **et** état d'idempotence du proxy de déploiement sont dans une seule base SQLite (`DEPLOYER_DB_PATH`, défaut `$DEPLOYER_DATA_DIR/deployer.db`, soit `/data/deployer.db` dans l'image). Adaptateurs : `SqliteRunStore` (port `RunStore`) et `SqliteDeployStateStore` (port `DeployStateStore`) sur une `SqliteDb` (rusqlite `bundled`, une connexion protégée par un verrou, appels asynchrones via `spawn_blocking`). `MemRunStore` reste pour les tests.

- **Pragmas** : WAL, `foreign_keys=ON`, `busy_timeout=5s`, `synchronous=NORMAL`.
- **Modèle** : `runs` (id, pipeline, déclencheur, statut, `started_at`, `finished_at`, rapport JSON), `run_events` (une ligne par trace, `ON DELETE CASCADE`), `deploy_state` (une ligne : le document JSON d'idempotence), `imports` (sources JSON déjà importées), `schema_migrations`. Dates en RFC 3339 UTC à 9 décimales (l'ordre du texte est l'ordre chronologique). Index sur `started_at` et sur `(pipeline, started_at)`.
- **Migrations** : fichiers `adapters/migrations/NNNN_nom.sql` embarqués par `include_str!`, appliqués au démarrage dans l'ordre, chacun dans une transaction, version inscrite dans `schema_migrations`. Une base plus récente que l'application est refusée. Pour changer le schéma : ajouter le fichier suivant et l'entrée de `MIGRATIONS`, jamais modifier une migration publiée.
- **Rétention** : `DEPLOYER_RETENTION_DAYS` (défaut 90) pour les runs, purge au démarrage puis chaque jour ; l'état des déploiements est gardé 24 h.
- **Importation** : au premier démarrage, `runs/*.json` et `etat.json` des anciens dossiers (`DEPLOYER_DATA_DIR`, `DEPLOYER_DATA_DIR/deploy`, `DEPLOY_STATE_DIR`) sont importés une fois (table `imports`) ; les fichiers ne sont ni modifiés ni supprimés, un run déjà en base n'est pas écrasé. En mode `gateway` seul, la base est `DEPLOYER_DB_PATH` ou `DEPLOY_STATE_DIR/deployer.db` ; sans l'un ni l'autre, tout reste en mémoire.
- **Sauvegarde** : copie cohérente avec `sqlite3 deployer.db ".backup /data/sauvegarde/deployer.db"` (ou `VACUUM INTO`, aussi exposé par `SqliteDb::backup_to`) **avant** la sauvegarde de fichiers du volume ; copier le seul fichier `deployer.db` pendant que le service écrit n'est pas fiable (WAL). Voir [SQLITE-CLOUD-INFRA.md](SQLITE-CLOUD-INFRA.md).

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

## Configuration

`CLOUD_INFRA_DIR`, `DEPLOYER_DATA_DIR`, `DEPLOYER_DB_PATH`, `DEPLOYER_RETENTION_DAYS`, `DEPLOYER_WEB_DIST`, `DEPLOYER_LISTEN`, `COOLIFY_<EQUIPE>_URL` / `COOLIFY_<EQUIPE>_TOKEN` (équipes nommées dans les `.coolify.yaml`).

## Feuille de route

1. (fait) Lecture du dépôt, cohérence, traces, interface, diagrammes, OIDC.
2. (fait) Proxy de déploiement GitHub (OIDC GitHub Actions, `ressources.yaml`) : port `CoolifyDeployer`, runs `deploiement`. Pas encore repris : les blocs `sauvegardes` et `crons` de `ressources.yaml` sont acceptés mais non interprétés (étapes 3 et 4).
3. (fait) Synchronisations sauvegardes (Databasus, Zerobyte, Healthchecks) et commandes associées.
4. (fait) Stockage SQLite.
5. Traefik, crons.
6. Suppression de `legacy-go/`, regroupement des actions dans `actions/`.

## Développer en local

Dans le devcontainer, `DEPLOYER_AUTH_DEV=1` est déjà défini et le dépôt voisin `../cloud-infra` est monté en lecture seule sur `/cloud-infra` (il doit exister à côté de ce dépôt, sinon le conteneur ne démarre pas).

- API : `cargo run -p deployer-web` depuis `rust/` (écoute sur le port 8080).
- Front : `npm run dev` dans `web/` (port 5173, proxy vers l'API) ; `npm run build` produit `web/dist`, servi par l'API.
- Swagger : <http://localhost:8080/api/docs> (mode développement uniquement).
