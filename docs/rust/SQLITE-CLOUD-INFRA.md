# SQLite du deployer : texte à reporter dans cloud-infra

Ce fichier est à copier dans le dépôt **cloud-infra** (il ne le modifie pas lui-même). Il décrit le volume SQLite du service
`deploy-gateway` / deployer et la ligne de sauvegarde à ajouter.

## 1. Volume de la stack `project/deploy-gateway`

Le deployer écrit une base SQLite (`deployer.db`, plus `deployer.db-wal` et `deployer.db-shm` tant qu'il tourne) dans `/data`.
Dans `src/project/deploy-gateway/compose.yaml`, sur le service du deployer :

```yaml
    environment:
      DEPLOYER_DATA_DIR: /data
      DEPLOYER_DB_PATH: /data/deployer.db      # défaut : $DEPLOYER_DATA_DIR/deployer.db
      DEPLOYER_RETENTION_DAYS: "90"            # conservation des runs (l'état d'idempotence est gardé 24 h)
    volumes:
      - /app-data/deploy-gateway/data:/data    # bind mount : un volume nommé n'est pas atteignable par Zerobyte
```

- L'utilisateur du conteneur (uid 10001 dans l'image) doit pouvoir écrire dans `/app-data/deploy-gateway/data`.
- Un seul processus écrit dans la base : ne pas lancer deux répliques sur le même dossier.
- Les anciens dossiers `runs/` et `etat.json` (ancien `DEPLOY_STATE_DIR`) sont importés une fois au premier démarrage ; les
  laisser dans le volume jusqu'à la vérification, puis les supprimer.

## 2. Ligne à ajouter à `BACKUPS.md` et à `jobs.yaml`

Règle de cloud-infra : **tout nouveau volume est sauvegardé**. Section `project.silvain.eu` de `BACKUPS.md` :

```markdown
| deploy-gateway | `/app-data/deploy-gateway/data` | base SQLite du deployer (runs, traces, état) | fichiers | ZB (agent project) | `30 3 * * *` | 7 | `files-deploy-gateway` | |
```

Job `files` correspondant dans `jobs.yaml` (agent distant `project`, comme Headscale) :

```yaml
    deploy-gateway:
      nom: "Deployer : base SQLite"
      namespace: infra
      agent: project
      avant: sqlite
      sources:
        - "project/deploy-gateway#deploy-gateway:/data"
      cron: "30 3 * * *"
      check: { slug: files-deploy-gateway }
```

## 3. Copie cohérente avant la sauvegarde de fichiers

Copier les fichiers d'une base SQLite en cours d'écriture (mode WAL) peut donner une copie inutilisable. Le job `files`
sauvegarde donc **une copie cohérente**, produite juste avant, et non la base vive :

```bash
sqlite3 /data/deployer.db ".backup /data/sauvegarde/deployer.db"
# équivalent : sqlite3 /data/deployer.db "VACUUM INTO '/data/sauvegarde/deployer.db'"   (la destination ne doit pas exister)
```

Mise en œuvre avec `avant: sqlite` (service d'instantané de la stack, comme pour Headscale) : le sidecar exécute la commande
ci-dessus à chaque exécution du job ; pointer alors la source du job sur `/data/sauvegarde` plutôt que sur `/data` si l'on ne
veut sauvegarder que la copie. Restauration : arrêter le service, remplacer `deployer.db` par la copie, supprimer
`deployer.db-wal` et `deployer.db-shm`, redémarrer (les migrations manquantes s'appliquent seules).
