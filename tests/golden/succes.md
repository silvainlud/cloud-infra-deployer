### ⚠️ Synchronisé avec avertissements : synchronisation des sauvegardes `11c66a684131500a`

**Mode** : ✍️ appliqué · **Jobs** : 3/3 ✅ · **Durée** : 42 s

commit `abc1234` · [exécution](https://github.com/exemple/depot/actions/runs/77) · Sync sauvegardes · Databasus v3.67.1 · opération `11c66a684131500a` (à chercher dans les logs de la gateway)

## 🛠️ À traiter

#### ⚠️ Aucun canal d'alerte — 3 job(s) : les échecs ne seront pas notifiés
- infra : 2 · riftbound : 1

## 📦 Jobs par namespace

### ⚠️ Infra
Workspace Databasus « Silvain.EU | Infra » · projet Healthchecks [Infra](https://hc.exemple.test/projects/00000000-0000-0000-0000-000000000001/checks/) · stockage `s3-exemple`

| Job | Source · accès | Base | Planning (Paris) | Rétention | Databasus | Healthchecks | |
|---|---|---|---|---|---|---|---|
| `keycloak-primary` | data2/keycloak/database#postgres · reseau | postgres · keycloak | 0 2 * * * Europe/Paris (UTC 0 1 * * *) | 24h/7j/4s/6m/1a | ✅ créé | ✅ créé · 🔔 email (5dff4735…) | ✅ |
| `keycloak-secondary` | project/keycloak/database#postgres · passerelle passerelle-db:5440 | postgres · keycloak | 30 2 * * * Europe/Paris (UTC 30 1 * * *) | 24h/10j/8s/5m/3a | ✅ créé | ✅ créé | ✅ |

### ⚠️ Riftbound
Workspace Databasus « Riftbound » · projet Healthchecks [Riftbound](https://hc.exemple.test/projects/00000000-0000-0000-0000-000000000002/checks/) · stockage `s3-exemple`

| Job | Source · accès | Base | Planning (Paris) | Rétention | Databasus | Healthchecks | |
|---|---|---|---|---|---|---|---|
| `riftbound-mongodb` | project/riftbound/mongodb#mongodb · passerelle passerelle-db:5442 | mongodb · riftbound | 15 2 * * * Europe/Paris (UTC 15 1 * * *) | 24h/7j/4s/6m/1a | ✅ créé | ✅ créé | ✅ |

## 🔄 Ce qui a changé

**✅ créé : 14**
- espace `Silvain.EU | Infra` (infra)
- stockage `s3-exemple` (infra)
- base `keycloak-primary` (infra)
- planning `keycloak-primary` (infra)
- notifier `ping-db-keycloak-primary` (infra)
- check `db-keycloak-primary` (infra)
- base `keycloak-secondary` (infra)
- planning `keycloak-secondary` (infra)
- notifier `ping-db-keycloak-secondary` (infra)
- check `db-keycloak-secondary` (infra)
- base `riftbound-mongodb` (riftbound)
- planning `riftbound-mongodb` (riftbound)
- notifier `ping-db-riftbound-mongodb` (riftbound)
- check `db-riftbound-mongodb` (riftbound)

## ℹ️ À savoir
- **Cron converti en UTC (Databasus lit l'UTC)** — 3 job(s) : `keycloak-primary`, `keycloak-secondary`, `riftbound-mongodb`. Au changement d'heure (mars, octobre) la sauvegarde glisse d'une heure tant que la synchronisation n'est pas relancée.
- **Compte existant utilisé (pas de compte en lecture seule)** — 1 job(s) : `keycloak-secondary`. Les identifiants lus dans Coolify sont enregistrés tels quels dans Databasus (privilèges plus larges que nécessaire).
- 🔑 Identifiants lus dans Coolify : 2 job(s), 2 ressource(s) (aucune valeur affichée)

<details><summary>🏗️ Infrastructure (namespaces, stockage, passerelles)</summary>

| Namespace | Workspace Databasus | Projet Healthchecks |
|---|---|---|
| `infra` | Silvain.EU \| Infra | Infra |
| `riftbound` | Riftbound | Riftbound |

| Stockage | Endpoint | Bucket | Style |
|---|---|---|---|
| `s3-exemple` | https://s3.exemple.test | databasus | path |

| Passerelle | Nœud (IP tailnet) | Redirections |
|---|---|---|
| `passerelle-db` | 100.64.0.5 | :5440 → keycloak-postgres:5432 (keycloak-secondary) ; :5442 → riftbound-database:27017 (riftbound-mongodb) |

Origine des identifiants :
- `keycloak-primary` ← utilisateur ← POSTGRES_USER (ressource keycloak-data2-database) ; mot de passe ← KEYCLOAK_DB_PASSWORD (ressource keycloak-data2-database)
- `riftbound-mongodb` ← utilisateur ← MONGO_INITDB_ROOT_USERNAME (ressource riftbound-mongodb) ; mot de passe ← MONGO_INITDB_ROOT_PASSWORD (ressource riftbound-mongodb)

</details>
