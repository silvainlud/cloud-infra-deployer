# Bascule du deploy-gateway Go vers l'image Rust

Checklist ordonnée et **réversible**. Principe : l'image Rust est publiée à côté de l'image Go (`ghcr.io/silvainlud/cloud-infra-deployer-rs`,
`…/traefik-writer-rs`, mêmes tags `vX.Y.Z` et `X.Y.Z`) et **n'est jamais redéployée automatiquement** : le job `redeployer` de `release.yml`
ne touche que l'image Go. La production reste sur Go tant que chaque étape ci-dessous n'est pas validée. Ce document ne modifie pas le dépôt
cloud-infra : les textes marqués « à reporter » y sont à copier.

## 0. Prérequis (à faire une fois, sans effet sur la production)

1. **Keycloak** : client OIDC `deployer` (confidentiel, flux « authorization code »), URI de redirection `https://<domaine-ui>/auth/callback`,
   mapper « Group Membership » (claim `groups`, chemin complet désactivé) ; groupes `deployer-viewers` (lecture) et `deployer-admins`
   (opérateur : lancer une pipeline, synchroniser les sauvegardes). Le secret du client va dans Coolify (`OIDC_CLIENT_SECRET`).
2. **Domaine de l'interface** (derrière le VPN) : `<domaine-ui>`, ex. `deployer.project.silvain.eu`, routé avec le middleware `private-app`.
   Règle de cloud-infra : l'ajouter à `commun/headscale/ips-tailnet.yaml` (domaines de project), puis `make dns` (enregistrement DNS
   Headscale ; `make dns-check` le vérifie). Vérifier le tag Headscale / l'ACL des utilisateurs autorisés à l'atteindre.
3. **Domaine du proxy** `/v1/*` (public, appelé par GitHub) : pour l'essai, un domaine distinct de celui de production
   (ex. `deploy-rs.project.silvain.eu`, DNS public vers project) ; la bascule finale réutilisera `deploy.project.silvain.eu`.
4. **Images** : la première release qui contient `publier-rs` publie `cloud-infra-deployer-rs:vX.Y.Z` (privée ; le jeton `read:packages` déjà
   enregistré dans Coolify convient). Vérifier dans l'onglet *Packages* du dépôt avant de continuer.
5. **Sauvegarde du volume** : appliquer le texte de `docs/rust/SQLITE-CLOUD-INFRA.md` (ligne `BACKUPS.md` + job `files-deploy-gateway`)
   **avant** le premier démarrage en production.

## 1. Stack d'essai `project/deploy-gateway-rs` (en parallèle de la production)

À reporter dans cloud-infra, nouveau dossier `src/project/deploy-gateway-rs/` (la stack Go `deploy-gateway` reste intacte).
`config/ressources.yaml` et `config/traefik.yaml` sont **les mêmes fichiers** que ceux de la stack Go (format inchangé) : copie, ou lien
si Coolify le permet. Pas de routeur Traefik dans le compose : les deux domaines se saisissent dans Coolify (voir `endpoint.md`).

```yaml
services:
  deploy-gateway-rs:
    container_name: deploy-gateway-rs
    image: ghcr.io/silvainlud/cloud-infra-deployer-rs:${TAG_VERSION_DEPLOY_GATEWAY_RS:-v1.0.0}   # tag exact, jamais latest
    restart: unless-stopped
    extra_hosts:
      - "host.docker.internal:host-gateway"
      - "databasus.data2.silvain.eu:${DATA2_TAILNET_IP:-100.64.0.23}"
      - "ping.healthcheck.data2.silvain.eu:${DATA2_TAILNET_IP:-100.64.0.23}"
      - "zerobyte.data2.silvain.eu:${DATA2_TAILNET_IP:-100.64.0.23}"
    env_file:
      - stack.env
    environment:
      # secrets (variables Coolify, jamais dans Git) : mêmes noms que la stack Go + ceux de l'interface
      COOLIFY_PROJECT_TOKEN: ${COOLIFY_PROJECT_TOKEN:?}
      COOLIFY_INFRA_TOKEN: ${COOLIFY_INFRA_TOKEN:?}
      OIDC_CLIENT_SECRET: ${OIDC_CLIENT_SECRET:?}
      DATABASUS_EMAIL: ${DATABASUS_EMAIL:-}
      DATABASUS_PASSWORD: ${DATABASUS_PASSWORD:-}
      S3_S3_SWISS_BACKUP_ACCESS_KEY: ${S3_S3_SWISS_BACKUP_ACCESS_KEY:-}
      S3_S3_SWISS_BACKUP_SECRET_KEY: ${S3_S3_SWISS_BACKUP_SECRET_KEY:-}
      ZEROBYTE_API_KEY: ${ZEROBYTE_API_KEY:-}
      RESTIC_S3_SWISS_BACKUP_PASSWORD: ${RESTIC_S3_SWISS_BACKUP_PASSWORD:-}
      ZEROBYTE_CREER_PLANNINGS: ${ZEROBYTE_CREER_PLANNINGS:-false}
      ZEROBYTE_RETIRER_ANCIENS: ${ZEROBYTE_RETIRER_ANCIENS:-false}
      ZEROBYTE_ADOPTER_DEPOT_EXISTANT: ${ZEROBYTE_ADOPTER_DEPOT_EXISTANT:-false}
      HC_API_KEY_SILVAIN_EU_CLOUD_PROVIDER: ${HC_API_KEY_SILVAIN_EU_CLOUD_PROVIDER:-}
      HC_API_KEY_MULTIMEDIA: ${HC_API_KEY_MULTIMEDIA:-}
      HC_API_KEY_RIFTBOUND: ${HC_API_KEY_RIFTBOUND:-}
    volumes:
      - ./config/ressources.yaml:/config/ressources.yaml:ro
      - ./config/traefik.yaml:/config/traefik.yaml:ro
      # dépôt cloud-infra lu par l'interface (diagramme, sauvegardes : src/data2/backups/jobs.yaml) ; chemin relatif au dossier de la
      # stack (src/project/deploy-gateway-rs → racine du dépôt), « Preserve Repository » activé : À CONFIRMER au premier déploiement
      - ../../..:/cloud-infra:ro
      # base SQLite : bind mount (un volume nommé n'est pas atteignable par Zerobyte), propriétaire uid 10001
      - /app-data/deploy-gateway-rs/data:/data
    user: "10001:10001"
    read_only: true
    tmpfs:
      - /tmp
    healthcheck:
      test: ["CMD", "/usr/local/bin/deployer-web", "sante"]   # sonde /healthz de DEPLOY_LISTEN (le proxy)
      interval: 30s
      timeout: 5s
      retries: 3
      start_period: 15s
    labels:
      dev.dozzle.name: "Deploy gateway (Rust)"
      dev.dozzle.group: "deploy-gateway"
      dev.dozzle.icon: "github"
```

`stack.env` (valeurs non secrètes ; **noms seulement** à saisir pour les secrets, voir plus haut) :

```
# proxy /v1/* (port 8081) ; l'interface écoute sur 8080 (DEPLOYER_LISTEN, défaut)
DEPLOY_LISTEN=0.0.0.0:8081
DEPLOY_RESSOURCES_FILE=/config/ressources.yaml
DEPLOY_TRAEFIK_FILE=/config/traefik.yaml
DEPLOY_TRAEFIK_COOLIFY=INFRA
DEPLOY_OIDC_ISSUER=https://token.actions.githubusercontent.com
DEPLOY_OIDC_AUDIENCE=deploy-gateway
DEPLOY_OWNER_IDS=37145433,362718870
COOLIFY_PROJECT_URL=http://host.docker.internal:8000
COOLIFY_INFRA_URL=http://host.docker.internal:8000
# interface (derrière Keycloak)
OIDC_ISSUER=https://<keycloak>/realms/<realm>
OIDC_CLIENT_ID=deployer
OIDC_REDIRECT_URL=https://<domaine-ui>/auth/callback
OIDC_GROUPS_CLAIM=groups
DEPLOYER_VIEWER_GROUPS=deployer-viewers
DEPLOYER_OPERATOR_GROUPS=deployer-admins
# données
DEPLOYER_DATA_DIR=/data
DEPLOYER_DB_PATH=/data/deployer.db
DEPLOYER_RETENTION_DAYS=90
CLOUD_INFRA_DIR=/cloud-infra
```

Sans `DEPLOY_STATE_DIR` : l'état d'idempotence et les anciens runs vivent dans SQLite. Pour reprendre l'historique de la stack Go, copier
(pas déplacer) son dossier d'état dans `/app-data/deploy-gateway-rs/data/` avant le premier démarrage (import unique, voir SQLITE-CLOUD-INFRA.md).
`DEPLOYER_AUTH_DEV` ne doit **jamais** être défini ici (aucune authentification).

**Domaines à saisir dans Coolify** (`endpoint.md` de la stack) :

| Service | Domaine (avec port interne) | Accès |
|---|---|---|
| deploy-gateway-rs | `https://deploy-rs.project.silvain.eu:8081` | public (GitHub) : `/v1/*` et `/healthz` seulement |
| deploy-gateway-rs | `https://<domaine-ui>:8080` | middleware `private-app` (VPN) : interface, `/api/*`, `/auth/*` |

Le domaine de l'interface doit porter le middleware `private-app` : le proxy public n'expose jamais `/api` ni `/auth`.
Ligne `BACKUPS.md` : voir `SQLITE-CLOUD-INFRA.md` §2 (dossier `/app-data/deploy-gateway-rs/data` à la place de `/app-data/deploy-gateway/data`).

## 2. Plan de validation en réel (production Go inchangée)

Chaque case est cochée avec une preuve (lien du run, extrait de journal sans secret). Arrêt à la première anomalie.

- [ ] `GET https://deploy-rs.project.silvain.eu/healthz` → 200 et `version` attendue ; le conteneur est `healthy` dans Coolify.
- [ ] Connexion à l'interface par Keycloak : un membre de `deployer-admins` est opérateur, de `deployer-viewers` lecteur, un autre compte → 403.
- [ ] **Diagnostic** : `deployer-web diagnostic <alias>` et `diagnostic-sauvegardes` (dans le conteneur) : variables Coolify lues, références
  `{{team.X}}` résolues, aucune valeur affichée.
- [ ] **Déploiement de test** : `actions/deployer` avec `url_proxy: https://deploy-rs.project.silvain.eu` sur **une ressource sans risque**
  (environnement de test / ressource jetable), avec rollback activé ; vérifier le Deployment GitHub, l'idempotence (même `cle_idempotence`
  → même résultat) et la trace dans l'interface (onglet Exécutions).
- [ ] **Sauvegardes** : onglet Sauvegardes (état Databasus, Zerobyte, Healthchecks), puis *simulation* de synchronisation ; comparer le
  rapport avec celui de l'action `actions/sauvegardes` côté Go (mêmes éléments `cree`/`inchange`/`orphelin`). Appliquer seulement si la
  simulation est identique.
- [ ] **Traefik** : `GET /v1/traefik` (lecture) via `actions/traefik` en simulation ; onglet Traefik de l'interface ; aucune écriture.
- [ ] **Crons** : `actions/crons` en validation (pull request) puis une synchronisation sur un dépôt de test ; onglet Crons.
- [ ] Redémarrage du conteneur : l'historique est conservé, une opération en cours devient « échec (interrompue par un redémarrage) ».
- [ ] La sauvegarde du dossier `/data` apparaît dans Healthchecks (job `files-deploy-gateway`).

## 3. Bascule

1. Fenêtre calme (aucun déploiement GitHub en cours). Noter le tag Go en production (variable Coolify `TAG_VERSION_DEPLOY_GATEWAY`).
2. Retirer le domaine `deploy.project.silvain.eu` de la stack Go **et** l'ajouter à la stack Rust (`https://deploy.project.silvain.eu:8081`).
   Les actions des dépôts appelants (`url_proxy` par défaut) n'ont rien à changer.
3. Surveiller 24 h : déploiements réels, `/healthz`, journaux (`docker logs deploy-gateway-rs`), sauvegarde du volume.
4. Le workflow `release.yml` redéploie encore la ressource `deploy-gateway` (Go). Quand la stack Rust devient la production, **changer la
   ressource ciblée par `redeployer` et l'image publiée** dans une release dédiée (jamais en même temps que la bascule).

## 4. Retour arrière (à tout moment avant l'étape 5)

Critères : `/healthz` en échec plus de 5 min, un déploiement de production qui échoue pour une cause propre au proxy, une divergence du
rapport de sauvegardes avec le Go, une fuite de secret dans un journal ou une réponse, une corruption de la base SQLite.

1. Domaine `deploy.project.silvain.eu` : le retirer de la stack Rust et le remettre sur la stack Go (restée intacte, tag épinglé).
2. Si l'image Go elle-même est en cause : repasser `TAG_VERSION_DEPLOY_GATEWAY` à l'ancien tag noté en 3.1 et redéployer.
3. Arrêter la stack Rust (ne pas supprimer `/app-data/deploy-gateway-rs/data` : analyse). Les déploiements en vol côté Rust sont terminés
   par Coolify ; relire leur état dans Coolify.

## 5. Étape finale : supprimer `legacy-go/`

À faire seulement après plusieurs jours en production sur Rust sans retour arrière :

1. `release.yml` : supprimer `IMAGE`/`IMAGE_WRITER` Go, la construction depuis `legacy-go/`, les étapes `go vet`/`go test`, et faire du job Rust
   (`publier-rs`) la publication principale ; adapter `redeployer` à l'image Rust. `ci.yml` : supprimer le job `go` et les builds `legacy-go/`.
2. `actions/crons` et `actions/sauvegardes` : remplacer `go run ./cmd/deploy-gateway …` par le binaire Rust (`deployer-web valider-crons`,
   `ecrire-crons`, `valider-sauvegardes`), et retirer `setup-go`.
3. Rust : déplacer les fixtures encore lues dans `legacy-go/internal/*/testdata` (sauvegardes, traefik, éditeur `.golden`) vers `rust/**/testdata`.
4. Makefile (`legacy-test`, `dev`, `run`), `.devcontainer` (image Go, `go mod download`), README et `docs/rust/PARITE.md` : retirer les mentions Go.
5. `git rm -r legacy-go/` en un commit, après avoir créé un tag `legacy-go-final` pour pouvoir le retrouver.
6. Retirer la stack Go `src/project/deploy-gateway` de cloud-infra (et renommer `deploy-gateway-rs` si souhaité).
