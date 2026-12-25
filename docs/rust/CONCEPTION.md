# Deployer en Rust : conception

## Architecture hexagonale

```
web (adaptateur entrant : axum, sessions, OIDC)  ─┐
adapters (sortants : disque, Coolify, stockage)  ─┼─▶ application (ports + cas d'usage) ─▶ domain (règles pures)
```

| Crate | Rôle | Dépend de |
|---|---|---|
| `domain` | catalogue des stacks, modèle `reseau.yaml`, runs/traces/rapports, constats, rôles, `check_consistency` (pure) | rien |
| `application` | ports `InfraRepo`, `CoolifyReader`, `RunStore`, `Clock` ; `RunService`, `QueryService`, trait `Pipeline` | domain |
| `adapters` | `FsInfraRepo` (lecture seule), `HttpCoolify` (GET), `FsRunStore`, `OidcClient` | domain, application |
| `web` | routes JSON, sessions, fichiers statiques, composition root (`main.rs`) | tout |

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

`CLOUD_INFRA_DIR`, `DEPLOYER_DATA_DIR`, `DEPLOYER_WEB_DIST`, `DEPLOYER_LISTEN`, `COOLIFY_<EQUIPE>_URL` / `COOLIFY_<EQUIPE>_TOKEN` (équipes nommées dans les `.coolify.yaml`).

## Feuille de route

1. (fait) Lecture du dépôt, cohérence, traces, interface, diagrammes, OIDC.
2. Proxy de déploiement GitHub (OIDC GitHub Actions, `ressources.yaml`) : port `CoolifyDeployer`, pipeline `deploiement`.
3. Synchronisations sauvegardes (Databasus, Zerobyte, Healthchecks), Traefik, crons.
4. Suppression de `legacy-go/`, regroupement des actions dans `actions/`.

## Développer en local

Dans le devcontainer, `DEPLOYER_AUTH_DEV=1` est déjà défini et le dépôt voisin `../cloud-infra` est monté en lecture seule sur `/cloud-infra` (il doit exister à côté de ce dépôt, sinon le conteneur ne démarre pas).

- API : `cargo run -p deployer-web` depuis `rust/` (écoute sur le port 8080).
- Front : `npm run dev` dans `web/` (port 5173, proxy vers l'API) ; `npm run build` produit `web/dist`, servi par l'API.
- Swagger : <http://localhost:8080/api/docs> (mode développement uniquement).
