# Parité Go → Rust

Contrôle de l'état du portage (le Go est supprimé : `legacy-go/` se retrouve par le tag `legacy-go-final`, les chemins `legacy-go/…` ci-dessous sont historiques). Les tests Rust cités sont dans les
fichiers indiqués ; ceux qui portent un test Go de même nom sont marqués « porté ».

## Fonctionnalités

| Fonctionnalité Go | Équivalent Rust | Tests |
|---|---|---|
| `legacy-go/internal/config` (ressources.yaml strict) | `domain::deploy::resources`, `backups_config` | tests unitaires du domaine (porté) |
| `legacy-go/internal/authz` (claims, liste blanche, crons) | `domain::deploy::authz` | `authz::tests`, `web/tests/gateway.rs` |
| `legacy-go/internal/oidc` (JWKS, jetons) | `adapters::github_oidc`, `oidc` | `github_oidc::tests` (porté) |
| `legacy-go/internal/server` : `/v1/deployments` (+ rollback, idempotence, débit) | tâches `deploiement` et `deploiement-retour-arriere` (`application::deploy::{service,github_pipelines}`, `web::gateway`) | `application/tests/deployments.rs`, `web/tests/gateway.rs` (porté) |
| `legacy-go/internal/coolify` | `adapters::coolify_deployer` | `coolify_deployer::tests` |
| `legacy-go/internal/sauvegardes` + `syncsauv` + `databasus` + `zerobyte` + `healthchecks` | `domain::backups`, `application::backups`, `adapters::{databasus_http,zerobyte_http,healthchecks_http}` | `backups_resolution`, `backups_sync`, `backups_zerobyte` (portés) |
| `/v1/sauvegardes/*` | tâche `sauvegardes-synchronisation` (+ limitation de débit `sauvegardes`) | `web/tests/gateway_backups.rs` |
| `legacy-go/internal/traefik` + `writer` + `legacy-go/cmd/traefik-writer` | `domain::traefik`, `adapters::writer_fs`, crate `traefik-writer` | 13 domaine, 8 `writer_fs`, 2 binaire |
| Synchronisation Traefik (services Coolify éphémères, verrou, proxy avec retour arrière) | `application::traefik`, `adapters::coolify_services`, `fake_traefik` | `adapters/tests/traefik_manager.rs` (19, portés) |
| `/v1/traefik/*` | tâches `traefik-synchronisation`, `traefik-restauration`, `traefik-proxy` | `web/tests/gateway_traefik.rs` (7) |
| `legacy-go/internal/crons` (schéma, validation, plan, cibles) | `domain::crons` | `domain/src/crons/**` (19, portés de `crons_test.go`) |
| `legacy-go/internal/editeur` (properties, dotenv, yaml) | `domain::crons::editor`, `adapters::crons_fs` | goldens du Go comparés octet par octet, idempotence, refus, confinement |
| `legacy-go/internal/synccrons` | `application::crons` | `sync/tests.rs` (11, portés), `manager.rs` (reprise après redémarrage) |
| `/v1/crons/*` | tâche `crons-synchronisation` | `web/tests/gateway_crons.rs` (6, portés de `server/crons_test.go`) |
| `valider`, `diagnostic` | `web::cli` | tests de `cli.rs` |
| `valider-sauvegardes`, `sync-sauvegardes`, `diagnostic-sauvegardes` | `web::cli_backups` (références `{{team.X}}` résolues au diagnostic) | tests de `cli_backups.rs` |
| `valider-crons`, `ecrire-crons` | `web::cli_crons` | `cli_crons/tests.rs` |
| `serve`, `sante`, `version` | `web::main`, `cli::health` | `cli::tests` |
| Journal d'audit, corps refusés (`journaliserCorps`), champs inconnus des crons | `TracingJournal`, `body_refusal`, `warn_unknown_fields` | tests de la gateway |
| État persistant (`DEPLOY_STATE_DIR`, runs JSON) | SQLite : runs, état, **opérations Traefik/crons/sauvegardes** | `adapters/tests/sqlite_store.rs` |
| `Dockerfile`, `Dockerfile.writer` | `deploy/Dockerfile`, `deploy/Dockerfile.writer` (construites en CI) | jobs `image-go` et `image-rs` de `ci.yml` |
| CI Go | `ci.yml` : jobs `rust` et `web` en plus du Go | — |

## Écarts restants

- **Éditeur YAML** : implémentation propre (pas d'équivalent de `yaml.v3 Node`) ; les goldens YAML du Go passent. Différence voulue :
  les lignes vides et l'espacement des commentaires de fin de ligne sont conservés (le Go les normalise). Création dans un mapping ou
  une séquence en ligne, alias sur le chemin, bloc littéral : refusés.
- **Pas de test contre un vrai service** : Coolify (services/proxy Traefik), Healthchecks, Databasus, Zerobyte sont testés avec des
  doubles ; l'image Docker n'a pas été construite dans cette session (elle l'est par la CI).
- **Release** : `release.yml` publie l'image Go (redéployée automatiquement) et, dans un job séparé, les images Rust `-rs` sans redéploiement (voir `docs/rust/BASCULE.md`) ; `ci.yml` les construit aussi.
  Rien ne déploie l'image Rust automatiquement : la bascule suit `BASCULE.md`.
- **`legacy-go/cmd/dev`** (faux Coolify et faux OIDC pour essayer le proxy) : supprimé, non porté ; remplacé par `DEPLOYER_AUTH_DEV=1` et `.env.local`.
- **`EtatService`** (Go, Traefik) : non repris, il n'est utilisé par aucune route.
- **Limitation de débit** : clés propres à chaque volet (`sauvegardes`, `traefik`, `traefik-proxy`, `crons:<alias>`) ; le Go
  partageait d'autres clés par ressource.
- **Persistance** : le rapport d'une opération de crons stocké en base contient les URL de ping (comme la réponse du `GET`) ;
  la base du volume `/data` doit donc rester privée et sauvegardée comme les autres secrets.
- **Interface** : pages Traefik et Crons en lecture seule (dernières opérations). La page Crons lit l'historique de
  la recherche de tâches (`GET /api/tasks?pipeline=crons-synchronisation&avec=resultat`). La page Sauvegardes lit la tâche de lecture `sauvegardes-lecture`
  (`POST /api/tasks`, rôle lecteur ; il n'y a plus de route `/api/sauvegardes`) : jobs de `jobs.yaml`, état Databasus et Zerobyte quand leur API donne la dernière exécution, état et dernier
  ping Healthchecks, orphelins, avertissements ; un outil injoignable donne une entrée `indisponible`), la tâche `sauvegardes-sync`
  (`POST /api/tasks`, opérateur, simulation par défaut, 202 / 409), suivie par `GET /api/tasks/{id}/result`. La synchronisation est un run de la pipeline
  `sauvegardes-sync` : traces sur l'accueil, rapport persisté en SQLite. Limite : la dernière exécution Databasus/Zerobyte dépend des
  champs `lastBackupTime` / `lastBackupAt` de leur API (non vérifiés contre un vrai serveur) ; sans eux l'état reste « unknown » et seul
  Healthchecks renseigne.

- **Écart Go → Rust, connexion Databasus** : depuis la v3.8x (vérifié sur v3.86.0) `POST /api/v1/sessions` ne renvoie plus de `token` dans le corps : la session est le cookie `databasus_session` (`Set-Cookie`). Le client Rust gère les deux formats ; le client Go (`legacy-go/internal/databasus`) attend toujours `token` et échoue sur v3.86.0. Il n'est pas modifié (retiré à la bascule).
- **Écart Go → Rust, contrat Databasus 3.67.1 → 3.86.0** (OpenAPI `backend/api/openapi.yaml` des deux tags, schémas utilisés comparés champ par champ : type, enum, obligatoire) :
  - **Cassant, corrigé côté Rust** : la configuration de sauvegarde (`GET/PUT /backup-configs/{databaseId}`) remplace `storageId` par `storages: [{storageId}]` (obligatoire, le premier est le stockage principal, les suivants reçoivent des copies ; la lecture ajoute `sync` et `completedBackupCount`). Le client écrit `storages` (liste vide si aucun stockage) et lit les deux formes ; il ne gère que le stockage principal : un PUT remplace la liste, les copies éventuelles configurées à la main sont retirées. Le client Go envoie encore `storageId` : il échoue en 422 sur v3.86.0 (Go non modifié).
  - **Sans effet pour le deployer** : `Storage.probeRevision` (lecture), `objectLockDays` et `subPath` (S3, optionnels), variante de stockage rclone supprimée (non utilisée), bases : `includeTables` et sources SSH/fichiers ajoutées (optionnelles, non utilisées), `version` PostgreSQL n'est plus une énumération (12 à 18) mais libre.
  - **Inchangés** : `/system/version`, `/workspaces`, `/storages`, `/notifiers`, `/databases`, `/limited-user-checks`, `/limited-users`, pagination (`limit`, `after`), énumérations (chiffrement, déclencheurs de notification, planning, rétention).
  - `TARGET_VERSION` passe à 3.86.0 (l'avertissement « contrat figé » n'apparaît plus sur cette version). Tests : `adapters/tests/databasus_contract.rs` (faux serveur qui refuse l'ancien format comme le vrai), `databasus_http` (formes d'entrée et de sortie). Non vérifié : les codes d'erreur et les règles de validation côté serveur, aucune instance réelle n'ayant été testée.
- **Format du rapport des exécutions** : `StepReport` (étapes d'un run) gagne `started_at`, `items` et `elements` (type, clé, namespace, action, statut, détail ; la cause d'un échec est dans `detail`). Champs ajoutés, absents des anciens runs ; `/api/tasks/{id}` les expose (le rapport de synchronisation, résultat de `sauvegardes-sync`, garde `elements` et `echecs`). L'erreur d'une synchronisation liste maintenant les éléments en échec (« 1 élément(s) en échec : base immich (namespace media) : cause »).
- Menu Conformité (pages Liens Coolify et Confirmations, brouillons et pull requests distincts) : voir `CONFORMITE.md`.
- **Étapes publiées par pipeline** (détail d'un run, depuis l'accueil : étapes dépliables, statut, durée, nombre d'éléments, éléments avec cause) :
  - `sauvegardes-sync` : Lecture de jobs.yaml et des stacks · Contrôle de la configuration des outils (noms de variables manquantes seulement) · Connexion à Databasus · Version de Databasus · Lecture des espaces de travail Databasus · puis, par namespace, `Healthchecks · <ns>` et `Databasus · <ns>` (un élément par espace, stockage, notifier, base, planning, check) · `Zerobyte (fichiers)` · Bilan de la synchronisation (échecs et orphelins nommés) · `Fin de la synchronisation` si l'erreur n'est pas déjà un élément (délai global, configuration).
  - `verification-coherence` : Lecture du dépôt · Lecture de Coolify (un élément par équipe) · Vérification : diagramme réseau · liaisons Coolify des stacks · ressources Coolify · autres règles (un élément par constat).
  - `deploiement` (tâche des workflows GitHub) : Déclenchement (demande, dépôt, valeur et ancienne valeur, variable) · Déploiement Coolify · Vérification de la santé · Rollback si présent.
  - Traefik et crons sont des tâches dont le résultat reprend l'opération ; ils sont détaillés par cible (Traefik) et par élément (crons) dans leurs onglets ; elles n'ont pas d'étapes de run.
