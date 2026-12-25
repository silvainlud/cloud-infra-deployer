# SQLite du deployer : texte appliqué dans cloud-infra (référence)

Ce texte est déjà appliqué dans le dépôt **cloud-infra** (`src/project/deployer`, `BACKUPS.md`, `jobs.yaml`) ; il reste la référence de la conception. L'interface (`project/deployer/ui`) et le proxy
(`project/deployer/api`, image Rust) partagent **une seule base** : un seul dossier hôte `/app-data/deployer`, monté en lecture-écriture dans
les deux sous-stacks, donc **un seul volume à sauvegarder, une seule ligne `BACKUPS.md`, un seul job**. Le sidecar d'instantané n'existe que dans la
sous-stack `project/deployer/ui` (la sous-stack du proxy reste minimale : un échec du sidecar ne doit pas toucher la passerelle de production).

## 1. Volume partagé par les deux stacks

Les deux sous-stacks sont sur le serveur **project** (même hôte : SQLite en WAL ne tolère ni deux hôtes ni un système de fichiers réseau). Dossier :
`/app-data/deployer`, propriétaire `10001:10001`, jamais monté `:ro` (le WAL écrit `deployer.db-shm`).

Valeurs communes dans `src/project/deployer/stack.env` (`DEPLOYER_DATA_DIR`, `DEPLOYER_DB_PATH`, `DEPLOYER_RETENTION_DAYS`) ; service `deployer-ui` (`src/project/deployer/ui/compose.yaml`) **et** service du proxy (variante Rust de `src/project/deployer/api/compose.yaml`) :

```yaml
    environment:
      DEPLOYER_DATA_DIR: /data
      DEPLOYER_DB_PATH: /data/deployer.db      # défaut : $DEPLOYER_DATA_DIR/deployer.db
      DEPLOYER_RETENTION_DAYS: "90"            # conservation des runs (l'état d'idempotence est gardé 24 h)
      DEPLOYER_INSTANCE: ui                    # « gateway » dans la stack du proxy (défaut : le mode)
    volumes:
      - /app-data/deployer:/data               # bind mount : un volume nommé n'est pas atteignable par Zerobyte
```

- Le nom d'instance (`ui` / `gateway`) identifie le propriétaire des lignes « en cours » : au redémarrage, un processus ne fait échouer que les siennes.
- Deux processus, pas deux répliques : ne pas lancer deux conteneurs `ui` ni deux `gateway` sur le même dossier.
- Pendant la validation, le proxy Go reste sur `/app-data/deploy-gateway/state` (ses fichiers `etat.json` et `runs/` ne sont pas modifiés) ; le proxy Rust
  les importe une seule fois si ce dossier est monté en plus sur `DEPLOY_STATE_DIR` (`/state`), puis le laisser en place jusqu'à la vérification.
- Tant que le proxy Rust n'est pas basculé en production, l'interface ouvre la base seule : elle ne montre que ses propres runs.

## 1bis. Sidecar d'instantané (sous-stack `project/deployer/ui` seulement)

Copie cohérente de la base vive avant la sauvegarde de fichiers : l'instantané est écrit à côté, jamais copié pendant l'écriture.

```yaml
  sqlite-snapshot:
    container_name: deployer-sqlite-snapshot
    image: keinos/sqlite3:3.46.0              # tag à confirmer ; tout conteneur avec le client sqlite3 convient
    restart: unless-stopped
    user: "10001:10001"
    entrypoint: ["/bin/sh", "-c"]
    command:
      - |
        mkdir -p /data/sauvegarde
        while true; do
          rm -f /data/sauvegarde/deployer.db.tmp
          sqlite3 /data/deployer.db ".backup /data/sauvegarde/deployer.db.tmp" && mv -f /data/sauvegarde/deployer.db.tmp /data/sauvegarde/deployer.db
          sleep 3600
        done
    volumes:
      - /app-data/deployer:/data
```

`.backup` lit la base avec un verrou de lecture court : il ne bloque pas les écritures du WAL. L'instantané est rafraîchi toutes les heures ; le job le
sauvegarde à 03:30 (la copie date de moins d'une heure).

## 2. Ligne à ajouter à `BACKUPS.md` et à `jobs.yaml`

Règle de cloud-infra : **tout nouveau volume est sauvegardé**. Section `project.silvain.eu` de `BACKUPS.md` :

```markdown
| deployer (ui + proxy) | `/app-data/deployer/sauvegarde` | instantané cohérent de la base SQLite partagée du deployer (runs, traces, opérations, état) | fichiers | ZB (agent project) | `30 3 * * *` | 7 | `files-deployer` | |
```

Job `files` correspondant dans `jobs.yaml` (agent distant `project`, comme Headscale) :

```yaml
    deployer:
      nom: "Deployer : base SQLite partagée"
      namespace: silvain-eu-cloud-provider
      agent: project
      avant: sqlite
      sources:
        - "project/deployer/ui#sqlite-snapshot:/data/sauvegarde"
      cron: "30 3 * * *"
      check: { slug: files-deployer }
```

## 3. Copie cohérente avant la sauvegarde de fichiers

Copier les fichiers d'une base SQLite en cours d'écriture (mode WAL) peut donner une copie inutilisable. Le job `files`
sauvegarde donc **une copie cohérente**, produite juste avant, et non la base vive :

```bash
sqlite3 /data/deployer.db ".backup /data/sauvegarde/deployer.db"
# équivalent : sqlite3 /data/deployer.db "VACUUM INTO '/data/sauvegarde/deployer.db'"   (la destination ne doit pas exister)
```

Mise en œuvre : le sidecar `sqlite-snapshot` (§1bis, sous-stack `project/deployer/ui` seulement) refait l'instantané toutes les heures ; la source du job est
`/data/sauvegarde`, jamais `deployer.db` + `-wal` + `-shm` vivants. Restauration : arrêter **les deux sous-stacks** (`deployer/ui` et `deployer/api`), remplacer
`deployer.db` par la copie, supprimer `deployer.db-wal` et `deployer.db-shm`, redémarrer (les migrations manquantes s'appliquent seules ; un
binaire plus ancien que la base la refuse avec un message explicite).
