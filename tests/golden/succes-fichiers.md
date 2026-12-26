### ⚠️ Synchronisé avec avertissements : synchronisation des sauvegardes `22d77b795242611b`

**Mode** : ✍️ appliqué · **Jobs** : 7/7 ✅ · **Durée** : 12 s

commit `abc1234` · [exécution](https://github.com/exemple/depot/actions/runs/78) · Sync sauvegardes · Databasus 3.67.1 · run deployer `22d77b795242611b` (à chercher dans les logs de la gateway)

## 🛠️ À traiter

#### ⚠️ Jobs Zerobyte NON synchronisés (agent distant indisponible) — 1 job(s)
- non synchronisé : volume cloud-infra/project/app-data, job(s) Headscale : base SQLite : liste des machines Zerobyte indisponible (HTTP 503) : activez ENABLE_REMOTE_AGENTS=true sur Zerobyte (data2) puis redéployez, puis enrôlez la machine "project"

## 📦 Jobs par namespace

### ✅ Silvain.EU | Cloud Provider
Workspace Databasus « Silvain.EU | Cloud Provider » · projet Healthchecks « infra » · stockage `s3-test`

| Job | Source · accès | Base | Planning (Paris) | Rétention | Databasus | Healthchecks | |
|---|---|---|---|---|---|---|---|
| `keycloak-primary` | data2/keycloak/database#postgres · reseau | postgres · keycloak | 0 2 * * * UTC | 24h/10j/8s/5m/3a | ✅ créé | ✅ créé · 🔔 email (« Email ») | ✅ |
| `keycloak-secondary` | project/keycloak/database#postgres · passerelle tailscale-db-backup:5440 | postgres · keycloak | 30 2 * * * UTC | 24h/7j/4s/3m/1a | ✅ créé | ✅ créé · 🔔 email (« Email ») | ✅ |

**Fichiers (Zerobyte)**

| Job | Sources · machine | Planning (fuseau du conteneur) | Rétention | Zerobyte | Healthchecks | |
|---|---|---|---|---|---|---|
| `headscale` | `project/headscale#headscale:/var/lib/headscale` · project | 15 3 * * * UTC | 7j/4s/3m | ✅ créé · volume ✅ créé | ✅ créé · pings ✅ créé · 🔔 email (« Email ») | ✅ |

### ✅ Multimédia
Workspace Databasus « Multimédia » · projet Healthchecks « media » · stockage `s3-test`

| Job | Source · accès | Base | Planning (Paris) | Rétention | Databasus | Healthchecks | |
|---|---|---|---|---|---|---|---|
| `immich` | data2/immich#postgres · reseau | postgres · immich | 15 2 * * * UTC | 24h/7j/4s/3m/1a | ✅ créé | ✅ créé · 🔔 email (« Email ») | ✅ |
| `riftbound-mongodb` | project/riftbound/mongodb#mongodb · passerelle tailscale-db-backup:5441 | mongodb · riftbound | 15 3 * * * UTC | 24h/7j/4s/3m/1a | ✅ créé | ✅ créé · 🔔 email (« Email ») | ✅ |

**Fichiers (Zerobyte)**

| Job | Sources · machine | Planning (fuseau du conteneur) | Rétention | Zerobyte | Healthchecks | |
|---|---|---|---|---|---|---|
| `immich-fichiers` | `data2/immich#immich-server:/usr/src/app/upload` · data2 | 0 4 * * * UTC | 7j/4s/3m | ✅ créé · volume ✅ créé | ✅ créé · pings ✅ créé · 🔔 email (« Email ») | ✅ |
| `paperless` | `data2/paperless#webserver:/usr/src/paperless/media`, `data2/paperless#webserver:/usr/src/paperless/data`, `data2/paperless#webserver:/usr/src/paperless/export` · data2 | 30 4 * * * UTC | 14j | ✅ créé · volume ✅ créé | ✅ créé · pings ✅ créé · 🔔 email (« Email ») | ✅ |

## 🔄 Ce qui a changé

**✅ créé : 35**
- check `db-keycloak-primary` (infra) : canal rattaché (11111111…)
- check `db-keycloak-secondary` (infra) : canal rattaché (11111111…)
- check `files-headscale` (infra) : canal rattaché (11111111…)
- espace `Silvain.EU | Cloud Provider` (infra)
- stockage `s3-test` (infra)
- notifier `ping-db-keycloak-primary` (infra)
- base `keycloak-primary` (infra) : compte en lecture seule créé
- planning `keycloak-primary` (infra)
- notifier `ping-db-keycloak-secondary` (infra)
- base `keycloak-secondary` (infra) : compte en lecture seule créé
- planning `keycloak-secondary` (infra)
- check `db-immich` (media) : canal rattaché (11111111…)
- check `db-riftbound` (media) : canal rattaché (11111111…)
- check `files-immich` (media) : canal rattaché (11111111…)
- check `files-paperless` (media) : canal rattaché (11111111…)
- espace `Multimédia` (media)
- stockage `s3-test` (media)
- notifier `ping-db-immich` (media)
- base `immich` (media) : compte en lecture seule créé
- planning `immich` (media)
- notifier `ping-db-riftbound` (media)
- base `riftbound-mongodb` (media) : compte en lecture seule créé
- planning `riftbound-mongodb` (media)
- depot `s3-test` : dépôt restic S3 databasus (mot de passe : RESTIC_S3_TEST_PASSWORD)
- volume `cloud-infra/local/hdd` : répertoire /mnt/hdd
- volume `cloud-infra/project/app-data` : racine app-data de la machine project
- destination `cloud-infra/ping-files-headscale/ok` (infra) : POST vers le check files-headscale
- destination `cloud-infra/ping-files-headscale/fail` (infra) : POST vers le check files-headscale
- destination `cloud-infra/ping-files-immich/ok` (media) : POST vers le check files-immich
- destination `cloud-infra/ping-files-immich/fail` (media) : POST vers le check files-immich
- destination `cloud-infra/ping-files-paperless/ok` (media) : POST vers le check files-paperless
- destination `cloud-infra/ping-files-paperless/fail` (media) : POST vers le check files-paperless
- tache `infra/Headscale : base SQLite` (infra) : cron 15 3 * * * (fuseau du conteneur Zerobyte), 1 chemin(s), rétention 7j/4s/3m
- tache `media/Immich : photos` (media) : cron 0 4 * * * (fuseau du conteneur Zerobyte), 1 chemin(s), rétention 7j/4s/3m
- tache `media/Paperless : documents` (media) : cron 30 4 * * * (fuseau du conteneur Zerobyte), 3 chemin(s), rétention 14j

## ℹ️ À savoir
- 🔑 Identifiants lus dans Coolify : 4 job(s), 0 ressource(s) (aucune valeur affichée)

<details><summary>🏗️ Infrastructure (namespaces, stockage, passerelles)</summary>

| Namespace | Workspace Databasus | Projet Healthchecks |
|---|---|---|
| `infra` | Silvain.EU \| Cloud Provider |  |
| `media` | Multimédia |  |

| Stockage | Endpoint | Bucket | Style |
|---|---|---|---|
| `s3-test` | https://s3.example.test | databasus | virtual-hosted |

| Passerelle | Nœud (IP tailnet) | Redirections |
|---|---|---|
| `tailscale-db-backup` | 100.64.0.42 | :5440 → keycloak-postgres:5432 (keycloak-secondary) ; :5441 → riftbound-database:27017 (riftbound-mongodb) |

Origine des identifiants :
- `keycloak-primary` ← variables DBADMIN_KEYCLOAK_PRIMARY_* de la gateway (repli)
- `keycloak-secondary` ← variables DBADMIN_KEYCLOAK_SECONDARY_* de la gateway (repli)
- `immich` ← variables DBADMIN_IMMICH_* de la gateway (repli)
- `riftbound-mongodb` ← variables DBADMIN_RIFTBOUND_MONGODB_* de la gateway (repli)

</details>
