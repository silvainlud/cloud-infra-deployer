## data2.silvain.eu

| Stack | Chemin | Contenu | Type | Outil | Cron | Rétention | Check | Manque |
|---|---|---|---|---|---|---|---|---|
| keycloak/database | `/a` | primaire | base de données | DB | `0 2 * * *` | 7 | `db-keycloak-primary` | |
| immich | `/b` | base | base de données | DB | `0 2 * * *` | 7 | `db-immich` | |
| autre | `/c` | base | base de données | DB | `0 2 * * *` | 7 | `db-autre` | |
| immich | `/d` | photos | fichiers | ZB | `0 2 * * *` | 7 | `files-immich` | |
| paperless | `/e` | documents | fichiers | ZB | `0 2 * * *` | 7 | `files-paperless` | |

## project.silvain.eu

| Stack | Chemin | Contenu | Type | Outil | Cron | Rétention | Check | Manque |
|---|---|---|---|---|---|---|---|---|
| headscale | `/h` | base SQLite | fichiers | ZB (agent project) | `15 3 * * *` | 7 | `files-headscale` | |
