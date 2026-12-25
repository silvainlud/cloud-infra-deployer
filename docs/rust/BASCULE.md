# Bascule du deploy-gateway Go vers l'image Rust

Checklist ordonnée et **réversible**. Deux stacks : l'interface (`project/deployer-ui`, mode `ui`, nouvelle, derrière le VPN) et le proxy
(`project/deploy-gateway`, mode `gateway`, image Go jusqu'à validation). Principe : l'image Rust est publiée à côté de l'image Go (`ghcr.io/silvainlud/cloud-infra-deployer-rs`,
`…/traefik-writer-rs`, mêmes tags `vX.Y.Z` et `X.Y.Z`) et **n'est jamais redéployée automatiquement** : le job `redeployer` de `release.yml`
ne touche que l'image Go. La production reste sur Go tant que chaque étape ci-dessous n'est pas validée. Ce document ne modifie pas le dépôt
cloud-infra : les textes marqués « à reporter » y sont à copier.

## 0. Prérequis (à faire une fois, sans effet sur la production)

1. **Keycloak** : client `deployer` et groupes `deployer-viewers` / `deployer-admins` (§1.1.6).
2. **DNS Headscale** : `deployer.project.silvain.eu` dans `commun/headscale/ips-tailnet.yaml` puis `make dns` ; tag Headscale / ACL des utilisateurs
   autorisés à joindre `100.64.0.13` (§1.1.4). DNS public vers project pour le certificat.
3. **Domaine d'essai du proxy** public `deploy-rs.project.silvain.eu` (§1.2).
4. **Images** : la première release qui contient `publier-rs` publie `cloud-infra-deployer-rs:vX.Y.Z` (privée ; le jeton `read:packages` déjà
   enregistré dans Coolify convient). Vérifier dans l'onglet *Packages* du dépôt avant de continuer.
5. **Jetons** : jetons Coolify en lecture seule (un par équipe), jeton Git en lecture seule sur cloud-infra (§1.1.3, §1.1.5).
6. **Sauvegarde du volume** : appliquer `docs/rust/SQLITE-CLOUD-INFRA.md` **avant** le premier démarrage en production.

## 1. Deux stacks cloud-infra, deux modes (`DEPLOYER_MODE`)

L'interface web a **sa propre stack**, séparée du proxy : elles cohabitent tant que le Rust n'est pas validé en réel.

| Stack | Rôle | Image | `DEPLOYER_MODE` | Port | Accès |
|---|---|---|---|---|---|
| `project/deploy-gateway` (existante) | proxy `/v1/*` seul (+ `/v1/crons`, `/v1/traefik`, `/v1/sauvegardes`) | Go aujourd'hui, Rust (`-rs`) après validation | `gateway` | 8080 (inchangé : `DEPLOY_LISTEN=0.0.0.0:8080`) | public, appelé par GitHub |
| `project/deployer-ui` (nouvelle) | interface, `/api/*`, `/auth/*` | Rust (`-rs`) | `ui` | 8080 | `private-app` (VPN seulement) |

Mode `ui` : ne lit ni `DEPLOY_OWNER_IDS`, ni jetons de déploiement, ni `ressources.yaml`. Mode `gateway` : ne lit aucune variable Keycloak.
Les deux stacks sont sur le serveur project et partagent **la même base SQLite** (`/app-data/deployer`, lecture-écriture dans les deux) : l'interface voit les déploiements du proxy et les opérations Traefik, crons et sauvegardes qu'il crée (voir `CONCEPTION.md`, « Base partagée entre deux processus »).
Tous les textes ci-dessous sont **à reporter dans cloud-infra** (ce dépôt ne le modifie pas) ; ce qui ne se déduit pas du dépôt est marqué « à confirmer ».

### 1.1 Stack `project/deployer-ui` (nouvelle)

Ressource Coolify : Base Directory `/src/project/deployer-ui`, Docker Compose Location `/compose.yaml`, « Preserve Repository » activé
(`stack.env`, `config/`). Aucun label Traefik dans le compose : le domaine se saisit dans Coolify (§1.1.4).

#### 1.1.1 `src/project/deployer-ui/compose.yaml`

```yaml
# deployer-ui : interface web du deployer (diagramme, exécutions, sauvegardes, Traefik, crons), derrière le VPN et Keycloak.
# Ne porte PAS le proxy /v1/* (stack project/deploy-gateway). Code et image : dépôt cloud-infra-deployer.
# Image privée sur ghcr.io : le jeton de lecture (read:packages) déjà enregistré dans Coolify convient.
services:
  deployer-ui:
    container_name: deployer-ui
    image: ghcr.io/silvainlud/cloud-infra-deployer-rs:${TAG_VERSION_DEPLOYER_UI:-v1.0.0}   # tag exact, jamais latest
    restart: unless-stopped
    env_file:
      - stack.env
    environment:
      # secrets (variables Coolify, jamais dans Git) : voir .env.example
      OIDC_CLIENT_SECRET: ${OIDC_CLIENT_SECRET:?}
      COOLIFY_INFRA_TOKEN: ${COOLIFY_INFRA_TOKEN:?}
      COOLIFY_PROJET_TOKEN: ${COOLIFY_PROJET_TOKEN:?}
      # sauvegardes (onglet Sauvegardes) : facultatifs, un secret absent n'est signalé qu'à la synchronisation
      DATABASUS_EMAIL: ${DATABASUS_EMAIL:-}
      DATABASUS_PASSWORD: ${DATABASUS_PASSWORD:-}
      ZEROBYTE_API_KEY: ${ZEROBYTE_API_KEY:-}
      HC_API_KEY_SILVAIN_EU_CLOUD_PROVIDER: ${HC_API_KEY_SILVAIN_EU_CLOUD_PROVIDER:-}
      HC_API_KEY_MULTIMEDIA: ${HC_API_KEY_MULTIMEDIA:-}
      HC_API_KEY_RIFTBOUND: ${HC_API_KEY_RIFTBOUND:-}
    extra_hosts:
      - "host.docker.internal:host-gateway"          # API Coolify de project (COOLIFY_*_URL)
      - "databasus.data2.silvain.eu:${DATA2_TAILNET_IP:-100.64.0.23}"
      - "ping.healthcheck.data2.silvain.eu:${DATA2_TAILNET_IP:-100.64.0.23}"
      - "zerobyte.data2.silvain.eu:${DATA2_TAILNET_IP:-100.64.0.23}"
      - "auth.data2.silvain.eu:${DATA2_TAILNET_IP:-100.64.0.23}"   # Keycloak, si le DNS de Docker ne résout pas le DNS Headscale (à confirmer)
    volumes:
      - /app-data/deployer:/data                                   # SQLite partagée avec le proxy (propriétaire 10001:10001, jamais :ro)
      - deployer-ui-git:/cloud-infra:ro                            # clone de cloud-infra tenu à jour par git-sync (§1.1.5)
    depends_on:
      cloud-infra-sync:
        condition: service_healthy
    user: "10001:10001"
    read_only: true
    tmpfs:
      - /tmp
    healthcheck:
      test: ["CMD", "/usr/local/bin/deployer-web", "sante"]       # mode ui : sonde DEPLOYER_LISTEN (8080)
      interval: 30s
      timeout: 5s
      retries: 3
      start_period: 15s
    labels:
      dev.dozzle.name: "Deployer UI"
      dev.dozzle.group: "deployer"
      dev.dozzle.icon: "github"
      dev.dozzle.url: "https://deployer.project.silvain.eu"

  cloud-infra-sync:
    container_name: deployer-ui-git-sync
    image: registry.k8s.io/git-sync/git-sync:v4.4.0               # épingler le tag/digest publié (à confirmer)
    restart: unless-stopped
    user: "65533:65533"
    environment:
      GITSYNC_REPO: https://github.com/silvainlud/cloud-infra.git
      GITSYNC_REF: main
      GITSYNC_ROOT: /git
      GITSYNC_LINK: current
      GITSYNC_PERIOD: 120s
      GITSYNC_DEPTH: "1"
      GITSYNC_USERNAME: silvainlud
      GITSYNC_PASSWORD: ${CLOUD_INFRA_READ_TOKEN:?}                # jeton à lecture seule (Contents: read) sur ce seul dépôt
    volumes:
      - deployer-ui-git:/git
    healthcheck:
      test: ["CMD", "test", "-e", "/git/current/src"]
      interval: 15s
      timeout: 3s
      retries: 10
      start_period: 30s

volumes:
  deployer-ui-git:
```

`CLOUD_INFRA_DIR=/cloud-infra/current` (le lien symbolique est dans le volume monté : il se résout dans le conteneur de l'interface). À confirmer
au premier démarrage : `FsInfraRepo` lit bien à travers ce lien ; sinon, option A ci-dessous.

#### 1.1.2 `src/project/deployer-ui/stack.env` (valeurs non secrètes)

```
DEPLOYER_MODE=ui
DEPLOYER_LISTEN=0.0.0.0:8080
DEPLOYER_DATA_DIR=/data
DEPLOYER_DB_PATH=/data/deployer.db
DEPLOYER_INSTANCE=ui
DEPLOYER_RETENTION_DAYS=90
CLOUD_INFRA_DIR=/cloud-infra/current
# Keycloak (client « deployer », §1.1.6)
OIDC_ISSUER=https://auth.data2.silvain.eu/realms/<realm>
OIDC_CLIENT_ID=deployer
OIDC_REDIRECT_URL=https://deployer.project.silvain.eu/auth/callback
OIDC_GROUPS_CLAIM=groups
DEPLOYER_VIEWER_GROUPS=deployer-viewers
DEPLOYER_OPERATOR_GROUPS=deployer-admins
# API Coolify (lecture) : une paire COOLIFY_<NOM>_URL / _TOKEN par équipe nommée dans les .coolify.yaml du dépôt (valeurs `coolify:` en majuscules)
COOLIFY_INFRA_URL=http://host.docker.internal:8000
COOLIFY_PROJET_URL=http://host.docker.internal:8000
# Onglet Sauvegardes : lit src/data2/backups/jobs.yaml ; les URL de Databasus/Zerobyte/Healthchecks viennent de ressources.yaml si DEPLOY_RESSOURCES_FILE
# est fourni (non requis par le mode ui)
```

`DEPLOYER_AUTH_DEV` ne doit **jamais** être défini ici (aucune authentification). Le nom `COOLIFY_PROJET_*` suit la valeur `coolify: projet` des
`.coolify.yaml` de project (à confirmer avec `grep -rh "coolify:" src/*/*/.coolify.yaml`).

#### 1.1.3 `src/project/deployer-ui/.env.example` (secrets, noms seulement : valeurs dans Coolify)

```
OIDC_CLIENT_SECRET=
COOLIFY_INFRA_TOKEN=
COOLIFY_PROJET_TOKEN=
CLOUD_INFRA_READ_TOKEN=
DATABASUS_EMAIL=
DATABASUS_PASSWORD=
ZEROBYTE_API_KEY=
HC_API_KEY_SILVAIN_EU_CLOUD_PROVIDER=
HC_API_KEY_MULTIMEDIA=
HC_API_KEY_RIFTBOUND=
```

**Jetons Coolify en lecture** : créer un jeton par équipe (Keys & Tokens) avec la **seule** permission `read` (pas `write`, pas `deploy`), distinct de ceux
du proxy. Coolify limite les appels d'API par adresse : si une liste d'IP autorisées est activée (Settings → Allowed IPs), y ajouter le **sous-réseau du
réseau Docker de la stack** (à relever : `docker network inspect <stack>_default --format '{{(index .IPAM.Config 0).Subnet}}'`, p. ex. `10.0.x.0/24`),
car l'appel part du conteneur vers `host.docker.internal`, vu par Coolify avec l'IP de la passerelle de ce réseau (à confirmer avec un appel en erreur 403).

#### 1.1.4 `src/project/deployer-ui/endpoint.md` : accès VPN seulement

| Service | Domaine (avec port interne) | Port | Middleware |
|---|---|---|---|
| deployer-ui | `https://deployer.project.silvain.eu:8080` | 8080 | `private-app@file` (label Coolify `coolify.traefik.middlewares=private-app@file`, comme `commun/traefik/dynamic/commun/private-app.yaml`) |

- Redirection HTTP→HTTPS et certificat Let's Encrypt gérés par Coolify (DNS public vers project pour le certificat, comme `bield.silvain.eu`).
- **DNS Headscale** : ajouter `deployer.project.silvain.eu` sous `domaines.project` de `commun/headscale/ips-tailnet.yaml` (IP tailnet de project
  `100.64.0.13`), puis `make dns` (`make dns-check` vérifie). Vérifier qu'un poste hors tailnet obtient 403.
- ACL Headscale : les utilisateurs autorisés (groupe `deployer-*`) joignent `100.64.0.13:443` ; l'hôte de project (`100.64.0.13`) joint `100.64.0.23:443`
  (data2 : Databasus, Zerobyte, Healthchecks, Keycloak) : même règle que `project/deploy-gateway/HEADSCALE-ACL.md`, rien à ajouter si elle existe.
- Seule l'interface est exposée ici : le proxy `/v1/*` n'existe pas dans cette stack (404).

#### 1.1.5 Comment cloud-infra arrive sur project (lecture seule) : options et recommandation

| Option | Fonctionnement | Avantages | Limites |
|---|---|---|---|
| **A** : « Preserve Repository » | Coolify clone le dépôt au déploiement ; le compose monte `../../..:/cloud-infra:ro` | aucun jeton, aucun conteneur en plus | contenu figé au dernier déploiement de la stack : le diagramme est périmé après un commit sans redéploiement ; chemin relatif à confirmer |
| **B** : sidecar `git-sync` (**recommandée**) | un conteneur clone et met à jour toutes les 2 min un volume monté en `:ro` dans l'interface | toujours à jour, indépendant des déploiements Coolify, lien atomique | un jeton Git en lecture à créer ; un conteneur de plus |
| C : volume partagé alimenté par un job | `git pull` planifié (cron Coolify) dans un dossier de l'hôte | pas de sidecar | pas de healthcheck, un cron à surveiller, chemins hôte |

Recommandation : **B**. L'interface doit refléter ce qui est dans `main`, pas le dernier déploiement ; le compose ci-dessus la met en œuvre.
Jeton : fine-grained, dépôt `cloud-infra` seul, `Contents: read`, variable Coolify `CLOUD_INFRA_READ_TOKEN`. Repli : option A en remplaçant
le volume `deployer-ui-git` par `../../..:/cloud-infra:ro`, en retirant le service `cloud-infra-sync` et en mettant `CLOUD_INFRA_DIR=/cloud-infra`.

#### 1.1.6 Keycloak (data2) : client `deployer`

Client OIDC confidentiel, flux « authorization code » + PKCE ; URI de redirection valide `https://deployer.project.silvain.eu/auth/callback` ;
URI de déconnexion `https://deployer.project.silvain.eu/` ; mapper « Group Membership » (claim `groups`, chemin complet désactivé) ; groupes
`deployer-viewers` (lecture) et `deployer-admins` (opérateur : lancer une pipeline, synchroniser les sauvegardes). Le secret va dans `OIDC_CLIENT_SECRET`.
Documenter dans `src/project/deployer-ui/KEYCLOAK-CLIENT.md` comme pour `bield` et `dozzle`.

#### 1.1.7 Sauvegarde du volume SQLite (`BACKUPS.md`, `jobs.yaml`)

**Un seul volume pour les deux stacks** : `/app-data/deployer`. Texte exact : `docs/rust/SQLITE-CLOUD-INFRA.md` (ligne `BACKUPS.md` « deployer (ui + proxy) »,
job `files-deployer`, source `/data/sauvegarde`).
Le **sidecar d'instantané `sqlite-snapshot` est dans la stack `project/deployer-ui` uniquement** (service à ajouter à son `compose.yaml`, texte au §1bis
de `SQLITE-CLOUD-INFRA.md`) : il écrit toutes les heures `sqlite3 /data/deployer.db ".backup /data/sauvegarde/deployer.db"`, et le job sauvegarde ce
dossier, jamais `deployer.db` + `-wal` + `-shm` vivants. La stack du proxy n'a pas de sidecar : un incident de sauvegarde ne doit pas la toucher.
Restauration : arrêter les deux stacks, remplacer `deployer.db` par la copie, supprimer `-wal` et `-shm`, redémarrer.
Le volume `deployer-ui-git` n'est pas sauvegardé (reconstruit par git-sync).

#### 1.1.8 `diagrammes/reseau.yaml` : flux à ajouter (puis `scripts/diagramme.py`)

```yaml
  # Interface du deployer (stack project/deployer-ui) : derrière le VPN et Keycloak
  - de: utilisateurs
    vers: project/deployer-ui
    ports: [443]
    via: tailnet
    usage: Interface du deployer (middleware private-app, DNS Headscale)
    ports_internes: ["deployer-ui 8080"]
  - de: project/deployer-ui
    vers: data2/keycloak
    ports: [443]
    via: tailnet
    usage: Connexion OIDC des utilisateurs (client deployer)
    ports_internes: ["keycloak 8080"]
    a_confirmer: true
  - de: project/deployer-ui
    vers: project
    ports: [8000]
    via: local
    usage: API Coolify de project, jetons en lecture (host.docker.internal)
    a_confirmer: true
  - de: project/deployer-ui
    vers: github
    ports: [443]
    via: public
    usage: Clone de cloud-infra (git-sync, jeton en lecture)
    a_confirmer: true
  - de: project/deployer-ui
    vers: data2/backups/databasus
    ports: [443]
    via: tailnet
    usage: État des sauvegardes (onglet Sauvegardes, via l'hôte project)
    a_confirmer: true
```

Ajouter `project/deployer-ui` aux serveurs/stacks du fichier avec `deployer-ui: sans_stockage` (le volume SQLite partagé est sauvegardé par le job `files-deployer`).
Utilisateur → interface en `tailnet` (et non `public`) : le diagramme montre ainsi que l'accès exige le VPN.

### 1.2 Stack `project/deploy-gateway` (existante) : proxy seul

Aujourd'hui : image Go, aucune modification. **Variante Rust** (après validation, §2) : seules ces lignes changent dans `compose.yaml`
et `stack.env`, le reste (`ressources.yaml`, `traefik.yaml`, secrets, `extra_hosts`, `read_only`) étant identique :

```yaml
    image: ghcr.io/silvainlud/cloud-infra-deployer-rs:${TAG_VERSION_DEPLOY_GATEWAY:-v1.0.0}
    user: "10001:10001"                       # 65532 dans l'image Go : revoir le propriétaire de /app-data/deploy-gateway/state
    volumes:                                  # en plus des montages existants (ressources.yaml, traefik.yaml) ; /state reste monté (import unique)
      - /app-data/deployer:/data              # MÊME dossier que deployer-ui : une seule base SQLite partagée, lecture-écriture, jamais :ro
    healthcheck:
      test: ["CMD", "/usr/local/bin/deployer-web", "sante"]   # mode gateway : sonde DEPLOY_LISTEN
```

```
DEPLOYER_MODE=gateway
DEPLOY_LISTEN=0.0.0.0:8080          # même port que l'image Go : le domaine Coolify ne change pas
DEPLOYER_DB_PATH=/data/deployer.db  # prioritaire sur DEPLOY_STATE_DIR : la base est celle du dossier partagé
DEPLOYER_DATA_DIR=/data             # base SQLite PARTAGÉE avec deployer-ui : volume /app-data/deployer:/data (lecture-écriture, jamais :ro)
DEPLOYER_INSTANCE=gateway
DEPLOY_STATE_DIR=/state             # ancien dossier d'état du Go (etat.json) : importé une fois dans la base, puis inutilisé
```

Aucune variable Keycloak, aucun montage de cloud-infra. Pour la validation, une **copie temporaire** `project/deploy-gateway-rs` (même
compose avec l'image Rust, domaine d'essai `https://deploy-rs.project.silvain.eu:8080`, même volume `/app-data/deployer`, `DEPLOYER_INSTANCE=gateway`) évite de toucher la production ;
elle est supprimée après la bascule.

## Ordre des opérations

1. Publier les images `-rs` (prérequis 4). 2. Créer la stack `deployer-ui` (§1.1) et valider l'interface (§2, partie A). 3. Créer la copie
`deploy-gateway-rs` (§1.2) et valider le proxy (§2, partie B). 4. Basculer le proxy (§3). 5. Supprimer `legacy-go/` (§5).

## 2. Plan de validation en réel (production Go inchangée)

Chaque case est cochée avec une preuve (lien du run, extrait de journal sans secret). Arrêt à la première anomalie.

### Partie A : interface (`deployer-ui`, aucun risque pour la production)

- [ ] Conteneurs `deployer-ui` et `deployer-ui-git-sync` `healthy` dans Coolify ; `https://deployer.project.silvain.eu/healthz` → 200 depuis le VPN, **403 hors tailnet**.
- [ ] Connexion Keycloak : un membre de `deployer-admins` est opérateur, de `deployer-viewers` lecteur, un autre compte → 403.
- [ ] Le diagramme montre l'état de `main` : un commit de test dans cloud-infra apparaît en moins de 3 minutes (git-sync) sans redéploiement.
- [ ] **Diagnostic** (`deployer-web diagnostic-sauvegardes` dans le conteneur) : variables Coolify lues, références `{{team.X}}` résolues, aucune valeur affichée.
- [ ] Onglet **Sauvegardes** : états Databasus, Zerobyte et Healthchecks, puis *simulation* de synchronisation ; comparer avec le rapport de
  `actions/sauvegardes` côté Go (mêmes éléments `cree`/`inchange`/`orphelin`). N'appliquer que si la simulation est identique.
- [ ] Redémarrage du conteneur : l'historique est conservé ; une opération en cours devient « échec (interrompue par un redémarrage) ».
- [ ] Copie cohérente SQLite produite par le sidecar (`/app-data/deployer/sauvegarde/deployer.db`) et job `files-deployer` visible dans Healthchecks.
- [ ] Base partagée : un déploiement de test du proxy Rust apparaît dans l'onglet Exécutions de l'interface ; un redémarrage de l'interface ne marque pas en échec le déploiement en cours du proxy.

### Partie B : proxy Rust (`deploy-gateway-rs`, copie temporaire, domaine d'essai)

- [ ] `GET https://deploy-rs.project.silvain.eu/healthz` → 200 et `version` attendue ; `/api/me` → 404 (aucune interface sur ce port).
- [ ] **Déploiement de test** : `actions/deployer` avec `url_proxy: https://deploy-rs.project.silvain.eu` sur **une ressource sans risque**, rollback activé ;
  Deployment GitHub, idempotence (même `cle_idempotence`, même résultat), trace dans les journaux.
- [ ] **Sauvegardes** : `actions/sauvegardes` en simulation via le proxy d'essai, rapport identique à celui du Go.
- [ ] **Traefik** : `actions/traefik` en simulation (lecture seule) ; **crons** : validation (pull request) puis synchronisation sur un dépôt de test.
- [ ] Redémarrage du conteneur : l'état d'idempotence est conservé (SQLite) ; aucun secret dans `docker logs`.

## 3. Bascule du proxy

L'interface (`deployer-ui`) est déjà en production à ce stade ; seule la passerelle change.

1. Fenêtre calme (aucun déploiement GitHub en cours). Noter le tag Go en production (variable Coolify `TAG_VERSION_DEPLOY_GATEWAY`).
2. Appliquer la variante Rust (§1.2) à `project/deploy-gateway` : image `-rs`, `DEPLOYER_MODE=gateway`, `DEPLOY_LISTEN=0.0.0.0:8080` ; le domaine
   `deploy.project.silvain.eu:8080` et les actions des dépôts appelants (`url_proxy` par défaut) ne changent pas. Supprimer `deploy-gateway-rs`.
3. Surveiller 24 h : déploiements réels, `/healthz`, journaux, sauvegarde du volume.
4. `release.yml` redéploie encore la ressource `deploy-gateway` avec l'image Go : dans une release **dédiée** (jamais en même temps que la bascule),
   publier l'image Rust comme image principale du `redeployer`.

## 4. Retour arrière (à tout moment avant l'étape 5)

Critères : `/healthz` du proxy en échec plus de 5 min, un déploiement de production qui échoue pour une cause propre au proxy, une divergence du
rapport de sauvegardes avec le Go, une fuite de secret dans un journal ou une réponse, une corruption de la base SQLite.

1. **Proxy** : repasser `project/deploy-gateway` à l'image Go (tag noté en 3.1, `TAG_VERSION_DEPLOY_GATEWAY`), rétablir l'ancien `stack.env` et redéployer.
   Le dossier d'état n'est pas détruit (le Go relit `etat.json`) ; les opérations en vol côté Rust sont terminées par Coolify : relire leur état dans Coolify.
2. **Interface** : indépendante du proxy, elle peut rester en service ; sinon arrêter la stack `deployer-ui` (ne pas supprimer `/app-data/deployer` : il porte aussi la base du proxy ; analyse).

## 5. Étape finale : supprimer `legacy-go/`

À faire seulement après plusieurs jours en production sur Rust sans retour arrière :

1. `release.yml` : supprimer `IMAGE`/`IMAGE_WRITER` Go, la construction depuis `legacy-go/`, les étapes `go vet`/`go test`, et faire de `publier-rs`
   la publication principale ; adapter `redeployer` à l'image Rust. `ci.yml` : supprimer le job `go` et les builds `legacy-go/`.
2. `actions/crons` et `actions/sauvegardes` : remplacer `go run ./cmd/deploy-gateway …` par le binaire Rust (`deployer-web valider-crons`,
   `ecrire-crons`, `valider-sauvegardes`), et retirer `setup-go`.
3. Rust : déplacer les fixtures encore lues dans `legacy-go/internal/*/testdata` (sauvegardes, traefik, éditeur `.golden`) vers `rust/**/testdata`.
4. Makefile (`legacy-test`, `dev`, `run`), `.devcontainer` (image Go, `go mod download`), README et `docs/rust/PARITE.md` : retirer les mentions Go.
5. `git rm -r legacy-go/` en un commit, après avoir créé un tag `legacy-go-final` pour pouvoir le retrouver.
6. cloud-infra : retirer l'ancienne configuration Go de `project/deploy-gateway` (HEADSCALE-ACL, spécifications) ; le dossier reste, avec l'image Rust.
