# Deployer en Rust : conception

## Architecture hexagonale

```
web (adaptateur entrant : axum, sessions, OIDC)  ─┐
adapters (sortants : disque, Coolify, stockage)  ─┼─▶ application (ports + cas d'usage) ─▶ domain (règles pures)
```

| Crate | Rôle | Dépend de |
|---|---|---|
| `domain` | catalogue des stacks, modèle `reseau.yaml`, runs/traces/rapports, constats, rôles, `check_consistency`, et pour le proxy de déploiement : `ressources.yaml` (validation), autorisation des revendications GitHub, état des déploiements, critère de santé, limiteur (tout pur) | rien |
| `application` | ports `InfraRepo`, `CoolifyReader`, `RunStore`, `Clock` ; `RunService`, `QueryService`, trait `Pipeline` ; proxy : ports `CoolifyDeployer`, `TokenVerifier`, `DeployStateStore`, `Journal`, `DeploymentService`, faux en mémoire (`deploy::fakes`) | domain |
| `adapters` | `FsInfraRepo` (lecture seule), `HttpCoolify` (GET), `FsRunStore`, `OidcClient` ; proxy : `HttpCoolifyDeployer`, `GithubOidcVerifier` + `HttpJwks`, `FsDeployStateStore`, `TracingJournal` | domain, application |
| `web` | routes JSON, sessions, fichiers statiques, routeur de l'écoute GitHub (`/api/tasks` par jeton OIDC), sous-commandes CLI, composition root (`main.rs`) | tout |

Une nouvelle pipeline = une implémentation de `Pipeline` enregistrée dans `main.rs`. Un nouveau système externe = un port dans `application` + un adaptateur.

## Tâches : un seul point d'entrée pour toute exécution

Toute action d'exécution passe par **une tâche** : synchroniser le clone, vérifier la cohérence, synchroniser les sauvegardes, proposer une pull
request. Seules les actions purement d'interface restent des appels directs (décider une confirmation, éditer un brouillon `.coolify.yaml`).

```
POST /api/tasks {"pipeline": "<id>", "params": {…}}
  1. répartiteur   : choisit la pipeline (404 `pipeline_inconnue`, 409 `non_lancable`)
  2. validation    : entrées contrôlées avant tout effet (422 `entrees_invalides`, liste `erreurs`) ; `Pipeline::validate`,
                     par défaut les entrées déclarées dans `spec().inputs` (inconnues, manquantes, mauvais type)
  3. ligne en base : exécution créée dans SQLite (`runs`, statut `running`, entrées dans `params_json`) ; 409 `deja_en_cours` si la pipeline tourne déjà
  4. réponse 202   : `{id, pipeline, statut, url, resultat}` et en-tête `Location: /api/tasks/{id}`
  5. exécution     : asynchrone (`tokio::spawn`), traces et étapes écrites au fil de l'eau
```

`RunService::submit` (crate `application`, `runs.rs`) réalise la chaîne ; une nouvelle action = une implémentation de `Pipeline` enregistrée dans le
registre de `main.rs`. Les pipelines actuelles :

| Pipeline | Action | Entrées |
|---|---|---|
| `verification-coherence` | dépôt ↔ diagramme ↔ Coolify (lecture seule) | aucune |
| `sauvegardes-sync` | Databasus, Zerobyte, Healthchecks alignés sur `jobs.yaml` | `apply`, `delete_orphans` (booléens ; simulation par défaut) |
| `depot-synchronisation` | met à jour le clone cloud-infra lu (`DepotService::sync_now`) | aucune |
| `confirmations-pull-request` | pull request des décisions « à confirmer » | aucune |
| `liens-coolify-pull-request` | pull request des liaisons `.coolify.yaml` (page Liens Coolify) | aucune |
| `deploiement` | **pipeline unique de déploiement** : change la version d'une application de `ressources.yaml` (écrit la variable dans Coolify, déclenche le déploiement, suit la santé) ; lancée par la page Applications (session opérateur) et par l'action `deployer` (jeton OIDC) | `ressource`, `valeur` (obligatoires, `valeur` contrôlée par le motif de la variable) ; `cle_idempotence` (obligatoire pour un workflow, refusée à l'interface), `rollback` (workflow seulement) |

Page **Applications** : un changement de version est la tâche `deploiement` (entrées contrôlées avant la ligne : alias connu, valeur conforme au motif). La pipeline `deploiement-application` a été fusionnée dans `deploiement` : la migration SQLite 9 rattache l'historique existant au nouveau nom ; `trigger.kind` (`manual` ou `github`) distingue l'origine.
Elle réutilise le `DeploymentService` du proxy : même verrou par ressource (un déploiement actif à la fois, GitHub ou interface), même suivi Coolify et même critère de
santé ; le déploiement n'a pas de seconde ligne d'historique (ses traces sont recopiées dans la tâche). Le répartiteur n'exécute qu'une tâche de déploiement à la fois par ressource.
Le service de déploiement est donc construit avant le répartiteur (`main.rs`), l'écoute GitHub n'étant servie qu'ensuite.

**Tout ce qui s'exécute est une tâche**, une pipeline par action, y compris ce que lancent les workflows GitHub (voir la section suivante) : il n'existe plus
d'endpoint d'exécution à part (`/v1/*`, `/api/sauvegardes/sync`, `/api/confirmations/pull-request`, `/api/depot/synchroniser`,
`/api/pipelines/{id}/runs`, `/api/runs*`). Seuls restent directs : la décision de confirmation (`PUT /api/confirmations/decision`) et le brouillon `.coolify`
(`PUT /api/conformite/coolify/brouillon`), qui ne font qu'écrire un choix de l'utilisateur dans la base sans effet de bord externe, et `POST /api/depot/webhook`,
appelé par GitHub avec une signature HMAC (sans session) et qui ne fait lui-même que soumettre la tâche `depot-synchronisation`. Les lectures (`GET`) restent des vues.

| Route | Rôle requis | Usage |
|---|---|---|
| `GET /healthz` | aucun | version |
| `GET /auth/login`, `/auth/callback`, `POST /auth/logout` | aucun | OIDC code + PKCE S256 ; connexion automatique : l'interface redirige elle-même vers `/auth/login?next=<page>` sur 401 (`next` : chemin relatif sûr, gardé dans le cookie `deployer_next` 10 min) ; échec → `/?auth_error=<code>` et carte « Se connecter » (pas de boucle) |
| `GET /api/me` | session | identité (dont `picture`, URL https de l'avatar, nullable) et rôle |
| `GET /api/pipelines` | viewer | pipelines lançables, avec leurs entrées (`name`, `kind`, `required`, `description`) : l'interface en fait une fiche par pipeline, avec un corps d'exemple de `POST /api/tasks` |
| `POST /api/tasks` | operator (viewer pour `applications-lecture` et `sauvegardes-lecture`) | soumission (202 + id), en-tête `X-Requested-With: deployer` |
| `GET /api/tasks` | viewer | **recherche** : filtres `pipeline` (type de tâche, liste), `exclure`, `statut`, `ressource`, `origine`, `acteur`, `depuis`/`avant`, tri (`tri`, `ordre`), pagination (`limit`, `offset`), `avec=resultat` ; réponse `{total, limit, offset, taches}`, sans les traces. Source de tout historique de l'interface |
| `GET /api/tasks/{id}` | viewer | exécution complète : entrées reçues (`params`, sans secret), origine (`trigger`), traces (info, avertissements, erreurs), étapes (le workflow), rapport, constats |
| `GET /api/tasks/{id}/result` | viewer | **202** tant qu'elle tourne, **200** une fois finie (réussie ou échouée : champ `statut`) avec `resume`, `resultat`, `constats` |
| `GET /api/diagram` | viewer | diagramme, catalogue, constats du dernier rapport |

Un refus constaté pendant l'exécution (conflit, GitHub indisponible…) fait échouer la tâche : le résultat porte alors `resultat.erreur {code, statut, message}` avec
le code HTTP historique, et le rapport un constat d'erreur. Le front suit `POST /api/tasks` puis `GET /api/tasks/{id}/result`.

**Pages sans route d'état.** Les routes `GET /api/applications`, `/api/crons` et `/api/sauvegardes` n'existent plus. Ce qui y était *historique* se lit dans la recherche de tâches ; ce qui y était *état courant* est produit par une tâche de lecture :

| Page | Historique (`GET /api/tasks`) | État courant (tâche de lecture, rôle lecteur) |
|---|---|---|
| Applications | `pipeline=deploiement` (le dernier changement par application : `ressource=<alias>&limit=1`) | `applications-lecture` : applications de `ressources.yaml`, version lue dans Coolify, liens ; `actif: false` + `raison` si le fichier manque |
| Crons | `pipeline=crons-synchronisation&avec=resultat` : le résultat enregistré porte `rapport` (éléments, avertissements, échecs), sans URL de ping | aucun : les crons n'ont pas d'état hors de leurs synchronisations (le planning vit dans Healthchecks) |
| Sauvegardes | `pipeline=sauvegardes-sync&avec=resultat` : le résultat est l'opération (éléments, échecs) | `sauvegardes-lecture` : jobs de `jobs.yaml`, état Databasus/Zerobyte, checks Healthchecks, orphelins |

Une pipeline de lecture (`Pipeline::open_to_viewers`) est ouverte au rôle lecteur, n'écrit rien et peut tourner en plusieurs exemplaires (`parallel_key`). Chaque lecture laisse une ligne dans les tâches : les historiques l'écartent avec `exclure=applications-lecture,sauvegardes-lecture`. La recherche parcourt en mémoire les 10 000 exécutions les plus récentes (rétention de 90 jours).

**Tâches parentes et enfants.** Une tâche lancée par une autre (l'analyse des images lance un scan par image) porte `parent_id` (colonne `runs.parent_id`, migration 15, posée par `RunService::submit_child`). `GET /api/tasks` masque les tâches enfants par défaut ; `enfants=oui` les inclut, un filtre `pipeline` aussi, et `parent=<id>` liste les enfants d'une tâche. L'interface les montre dans le flow du parent (sous-flux « Tâches enfants »), dans sa synthèse (liste) et, côté enfant, par un lien vers le parent dans l'en-tête.

Le contrat complet (création, lecture, résultat, entrées de chaque pipeline, exemples) est dans `rust/web/src/openapi.json`, servi sur `/api/openapi.json` et
`/api/docs`.

## Tâches des workflows GitHub (écoute `DEPLOY_LISTEN`)

Le port exposé à GitHub (8081) sert les mêmes routes de tâches que l'interface, mais authentifiées par le **jeton OIDC de GitHub Actions** (RS256, JWKS en cache,
`iss`, `aud`, `exp`/`nbf` ±60 s, `repository_owner_id` de confiance) et non par la session Keycloak : `GET /healthz`, `GET /api/pipelines`, `POST /api/tasks`,
`GET /api/tasks/{id}` et `GET /api/tasks/{id}/result`. Rien d'autre n'y est servi. Chaque pipeline porte une **audience** : une session ne lance que les pipelines
de l'interface, un jeton GitHub que celles des workflows (403 `non_autorise` sinon) ; seule `deploiement` sert les deux publics (admission différente : revendications OIDC et liste blanche pour un workflow, motif de la variable pour la session). Un jeton ne lit que les tâches lancées par son dépôt (404 sinon).

| Pipeline (workflow GitHub) | Action | Entrées | Exclusion |
|---|---|---|---|
| `deploiement` | écrit la variable de la ressource, déclenche Coolify, suit jusqu'à la santé | `ressource`, `valeur`, `cle_idempotence`, `rollback` | par ressource |
| `deploiement-retour-arriere` | rétablit l'ancienne valeur d'un déploiement | `id` (le `deploiement_id` du résultat) | par ressource |
| `sauvegardes-synchronisation` | Databasus, Zerobyte, Healthchecks alignés sur un plan résolu | `commit`, `dry_run`, `supprimer_orphelins`, `plan` | une à la fois |
| `traefik-synchronisation` | écrit les fichiers dynamiques Traefik par cible | `commit`, `cibles` | verrou `traefik` |
| `traefik-restauration` | restaure une entrée de l'historique d'une cible | `cible`, `entree` | verrou `traefik` |
| `traefik-proxy` | met à jour le compose du conteneur Traefik (pas un proxy HTTP : c'est le reverse proxy qu'on redéploie) | `commit`, `configurations` | verrou `traefik` |
| `deblocage-ressource` | libère le verrou d'une ressource et interrompt la tâche qui le tient (opérateur, confirmation dans l'interface) | `ressource` | par ressource |
| `crons-synchronisation` | crée, met à jour et purge les checks Healthchecks d'une ressource | `commit`, `dry_run`, `supprimer_orphelins`, `plan` | par ressource |

Les entrées inconnues sont refusées (422) et jamais ignorées. Les droits (revendications du jeton épinglées par ressource ou par volet, liste blanche), la limitation de
débit et l'audit sont appliqués à l'admission, avant la ligne d'exécution. Le résultat conserve le corps de l'ancienne opération sous `resultat` (`etat`, `cibles`,
`rapport`…), si bien que les scripts des actions (`scripts/*.sh`) ne changent que de transport : `POST /api/tasks`, puis `GET /api/tasks/{id}/result` jusqu'à `200`.
Corps limités à 768 Kio au total, puis 8 Ko pour un déploiement, 512 Kio pour les sauvegardes et Traefik, 64 Kio pour les crons.

### Redéploiement du deployer par lui-même

Le deployer reconnaît sa propre ressource Coolify par `COOLIFY_RESOURCE_UUID` (injectée par Coolify ; à défaut, le nom du conteneur `COOLIFY_CONTAINER_NAME` contient l'uuid). Aucune variable nouvelle : le compose du deployer doit seulement laisser passer `COOLIFY_RESOURCE_UUID` dans l'environnement du conteneur.

1. Avant tout appel d'écriture à Coolify, la tâche enregistre un **point de reprise** (`resume_json` de la ligne `runs` : type `redeploiement`, étape `declenche`, ressource, version attendue, échéance) avec un instantané des étapes et traces.
2. Le déploiement tue le processus. La ligne reste `running` avec son point de reprise.
3. Au démarrage, `RunService::resume_pending` reprend ces tâches : lecture de `/healthz` du nouveau processus (version attendue, `v` initial ignoré), suivi du déploiement Coolify, puis conclusion en succès ou en échec (cause tracée, étape « Reprise après redéploiement ») jusqu'à l'échéance. Le rapport est celui du déploiement ordinaire.
4. Toute autre tâche `running` trouvée au démarrage passe à l'état **`interrupted`** (cause : « le service a redémarré … sans conclure la tâche »), avec les étapes déjà connues. Les instantanés périodiques (20 s) conservent traces et étapes même après un `kill -9` ; un arrêt propre (SIGTERM, Ctrl-C) interrompt les tâches vivantes avant de sortir, sauf celles qui ont un point de reprise.
5. L'action GitHub tolère la coupure de l'API (nouvelle tentative avec délai, journal « gateway injoignable » puis « répond de nouveau ») et lit le résultat final ; `interrupted` est traité comme un échec.

Schéma SQLite : migration 0008 (statut `interrupted`, colonne `resume_json`). L'interface affiche « Interrompue » et « Reprise en attente » (page d'une exécution).

### Verrous de déploiement

Le verrou d'une ressource est l'enregistrement non terminé du déploiement (24 h au plus). Il porte l'identifiant de la tâche (`tache`). Il est libéré :
- automatiquement quand la tâche porteuse se termine (succès, échec ou interruption) et au démarrage pour les verrous orphelins (tâche absente ou finie) ;
- à la main par la pipeline `deblocage-ressource` (bouton « Débloquer » de la page Applications et de la page de la tâche, opérateur uniquement, avec confirmation) : la tâche vivante est interrompue, son enregistrement conclu en échec, et l'opération est tracée comme une tâche.

Un 409 `deja_en_cours` nomme la tâche qui tient la ressource (lien `/runs/<id>`) et son ancienneté. `applications-lecture` expose `verrou` (déploiement, tâche, depuis, acteur, statut) et la page Applications l'affiche.

## Déploiement (`deploiement`, `deploiement-retour-arriere`)

Mêmes règles que l'ancien `deploy-gateway` Go : mêmes codes d'erreur JSON (`code` + `message`), mêmes variables d'environnement, même `ressources.yaml` (version 1).

Règles : champs inconnus refusés, un déploiement actif par ressource, limitation de débit par dépôt et par ressource, état d'idempotence conservé 24 h (table `deploy_state` de la base SQLite), journal d'audit sans jeton. Statuts du déploiement dans le résultat : `en_attente`, `en_cours`, `termine`, `echec`, `annule`, `delai_depasse`, `restaure`.

Chaque déploiement est une exécution de l'historique de l'interface (déclencheur `github` + dépôt), avec ses traces et un rapport.

Variables : `DEPLOY_LISTEN`, `DEPLOY_STATE_DIR`, `DEPLOY_OIDC_ISSUER`, `DEPLOY_OIDC_JWKS_URL`, `DEPLOY_OIDC_AUDIENCE`, `DEPLOY_OWNER_ID` / `DEPLOY_OWNER_IDS` (obligatoire), `DEPLOY_COOLIFY_ENVS_PATH`, `DEPLOY_RATE_REPO`, `DEPLOY_RATE_RESSOURCE`, `DEPLOY_SANTE_GRACE`, `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN`, et facultativement `COOLIFY_<NOM>_PUBLIC_URL` (adresse publique de Coolify pour les liens de l'interface ; les appels API gardent `COOLIFY_<NOM>_URL`, VPN ou réseau Docker ; repli sur `_URL` si absente).

Démarrage : `deployer-web serve` (défaut), un seul processus : interface et API sur `DEPLOYER_LISTEN` (8080), et, si le dépôt lu contient `src/project/deployer/config/ressources.yaml`, l'écoute GitHub sur son propre port (`DEPLOY_LISTEN`, 8081 par défaut) : l'interface reste derrière le VPN, l'écoute GitHub est exposée. Le sous-commande `gateway` n'existe plus.

Sous-commandes : `valider <ressources.yaml>`, `diagnostic <alias> [ressources.yaml]` (lecture seule de Coolify), `valider-sauvegardes`, `sync-sauvegardes`, `diagnostic-sauvegardes`, `valider-crons`, `ecrire-crons` (voir ci-dessous), `sante` (sonde `/healthz` sur `DEPLOY_LISTEN`), `version`.

## Sauvegardes (tâche `sauvegardes-synchronisation` et commandes locales)

- **Domaine** (`domain/src/backups/`) : `plan` (plan résolu, `Plan::check` pour un plan reçu), `jobs` (`jobs.yaml` v2 strict, durées, sources), `compose` (lecture minimale d'un compose : réseaux, alias, ports, environnement, montages), `lien` (`.coolify.yaml`), `resolve` (`analyze` : plan, verrou des ports de passerelle, diagnostics), `generate` (verrou, `serve.json`, contrôle inverse de `BACKUPS.md`), `depot` (port de lecture du dépôt, `MemDepot` pour les tests). Aucun accès disque.
- **Application** (`application/src/backups/`) : ports Databasus, Healthchecks, Zerobyte, lecture des variables Coolify ; `synchronize` (idempotent, simulation par défaut) ; `BackupManager` (une opération à la fois, clé d'idempotence, délai).
- **Adaptateurs** : clients HTTP (`databasus_http`, `healthchecks_http`, `zerobyte_http`), `FsDepot` (lecture du dépôt cloud-infra).
- **Tâches** : `sauvegardes-synchronisation` (workflow GitHub, plan ≤ 512 Kio) ; depuis l'interface, `sauvegardes-sync` relit `jobs.yaml` du dépôt (`apply`, `delete_orphans`, simulation par défaut).
- **Commandes** : `valider-sauvegardes <jobs.yaml> --depot <cloud-infra> [--secrets] [--plan f] [--generer]`, `sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--dry-run=false] [--supprimer-orphelins] [--rapport f]`, `diagnostic-sauvegardes [ressources.yaml]`. Les tests de résolution réutilisent le dépôt de test Go (`legacy-go/internal/sauvegardes/testdata`).

## Traefik (tâches `traefik-*`, binaire `traefik-writer`)

- **Domaine** (`domain::traefik`) : lot de fichiers dynamiques (`Batch`, JSON `fichiers` en base64, 32 fichiers, 64 Kio par fichier, 256 Kio au total, clés privées refusées, certificats PEM contrôlés, références `/traefik/dynamic/…` vérifiées), `TraefikConfig` (`traefik.yaml`, claims épinglés pour les volets fichiers et proxy), `ProxyConfig` (compose du proxy).
- **Application** (`application::traefik`) : `TraefikManager` (synchronisation, restauration, mise à jour du proxy avec retour arrière, verrou global à bail persisté dans `<état>/traefik.lock`, reprise des services `traefik-sync-*` orphelins au démarrage), port `TraefikCoolify` (adaptateur `HttpCoolifyDeployer`, double en mémoire `FakeTraefikCoolify` qui exécute le vrai `FsWriter`).
- **Tâches** : `traefik-synchronisation`, `traefik-restauration`, `traefik-proxy` (corps ≤ 512 Kio, 202/403/409/422/429) ; l'état se lit dans `GET /api/traefik` (interface).
- **Configuration** : `traefik.yaml` est lu dans le dépôt lu (`src/project/deployer/config/`), sans variable pour le désigner ; `DEPLOY_TRAEFIK_COOLIFY` (équipe Coolify, avec `COOLIFY_<NOM>_URL` / `_TOKEN`) active le volet.
- **Binaire `traefik-writer`** (crate `traefik-writer`, remplace `legacy-go/cmd/traefik-writer`) : exécuté dans le service Coolify éphémère ; `appliquer`, `restaurer <id>`, `lister`, `version`, variables `CIBLE`, `HISTORIQUE`, `HISTORIQUE_MAX`, `FICHIERS_B64` ; dernière ligne de stdout = résultat JSON.

## Crons (tâche `crons-synchronisation` et commandes locales)

- **Domaine** (`domain::crons`) : `crons.yaml` strict (`CronsFile`), validation (`validate`, expression cinq champs, durées `1h30m`/`2j`, fuseaux IANA, chemins properties/dotenv/yaml), `Plan` avec empreinte sha256 (JSON canonique identique à celui du Go) et `Plan::check` (revalidation complète côté gateway), `targets` (valeurs à écrire par destination), éditeur de fichiers (`apply_writes` : properties, dotenv, yaml ; édition minimale, idempotente). Les sorties de l'éditeur sont comparées aux fichiers `legacy-go/internal/editeur/testdata/*.golden` du Go.
- **Application** (`application::crons`) : `synchronize` (upsert par slug, reprise par UUID, pause, purge bornée par les deux tags de propriété, gardes plan vide / plus de la moitié) et `CronsManager` (une synchronisation par ressource, 20 opérations gardées en mémoire, URL de ping réservées au dépôt qui a lancé la demande).
- **Adaptateurs** : `adapters::crons_fs` (confinement sous la racine du dépôt, liens symboliques compris, écriture conservant les droits).
- **Tâche** : `crons-synchronisation` (plan ≤ 64 Kio, simulation par défaut, 202/403/409/422/429), enregistrée dès qu'une ressource a un bloc `crons` et que `sauvegardes` fournit les URL Healthchecks ; clé `HC_API_KEY_<NAMESPACE>` dans l'environnement de la gateway.
- **Commandes** : `valider-crons <crons.yaml> [--racine d] [--ressource a] [--maximum n] [--plan f]`, `ecrire-crons <crons.yaml> --reponse r.json [--racine d] [--sortie f]` (n'affiche jamais les valeurs écrites).

## Stockage SQLite

Runs, traces, rapports **et** état d'idempotence du proxy de déploiement sont dans une seule base SQLite (`DEPLOYER_DB_PATH`, défaut `$DEPLOYER_DATA_DIR/deployer.db`, soit `/data/deployer.db` dans l'image). Adaptateurs : `SqliteRunStore` (port `RunStore`) et `SqliteDeployStateStore` (port `DeployStateStore`) sur une `SqliteDb` (rusqlite `bundled`, une connexion protégée par un verrou, appels asynchrones via `spawn_blocking`). `MemRunStore` reste pour les tests.

- **Pragmas** : WAL, `foreign_keys=ON`, `busy_timeout=10s`, `synchronous=NORMAL`.
- **Modèle** : `runs` (id, pipeline, déclencheur, statut, `started_at`, `finished_at`, rapport JSON), `run_events` (une ligne par trace, `ON DELETE CASCADE`), `deploy_state` (une ligne : le document JSON d'idempotence), `imports` (sources JSON déjà importées), `schema_migrations`. Dates en RFC 3339 UTC à 9 décimales (l'ordre du texte est l'ordre chronologique). Index sur `started_at` et sur `(pipeline, started_at)`.
- **Migrations** : fichiers `adapters/migrations/NNNN_nom.sql` embarqués par `include_str!`, appliqués au démarrage dans l'ordre, dans une transaction `EXCLUSIVE` qui relit la version (deux processus qui migrent en même temps : le second attend puis constate que tout est fait), version inscrite dans `schema_migrations`. Une base plus récente que l'application est refusée. Pour changer le schéma : ajouter le fichier suivant et l'entrée de `MIGRATIONS`, jamais modifier une migration publiée.
- **Rétention** : `DEPLOYER_RETENTION_DAYS` (défaut 90) pour les runs, purge au démarrage puis chaque jour ; l'état des déploiements est gardé 24 h.
- **Importation** : au premier démarrage, `runs/*.json` et `etat.json` des anciens dossiers (`DEPLOYER_DATA_DIR`, `DEPLOYER_DATA_DIR/deploy`, `DEPLOY_STATE_DIR`) sont importés une fois (table `imports`) ; les fichiers ne sont ni modifiés ni supprimés, un run déjà en base n'est pas écrasé. La base est `DEPLOYER_DB_PATH` (défaut `$DEPLOYER_DATA_DIR/deployer.db`).
- **Sauvegarde** : copie cohérente avec `sqlite3 deployer.db ".backup /data/sauvegarde/deployer.db"` (ou `VACUUM INTO`, aussi exposé par `SqliteDb::backup_to`) **avant** la sauvegarde de fichiers du volume ; copier le seul fichier `deployer.db` pendant que le service écrit n'est pas fiable (WAL). Voir [SQLITE-CLOUD-INFRA.md](SQLITE-CLOUD-INFRA.md).

### Base SQLite et reprise

Un seul processus ouvre `deployer.db` (dossier `/app-data/deployer` monté en lecture-écriture ; jamais `:ro`, jamais un système de fichiers réseau : le WAL a besoin de `-shm`). Les mécanismes ci-dessous, conçus quand l'interface et le proxy étaient deux processus, restent valables (rolling update de Coolify : deux conteneurs se chevauchent brièvement sur le même dossier).

| Sujet | Mécanisme |
|---|---|
| Accès concurrent | WAL (lecture pendant écriture), `busy_timeout` 10 s, écritures en transactions courtes `IMMEDIATE`, migrations en `EXCLUSIVE` avec relecture de la version ; une base plus récente que le binaire est refusée (« mettre l'application à jour ») |
| Propriétaire | colonne `instance` (`deployer` ou `DEPLOYER_INSTANCE`) sur `runs` et `operations` |
| Signe de vie | tâche de fond toutes les 20 s : `updated_at` des lignes « en cours » du processus (`touch_alive`) ; `RunService` enregistre aussi le run dès son démarrage |
| Interruption | une ligne « en cours » sans signe de vie depuis plus de 2 min est **présentée** interrompue (`echec`, trace « reprise ») par les lecteurs, sans être réécrite |
| Reprise au démarrage | un processus ne fait échouer que **ses** lignes (`recover_own` pour les runs ; les gestionnaires Traefik, crons et sauvegardes ignorent les opérations d'une autre instance via `is_foreign`) |
| Vues de l'interface | les gestionnaires en mémoire servent `/api/traefik` ; sans eux, la base (`OperationStore::load_view`) |
| Verrous « une opération à la fois » | par ressource de déploiement, Traefik et crons : un seul processus (le proxy) les exécute, le verrou en mémoire (et `traefik.lock` sur disque) suffit. **Sauvegardes** : l'interface et le proxy peuvent lancer une synchronisation chacun ; verrou inter-processus à bail dans la table `locks` (`LOCK_BACKUPS`, transaction `IMMEDIATE`, bail = délai de la synchronisation + 2 min, repris s'il expire), refus « une synchronisation est déjà en cours (… tenu par « gateway ») » |
| Purge | les deux processus purgent (idempotent) ; la rétention est celle de chacun |

Limites connues : l'état d'idempotence des déploiements (`deploy_state`, une ligne) n'est écrit que par le proxy ; ne pas lancer deux proxies sur le même dossier (limitation de débit et verrous par ressource sont en mémoire). Tests : `adapters/tests/sqlite_multiprocess.rs` (deux connexions sur un fichier : migration concurrente, lecture pendant écriture, opération et run visibles de l'autre côté, interruption détectée sans réécriture, reprise limitée à ses lignes, verrous), `web/tests/api_shared.rs` (l'API de l'interface montre ce que le proxy a écrit).

## Modèle de traces

`Run { id, pipeline, trigger{kind, actor}, status, started_at, finished_at, params, events[{at, level, step, message}], report{summary, steps[], findings[], result} }`.
`trigger.kind` : `manual` (interface), `github` (proxy), `schedule`. `params` : entrées validées de la tâche, jamais de secret. `events` : traces `debug`, `info`, `warn`,
`error`. `report.steps` est le workflow (étapes chronométrées et leurs éléments), `report.findings` les constats, `report.result` le résultat structuré (lien de la pull
request, révision…). Un run en cours est lisible en direct (l'interface l'interroge toutes les secondes) puis persisté dans SQLite.
Statut `failed` si l'exécution échoue ou si le rapport contient une erreur.

## Sécurité

- Accès via le VPN Headscale (domaine `private-app`), puis OIDC Keycloak : `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `OIDC_REDIRECT_URL`.
- Rôles par groupes (revendication `groups`) : `DEPLOYER_VIEWER_GROUPS`, `DEPLOYER_OPERATOR_GROUPS` (défauts `deployer-viewers`, `deployer-admins`).
- Jeton d'identité vérifié : RS256 seul, JWKS, `iss`, `aud`, `exp`, `nonce`. Cookie de session opaque, `HttpOnly`, `SameSite=Lax`, `Secure` en HTTPS ; état de connexion à usage unique.
- Le dépôt cloud-infra est monté en lecture seule (`CLOUD_INFRA_DIR`) ; l'API Coolify n'est appelée qu'en GET.
- `DEPLOYER_AUTH_DEV=1` désactive l'authentification : développement local uniquement.
- En ce mode seulement, Swagger UI est servi sur `/api/docs` (spécification : `/api/openapi.json`, écrite à la main dans `rust/web/src/openapi.json`) ; ces routes n'existent pas avec OIDC. Ouvrir `/auth/login` d'abord pour obtenir la session ; l'interface charge Swagger UI depuis unpkg.

## Un seul mode de lancement

`deployer-web serve` lance, dans le même processus : l'interface, `/api/*` (dont l'API des tâches), `/auth/*` sur `DEPLOYER_LISTEN` (8080) et, si
le dépôt lu contient `ressources.yaml`, l'écoute GitHub (tâches des workflows) sur `DEPLOY_LISTEN` (8081). Les deux écoutes restent séparées parce que l'interface est
derrière le VPN alors que le proxy est exposé à GitHub (deux domaines, deux routeurs Traefik, une seule stack).

| Sert | Écoute | Exige |
|---|---|---|
| interface, `/api/*`, `/auth/*`, Swagger (en dev) | `DEPLOYER_LISTEN` (8080) | `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_REDIRECT_URL` (ou `DEPLOYER_AUTH_DEV=1`) |
| écoute GitHub (`/api/tasks` : déploiements, crons, Traefik, sauvegardes) | `DEPLOY_LISTEN` (8081) | `ressources.yaml` du dépôt lu, `DEPLOY_OWNER_IDS`, `COOLIFY_<NOM>_URL` / `_TOKEN` ; absent = proxy désactivé |

`DEPLOYER_MODE` et le sous-commande `gateway` sont supprimés : les définir est refusé au démarrage (code 2, message explicite), pour qu'une ancienne stack ne démarre pas
autrement qu'annoncé. La sonde `deployer-web sante` (HEALTHCHECK de l'image) vise `DEPLOYER_LISTEN`. Tests : `web/tests/modes.rs` (vrai binaire : refus de l'ancienne
variable, un seul processus qui sert interface, proxy et API des tâches, tâche soumise puis résultat relu).

## Lecture du dépôt : synchronisation à la demande (sans sidecar)

Arbitrage : le service lit un clone de cloud-infra, qu'il tient lui-même à jour. Un sidecar `git-sync` interrogeait le dépôt toutes les 2 minutes (bruit, jeton en plus, aucun
webhook entrant en v4). La synchronisation est donc un port (`RepoSync`) appelé à la demande : `DepotService::sync_now()` est appelé par la seule pipeline `depot-synchronisation` : le bouton, le webhook (origine `github`), le minuteur (origine `timer`) et `POST /api/tasks`
soumettent tous cette tâche au répartiteur, donc chaque synchronisation a son exécution, ses traces et son rapport dans l'historique (une synchronisation déjà en cours dispense d'en lancer une autre).
Seul le premier clone, au démarrage (avant la base), appelle l'adaptateur directement. L'adaptateur `GitCloneSync` (`adapters/src/git_clone_sync.rs`) fait un `git fetch --depth 1` en lecture seule dans un dépôt nu, extrait la
révision dans `worktrees/<sha>` et bascule le lien relatif `current` par `rename` (atomique) ; au plus une synchronisation à la fois, deux worktrees conservés. Déclencheurs : démarrage,
bouton, `POST /api/depot/webhook` (signature HMAC-SHA256 de GitHub, 202 immédiat, seule route sans session), minuteur de secours lent (15 min). Le jeton part dans un en-tête via
l'environnement du processus git et est masqué dans toute erreur. Le bouton « Synchroniser maintenant » appelle `POST /api/tasks` (`depot-synchronisation`). L'âge affiché est celui de la dernière synchronisation réussie (`age_source: synchronisation`), à défaut la date du commit lu. L'ancien relais HTTP (`DEPLOY_GITSYNC_URL`) a été supprimé.
Variables : `docs/rust/BASCULE.md`.

## Configuration

Synchronisation Traefik (mêmes variables que le Go, `build_traefik` dans `rust/web/src/gateway_config.rs`) :

| Variable | Rôle | Défaut / obligation |
|---|---|---|
| `DEPLOY_TRAEFIK_COOLIFY` | nom de la paire `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN` (jeton de l'équipe qui voit les deux serveurs) | active les tâches `traefik-*` avec `traefik.yaml` du dépôt lu (absent ou invalide : volet inactif, le service démarre) ; prod : `INFRA` |

`CLOUD_INFRA_DIR`, `DEPLOYER_DATA_DIR`, `DEPLOYER_DB_PATH`, `DEPLOYER_RETENTION_DAYS`, `DEPLOYER_WEB_DIST`, `DEPLOYER_LISTEN`, `COOLIFY_<EQUIPE>_URL` / `COOLIFY_<EQUIPE>_TOKEN` (équipes nommées dans les `.coolify.yaml`).

## Feuille de route

1. (fait) Lecture du dépôt, cohérence, traces, interface, diagrammes, OIDC.
2. (fait) Proxy de déploiement GitHub (OIDC GitHub Actions, `ressources.yaml`) : port `CoolifyDeployer`, runs `deploiement`. Les blocs `sauvegardes` et `crons` de `ressources.yaml` sont interprétés aux étapes 3 et 5.
3. (fait) Synchronisations sauvegardes (Databasus, Zerobyte, Healthchecks) et commandes associées.
4. (fait) Stockage SQLite.
5. (fait) Traefik (synchronisation, restauration, mise à jour du proxy, `traefik-writer`), crons (validation, synchronisation Healthchecks, éditeur de fichiers). Reste : interface web pour Traefik et les crons.
6. Suppression de `legacy-go/`, regroupement des actions dans `actions/`.

## Développer en local

Dans le devcontainer, `DEPLOYER_AUTH_DEV=1` est déjà défini et le dépôt voisin `../cloud-infra` est monté en lecture seule sur `/cloud-infra` (il doit exister à côté de ce dépôt, sinon le conteneur ne démarre pas).

- API : `cargo run -p deployer-web` depuis `rust/` (écoute sur le port 8080).
- Front : `npm run dev` dans `web/` (port 5173, proxy vers l'API) ; `npm run build` produit `web/dist`, servi par l'API.
- Swagger : <http://localhost:8080/api/docs> (mode développement uniquement).

### Consulter les entrées d'une pipeline (interface)

Aucun endpoint dédié : les deux vues lisent les routes existantes.

- **Page de la tâche** (`/runs/{id}`, panneau « Entrées ») : `params` de `GET /api/tasks/{id}` (clé, type, valeur), validées côté interface par les mêmes règles que `validate_inputs` (entrée inconnue, requise absente, mauvais type), avec l'origine (`trigger.kind` et `trigger.actor`). Le serveur n'enregistre jamais de secret ; par précaution, l'interface masque aussi toute clé qui ressemble à un secret (`token`, `secret`, `password`, `api_key`…).
- **Page Pipelines** (`/pipelines`, plus sur le tableau de bord) : chaque carte porte une fiche dépliable « Entrées » (nom, type `kind`, obligatoire, description, lue dans `inputs` de `GET /api/pipelines`) et un corps d'exemple de `POST /api/tasks` copiable (entrées obligatoires seulement). Les pipelines à entrées obligatoires, sans bouton « Lancer » ici, ont leur propre section.
- Limite : `InputSpec` ne déclare ni motif/format ni valeur par défaut ; ces précisions restent dans `description`.

## Interface : tableau de bord, pipelines, exécutions

Trois écrans, tous alimentés par les routes existantes (aucun agrégat côté serveur).

- **Pipelines** (`/pipelines`) : les pipelines de `GET /api/pipelines`, leur fiche d'entrées et le lancement (opérateur) ; chaque carte renvoie vers son historique (`/executions?pipeline=…`).
- **Exécutions** (`/executions`) : la recherche de tâches `GET /api/tasks`. Filtres : pipeline, état (plusieurs, OU), origine, acteur, ressource, période (1 h, 24 h, 7 j, 30 j, tout, ou dates précises, jour de fin inclus), recherche texte (`q`), tri, taille de page et pagination. **Tout l'état est dans l'URL** (`pipeline`, `statut`, `origine`, `acteur`, `ressource`, `q`, `periode` ou `depuis`/`avant`, `tri`, `ordre`, `page`, `taille`, `lectures`) : copier l'adresse (bouton « Copier le lien ») partage la vue ; une valeur inconnue dans l'URL est ignorée. Les lectures périodiques d'état (`applications-lecture`, `sauvegardes-lecture`) sont écartées sauf case « Lectures d'état ». Une période prédéfinie est relative à l'instant de l'affichage.
- **Tableau de bord** (`/`) : bilan sur 24 h ou 7 j (`?fenetre=7j`) : réussites, échecs, interrompues, en cours, durée médiane (tâches réussies ou en échec) et histogramme horaire ; santé (service, clone cloud-infra, Coolify) ; verrous de déploiement (tâche `applications-lecture`, bouton « Débloquer » pour l'opérateur) ; alertes à traiter (échecs et interruptions de 24 h, clone périmé, éléments à confirmer, liens Coolify manquants ou incohérents, corrections en brouillon) ; tâches en cours rafraîchies toutes les 2 s ; activité par pipeline sur 7 jours ; accès rapides ; dernières exécutions. Chaque carte charge ses données seule et affiche sa propre erreur (`erreur-<carte>`) : une source en panne ou une réponse de forme inattendue n'emporte pas la page (un `ErrorBoundary` par carte, plus celui de la page).
- Limite : le bilan lit au plus les 200 tâches les plus récentes des 7 jours (`limit` maximal de `GET /api/tasks`) ; au-delà, l'écran l'indique et les chiffres portent sur cet échantillon.

Nouveau critère de `GET /api/tasks` : `q`, recherche texte sans casse dans l'identifiant, le type, l'auteur, la ressource et le résumé de la tâche (documenté dans `openapi.json`).

## Avatar OIDC

`identity.picture` vient de la revendication `picture` du jeton d'identité, sinon de l'endpoint `userinfo` (meilleur effort, sujet vérifié). Seules les URL `https://` sont conservées. Keycloak n'émet pas cette revendication par défaut : ajouter au client un mapper « User Attribute » (attribut `picture`, claim `picture`, ID token et userinfo activés). L'interface affiche l'image dans le rond de couleur du rôle et retombe sur les initiales si elle ne charge pas. Aucune CSP n'est posée par le déployeur ; si Caddy en ajoute une, `img-src` doit autoriser l'hôte de l'avatar.
