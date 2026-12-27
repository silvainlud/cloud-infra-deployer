# Ajouter une sauvegarde

Le deployer distingue deux types de sauvegardes :

- **base de données** : sauvegardée par **Databasus** ;
- **fichiers** : sauvegardés par **Zerobyte** avec une passe **restic**, depuis les volumes montés des ressources Coolify.

Les deux types sont décrits dans `src/data2/backups/jobs.yaml`. La liste des bases, des fichiers, des serveurs, des passerelles et des stockages autorisés est validée avant toute synchronisation.

## 1. Configurer les outils dans `ressources.yaml`

Ajoutez dans la section `sauvegardes` du fichier d'autorisation du deployer :

```yaml
sauvegardes:
  depots:
    - exemple/cloud-infra
  refs:
    - refs/heads/main
  environnements:
    - production
  workflows:
    - .github/workflows/sauvegardes.yml@refs/heads/main
  namespaces:
    - infra
    - media
  databasus_url: https://databasus.example.org
  zerobyte_url: https://zerobyte.example.org
  healthchecks_url: https://healthchecks.example.org
  healthchecks_site_url: https://healthchecks.example.org
  healthchecks_ping_url: https://ping.healthchecks.example.org/ping/
  delai_minutes: 15

  ressources:
    keycloak-db:
      equipe: INFRA
      uuid: "VOTRE_UUID_COOLIFY"
      type: service
      variables:
        - POSTGRES_USER
        - POSTGRES_PASSWORD
```

Chaque ressource de cette liste blanche permet au deployer de lire uniquement les variables nommées dans `variables`. Les jetons Coolify sont configurés sur le deployer avec des noms comme `COOLIFY_INFRA_URL` et `COOLIFY_INFRA_TOKEN`.

Les champs `depots`, `refs`, `environnements`, `workflows` et `namespaces` limitent les workflow et dépôts autorisés à lancer la synchronisation.

## 2. Ajouter une sauvegarde de base de données

Dans `jobs.yaml`, ajoutez un bloc sous `jobs.database` :

```yaml
jobs:
  database:
    keycloak-primary:
      nom: "Keycloak : primaire"
      namespace: infra
      source: data2/keycloak/database#postgres
      type: postgres
      cron: "0 2 * * *"
      retention:
        quotidiennes: 7
        hebdomadaires: 4
        mensuelles: 3
      check:
        slug: db-keycloak-primary
        grace: 2h
      base: keycloak
```

### Champs principaux

| Champ | Rôle |
|---|---|
| `nom` | Nom lisible dans Databasus et les résumés. |
| `namespace` | Sélectionne le projet Healthchecks et la clé de son API. |
| `source` | Référence `serveur/stack/service`, puis `#moteur`. |
| `type` | Moteur : PostgreSQL, MongoDB ou autre moteur supporté. |
| `cron` | Planification dans le fuseau prévu. |
| `retention` | Conservations horaires, quotidiennes, hebdomadaires, mensuelles ou annuelles. |
| `check` | Identité et délai de grâce du check Healthchecks. |
| `base` | Nom de la base à sauvegarder. |
| `via` | Passerelle réseau facultative utilisée pour joindre la base. |

## 3. Ajouter une base accessible seulement via le VPN

Un cas fréquent est une base située sur un serveur autre que celui qui héberge Databasus. Ajoutez une passerelle Tailscale à `jobs.yaml` :

```yaml
passerelles:
  tailscale-db-backup:
    stack: project/headscale
    service: tailscale-db-backup
    serveur: project
    ip_cle: git-db
```

Puis utilisez cette passerelle sur le job :

```yaml
jobs:
  database:
    riftbound-mongodb:
      nom: "Riftbound : MongoDB"
      namespace: media
      source: project/riftbound/mongodb#mongodb
      type: mongodb
      via: tailscale-db-backup
      cron: "15 3 * * *"
      check:
        slug: db-riftbound
        grace: 2h
      base: riftbound
```

L'élément `ip_cle: git-db` désigne une clé dans `commun/headscale/ips-tailnet.yaml`. Le deployer vérifie que l'adresse correspond à une IPv4 du réseau Tailscale `100.64.0.0/10`.

Databasus reçoit l'adresse IP Tailscale, pas un nom DNS susceptible d'être absent dans son réseau Docker. Le nom de passerelle ne suffit pas : il faut aussi une route réseau fonctionnelle depuis le conteneur Databasus vers cette adresse.

### Règles réseau

- le serveur Databasus doit pouvoir joindre l'adresse IP tailnet ;
- le port PostgreSQL, MongoDB ou autre doit être autorisé sur la base ou via sa passerelle ;
- la passerelle ne doit pas être accessible depuis une autre portée que celle prévue ;
- une base locale à `data2` n'a généralement pas besoin de `via` ;
- une base sur `project` ou sur un autre serveur hors de l'accès direct peut utiliser une passerelle.

## 4. Ajouter une sauvegarde de fichiers

Les fichiers sont configurés sous `jobs.files` :

```yaml
jobs:
  files:
    immich-fichiers:
      nom: "Immich : photos"
      namespace: media
      sources:
        - "data2/immich#immich-server:/usr/src/app/upload"
      cron: "0 4 * * *"
      retention:
        quotidiennes: 7
      check:
        slug: files-immich
        grace: 3h
```

La syntaxe d'une source est :

```text
serveur/stack#service:/chemin/dans/le/conteneur
```

Plusieurs chemins peuvent être associés à un même job :

```yaml
sources:
  - "data2/paperless#webserver:/usr/src/paperless/media"
  - "data2/paperless#webserver:/usr/src/paperless/data"
```

Le deployer déduit les volumes hôte à partir du compose Coolify associé. Les volumes nommés ne sont pas acceptés pour la sauvegarde de fichiers : utilisez un bind mount accessible par Zerobyte.

## 5. Sauvegarder une base SQLite

Pour une base SQLite sur un serveur via un agent :

```yaml
agents:
  project:
    stack: project/backups-agent
    service: agent

jobs:
  files:
    headscale:
      nom: "Headscale : base SQLite"
      namespace: infra
      agent: project
      avant: sqlite
      sources:
        - "project/headscale#headscale:/var/lib/headscale"
      cron: "15 3 * * *"
      check:
        slug: files-headscale
```

`avant: sqlite` indique qu'une copie cohérente doit être prise avant la sauvegarde. Une source SQLite ne doit pas être copiée pendant qu'elle est modifiée sans ce traitement.

## 6. Configurer les stockages

Déclarez au moins un stockage S3 utilisable par Databasus et Zerobyte :

```yaml
stockages:
  s3-principal:
    type: s3
    endpoint: https://s3.example.org
    region: eu-west-1
    buckets:
      database: databasus
      files: zerobyte
    prefix: ""
    path_style: false
    compression: max

defauts:
  stockage: s3-principal
  fuseau: UTC
```

Les identifiants sont fournis au deployer, jamais dans `jobs.yaml` :

```env
S3_S3_PRINCIPAL_ACCESS_KEY=<clé>
S3_S3_PRINCIPAL_SECRET_KEY=<secret>
RESTIC_S3_PRINCIPAL_PASSWORD=<mot_de_passe_restic>
```

Les noms deviennent généralement majuscules avec les tirets remplacés par des underscores.

## 7. Configurer Healthchecks

Chaque namespace correspond à un projet Healthchecks :

```yaml
namespaces:
  infra:
    nom: "Infrastructure"
    description: "Sauvegardes des services d'infrastructure"
  media:
    nom: "Multimédia"
```

Les clés API sont configurées séparément sur le deployer :

```env
HC_API_KEY_INFRA=<clé_healthchecks>
HC_API_KEY_MEDIA=<clé_healthchecks>
```

Databasus utilise les URL de ping fournies par `sauvegardes.healthchecks_ping_url`. Les checks portant les marqueurs du deployer peuvent être créés, mis à jour ou supprimés selon les options.

## 8. Valider puis simuler

Validez le fichier et analysez le dépôt :

```bash
cd rust
cargo run -p deployer-web -- valider-sauvegardes \
  ../src/data2/backups/jobs.yaml \
  --depot ../ \
  --secrets
```

Puis exécutez une synchronisation en simulation :

```bash
cd rust
cargo run -p deployer-web -- sync-sauvegardes \
  ../src/data2/backups/jobs.yaml \
  --depot ../ \
  --dry-run=true
```

Pour appliquer :

```bash
--dry-run=false
```

Vous pouvez supprimer les orphelins uniquement après avoir contrôlé le rapport :

```bash
--dry-run=false --supprimer-orphelins
```

## 9. Depuis GitHub Actions

```yaml
permissions:
  id-token: write
  contents: read

steps:
  - uses: actions/checkout@v4

  - uses: silvainlud/cloud-infra-deployer/actions/sauvegardes@v2
    with:
      jobs: src/data2/backups/jobs.yaml
      depot: .
      appliquer: true
      supprimer_orphelins: false
```

Faites une première exécution avec `appliquer: false`. Consultez les résumés avant d'activer les écritures.

## 10. Exemple complet

Voir [jobs-sauvegardes.yaml](../../exemples/jobs-sauvegardes.yaml).
