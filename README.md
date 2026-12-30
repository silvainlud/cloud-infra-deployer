# cloud-infra-deployer

Documentation destinée aux utilisateurs :

- [Guide utilisateur](docs/utilisateurs/README.md)
- [Mettre en place les GitHub Actions](docs/utilisateurs/actions/installation.md)
- [Liste des actions disponibles](docs/utilisateurs/actions/README.md)

Documentation technique et historique : [docs/rust/](docs/rust/)

Déploiement de projets GitHub vers Coolify **sans exposer l'API Coolify** :

- une **gateway** (service Rust `deployer-web`, historiquement le proxy Go `deploy-gateway`) dont l'écoute GitHub n'expose que l'API de tâches : `POST /api/tasks` (`{"pipeline": "deploiement", "params": …}`), `GET /api/tasks/{id}` et `GET /api/tasks/{id}/result` ; chaque action (déploiement, retour arrière, sauvegardes, Traefik, crons) est une pipeline (voir `docs/rust/CONCEPTION.md` et `/api/docs`),
  valide le jeton **OIDC GitHub Actions**, et ne travaille que sur les ressources listées dans `deploy/ressources.yaml`
  (dépôt `cloud-infra`) ;
- une **composite action** réutilisable qui met à jour une variable (un tag d'image), déclenche le déploiement, déclare un
  **GitHub Deployment**, publie un **rapport** et exécute un **healthcheck** facultatif.

La spécification de référence est `docs/specs/deploiement-github.md` du dépôt `cloud-infra`.

## Utiliser l'action

> **Chemins changés en v2** : toutes les actions sont dans `actions/` (`actions/deployer`, `actions/crons`, `actions/sauvegardes`, `actions/traefik`, `actions/traefik-proxy`). Les dépôts qui appellent l'ancien chemin (`…/cloud-infra-deployer@v1`, `…/crons@v1`) doivent passer à `…/actions/<nom>@v2`.

```yaml
jobs:
  deployer:
    runs-on: ubuntu-latest
    environment: production
    permissions: { id-token: write, deployments: write, contents: read }
    steps:
      - uses: silvainlud/cloud-infra-deployer/actions/deployer@v2   # épingler un tag ou un SHA, jamais main
        with:
          ressource: riftbound-api
          valeur: ${{ needs.build.outputs.tag }}
          environnement: production
          healthcheck: true
          healthcheck_url: https://api.example.org/version
          healthcheck_jsonpath: $.version      # facultatif : sans lui, seul le code HTTP est validé
```

Entrées, sorties et défauts : voir [`actions/deployer/action.yml`](actions/deployer/action.yml). Points à connaître :

- `url_proxy` vaut `https://api.deploy.project.silvain.eu` par défaut (HTTPS obligatoire, sauf `localhost` en test).
- le **nom de la variable n'est jamais fourni par l'appelant** : il est déclaré dans `ressources.yaml`.
- `rollback: true` restaure l'ancienne valeur en cas d'échec (déploiement ou healthcheck) ; les migrations de données ne sont pas annulées.
- `commenter: true` publie un commentaire de PR unique et mis à jour (permission `pull-requests: write`).
- `environnement` doit correspondre au claim OIDC `environment` : le job appelant déclare `environment:`.
- JSONPath accepté : `$.a.b`, `$.a[0].b` (sous-ensemble, traduit en `jq`). Opérateurs : `egal`, `regex`, `existe`.
- Dépendances sur le runner : `bash`, `curl`, `jq`. Aucune action tierce.

### Actions Traefik (`traefik/` et `traefik-proxy/`)

Les actions `traefik/` (fichiers dynamiques) et `traefik-proxy/` (compose du proxy) annoncent chaque sous-étape dans un groupe
repliable avec un émoji (🔎 préparation, 📦 cible, 🔐 jeton, 🚀 envoi, ⏳ attente, ✅ / ❌ résultat). Elles n'affichent ni jeton ni
contenu de fichier. À la fin, elles écrivent un résumé, **même en cas d'échec**, puis l'envoient en artefact (`actions/upload-artifact`,
seule action tierce utilisée, officielle GitHub) :

| | `traefik/` | `traefik-proxy/` |
|---|---|---|
| Fichiers | `traefik-sync-summary.md` et `.json` | `traefik-proxy-summary.md` et `.json` |
| Entrée `nom-artefact` (défaut) | `traefik-sync-resume` | `traefik-proxy-resume` |
| Sortie `summary-dir` | `${{ runner.temp }}/traefik-sync-summary` | `${{ runner.temp }}/traefik-proxy-summary` |

- `nom-artefact` : nom de l'artefact ; vide = pas d'envoi (le résumé reste dans le résumé du job). Conservation : 30 jours.
- `summary-dir` : dossier des deux fichiers, pour un usage dans une étape suivante.
- Le JSON reprend la réponse complète de la gateway et ajoute `commit`, `workflow`, `run_url` (et `etape` / `message` si l'exécution
  s'est arrêtée avant la réponse finale).

### Exemple de sortie

Chaque phase est un **groupe repliable** du journal GitHub, avec émojis, annotations `::notice::` / `::error::` / `::warning::`
(jetons masqués) et un récapitulatif des étapes en fin de log, repris dans le résumé du job :

```text
▸ 🚀 Création du Deployment GitHub
     ✅ Deployment #8708581376 créé (environnement production, ref abc1234, production=true)
▸ 🔎 Préparation et validation des entrées
     📦 Ressource : riftbound-api · 🌍 production · 🏷️ 1.4.2 · 📡 https://api.deploy.project.silvain.eu
▸ 🔐 Jeton OIDC et 📡 demande au proxy
     ✅ accepté (HTTP 202) : déploiement dep_…, ancienne valeur 1.0.0
▸ ⏳ Déploiement Coolify en cours
     ⏳ [00:12] en_cours · santé Coolify : running:healthy
     ✅ déploiement terminé · santé Coolify : running:healthy · commit abc1234
▸ 🩺 Healthcheck de donnée
     🩺 tentative 1/30 : HTTP 200, valeur lue « 1.4.2 » ✅
✅ riftbound-api déployé en 00:34 (1.4.2)

━━━━━━━━━━━━━━━━ 📝 Récapitulatif ━━━━━━━━━━━━━━━━
  🔎 Préparation                 ✅ ok               00:00
  📡 Demande au proxy            ✅ acceptée         00:01
  ⏳ Déploiement Coolify         ✅ terminé          00:27
  🩺 Healthcheck                 ✅ 1 tentative(s)   00:00
  ✅ Déploiement réussi en 00:34 : riftbound-api → 1.4.2
```

En cas d'échec, la cause lisible (code HTTP, code d'erreur du proxy ou extrait du corps) est affichée en `::error::❌ …`.

Le jeton OIDC (durée de vie courte) est redemandé à chaque appel au proxy et masqué dans les journaux.

## Proxy

Sous-commandes de l'image `ghcr.io/silvainlud/cloud-infra-deployer:<tag>` (privée, tag exact) :

| Commande | Rôle |
|---|---|
| `serve [fichier]` | démarre le proxy ; le fichier en argument est prioritaire sur `DEPLOY_RESSOURCES_FILE` ; refuse de démarrer si `ressources.yaml` est absent ou invalide. `DEPLOY_OWNER_ID` et `COOLIFY_<NOM>_*` restent obligatoires : en local, utiliser `make dev` puis `make run` |
| `valider <fichier>` | valide `ressources.yaml` ; utilisée par la CI de cloud-infra |
| `diagnostic <alias> [fichier]` | **lecture seule** : interroge Coolify pour la ressource (application puis variables) et affiche code HTTP et cause probable, sans jamais afficher le jeton. Même variables `COOLIFY_<NOM>_*` que `serve` |
| `sante` | sonde `/healthz` en local (HEALTHCHECK du conteneur) |

### Configuration (variables d'environnement)

| Variable | Défaut | Rôle |
|---|---|---|
| `DEPLOY_LISTEN` | `:8080` | adresse d'écoute |
| `DEPLOY_RESSOURCES_FILE` | `/config/ressources.yaml` | fichier d'autorisation |
| `DEPLOY_STATE_DIR` | (vide : mémoire seule) | volume d'état (idempotence, déploiements, 24 h) |
| `DEPLOY_OIDC_ISSUER` | `https://token.actions.githubusercontent.com` | émetteur attendu |
| `DEPLOY_OIDC_JWKS_URL` | `<émetteur>/.well-known/jwks` | clés publiques |
| `DEPLOY_OIDC_AUDIENCE` | `deploy-gateway` | audience attendue |
| `DEPLOY_OWNER_ID` / `DEPLOY_OWNER_IDS` | **au moins un** | `repository_owner_id` acceptés : ids GitHub numériques, `DEPLOY_OWNER_IDS` est une liste séparée par des virgules ; les deux variables se cumulent. Ex. `37145433,362718870` (compte `silvainlud` + organisation `Silvain-EU-Riftbound-Tracker`). Id d'une organisation : `gh api orgs/<org> --jq .id` |
| `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN` | **obligatoires** | un couple par serveur du fichier (`serveurs.<x>.coolify: NOM`) |
| `DEPLOY_COOLIFY_ENVS_PATH` | `/api/v1/applications/{uuid}/envs` | route des variables (à confirmer selon la version de Coolify) |
| `DEPLOY_SANTE_GRACE` | `30` | secondes après la fin du déploiement Coolify au-delà desquelles `running:starting` / `running:unknown` valent succès (voir ci-dessous) |
| `DEPLOY_RATE_REPO` / `DEPLOY_RATE_RESSOURCE` | `20` / `10` | requêtes par minute et par dépôt / par ressource |
| `DEPLOY_GITHUB_TOKEN`, `DEPLOY_GITHUB_REPO`, `DEPLOY_GITHUB_BASE_BRANCH`, `DEPLOY_GITHUB_API_URL` | (jeton absent) / `silvainlud/cloud-infra` / `main` / `https://api.github.com` | onglet Confirmations de l'interface : pull request sur cloud-infra, voir [docs/rust/CONFIRMATIONS.md](docs/rust/CONFIRMATIONS.md) |

### Pourquoi un jeton est refusé (journal d'audit)

Le client reçoit toujours `401 jeton_invalide` (ou `403 non_autorise`), mais le champ `detail` du journal d'audit donne la raison
exacte, sans jamais contenir le jeton : jeton absent ou sans `Bearer`, format, algorithme ou `kid`, clé inconnue, signature, émetteur
(attendu / obtenu), audience (attendue / obtenue), expiré ou pas encore valide (avec l'heure du serveur), `repository_owner_id`
non autorisé (obtenu, dépôt, acceptés), puis pour le 403 : alias inconnu, dépôt non listé, ref ou environnement non autorisés.
Si le JWKS de GitHub est injoignable (réseau, DNS, certificats), le proxy répond `503 service_indisponible` (réessayé par l'action)
et journalise l'erreur réseau. Au démarrage il journalise la configuration OIDC effective et sonde le JWKS.

### Critère de fin d'un déploiement (`termine`)

Le proxy lit le déploiement Coolify (`queued`, `in_progress`, `finished`, `failed`, `cancelled-by-user`) puis, une fois `finished`,
l'état de l'application :

| État Coolify de l'application | Décision |
|---|---|
| `running:healthy` | `termine` tout de suite |
| `running:starting`, `running:unknown` (healthcheck lent ou absent) | `termine` après `DEPLOY_SANTE_GRACE` s : l'application tourne, et le **healthcheck HTTP de l'action**, avec ses essais, confirme la santé réelle |
| `running:unhealthy`, `exited`, `restarting`… | on attend (le conteneur peut se rétablir) jusqu'à `delai_sante` après la fin du déploiement, puis `delai_depasse` |

Le résultat de la tâche de déploiement (`GET /api/tasks/{id}/result`, champ `resultat`) expose `etat_coolify` (statut brut du déploiement) et `sante` (état brut de l'application) ; à l'expiration
(`delai_deploiement`, `delai_sante`, ou `delai` de l'action) le message `erreur` cite le dernier état observé. L'action n'exécute
son healthcheck HTTP qu'une fois `termine` déclaré.

### Auto-redéploiement de la gateway

Le workflow `release.yml` redéploie la gateway avec sa propre action (job `redeployer`, versions stables seulement, environnement
`production`) : ressource `deploy-gateway`, valeur = la version publiée. Pendant le remplacement du conteneur, Traefik répond
`404` : l'entrée `tolerer_coupure: 'true'` traite alors ce `404` (en plus des `502`-`504` et des erreurs réseau) comme une coupure
transitoire et continue d'attendre. `GET /healthz` expose la version en cours (`{"version": "..."}`) : l'action la compare à la
version attendue (`healthcheck_jsonpath: $.version`) pour confirmer que le nouveau conteneur sert bien le trafic.

### Sécurité (résumé)

Signature RS256 vérifiée sur le JWKS GitHub (cache, rechargement limité), `iss`, `aud`, `exp`/`nbf` (tolérance 60 s),
`repository_owner_id`, puis liste blanche **dépôt × ref × environnement** par ressource (refs par défaut `main`/`master`).
Refus uniforme `403` (alias inconnu ou non autorisé), valeur validée par la regex ancrée de la variable, corps limité à 8 Ko,
champs inconnus refusés, un déploiement actif par ressource, limitation de débit, clé d'idempotence, journal d'audit JSON sans
jeton. Les jetons Coolify ne sont jamais journalisés ni renvoyés.

## Sauvegardes (Databasus, Zerobyte + Healthchecks.io)

`jobs.yaml` (cloud-infra, `src/data2/backups/jobs.yaml`, **format v2** : `jobs.database` + `jobs.files`) décrit les sauvegardes ; la gateway configure **Databasus v3.67.1** côté Go, **v3.86.0** côté Rust (API `/api/v1`),
**Zerobyte v0.47.1** (API `/api/v1`, clé `x-api-key`) et **Healthchecks.io v5.0.3** (API v3) pour qu'ils y correspondent. Un fichier v1 est refusé avec un message de migration. Personne ne l'appelle à la main : l'action `sauvegardes/` l'enchaîne.
Spécification : `cloud-infra/docs/specs/sauvegardes.md` (format v2, Zerobyte, risques) et `databasus-sync.md` (Databasus, historique).

| Commande | Rôle |
|---|---|
| `valider-sauvegardes <jobs.yaml> --depot <cloud-infra>` | valide le schéma strict et la cohérence avec les compose (réseau, alias, ports, moteur, base) et BACKUPS.md ; `--secrets` vérifie la présence des variables d'environnement ; `--plan <fichier>` écrit le plan résolu (sans secret) ; `--generer` écrit `jobs.lock.yaml` (ports de passerelle) et le `serve.json` Tailscale |
| `sync-sauvegardes <jobs.yaml> --depot <cloud-infra>` | réconcilie Databasus et Healthchecks (idempotent). **Simulation par défaut** (`--dry-run=true`) ; `--dry-run=false` écrit ; `--supprimer-orphelins` ; `--rapport <fichier>`. Variables `DATABASUS_URL`, `ZEROBYTE_URL`, `HC_URL` |
| `diagnostic-sauvegardes [ressources.yaml]` | lectures seules : variables Coolify lisibles et, si `zerobyte_url` est défini, API Zerobyte (`ZEROBYTE_API_KEY`) |

Rapport : `créé` / `mis à jour` / `inchangé` / `orphelin` (présent côté outil, absent de `jobs.yaml`). **Rien n'est jamais supprimé dans Databasus** ;
côté Healthchecks, seuls les checks portant le tag `cloud-infra-deployer` sont supprimés, et seulement avec `--supprimer-orphelins` hors simulation.

### Via la gateway

Tâche `sauvegardes-synchronisation` (`POST /api/tasks`, puis `GET /api/tasks/{id}/result`) : le client envoie le **plan résolu** (contrôlé : bornes, jeux de caractères)
et non des URL ; celles de Databasus, de Healthchecks et du domaine de ping viennent uniquement de la section `sauvegardes:` de `ressources.yaml`.
Jeton OIDC GitHub, liste blanche dépôt × ref × environnement × workflow, namespaces autorisés, une opération à la fois (`409` + `Retry-After`),
journal d'audit sans secret.

```yaml
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [main]
  environnements: [production]
  workflows: [.github/workflows/sauvegardes.yml]
  namespaces: [silvain-eu, multimedia]     # seuls ces namespaces (donc leurs secrets) sont traités
  databasus_url: https://databasus.data2.silvain.eu
  zerobyte_url: https://zerobyte.data2.silvain.eu    # facultative sans job `files`
  healthchecks_url: https://healthcheck.data2.silvain.eu
  healthchecks_ping_url: https://ping.healthcheck.data2.silvain.eu/ping/
  delai_minutes: 15
```

Dans le workflow appelant : `uses: silvainlud/cloud-infra-deployer/actions/sauvegardes@v2` (`jobs`, `depot`, `appliquer`, `supprimer_orphelins`,
`url_proxy`, `audience`) ; le résumé Markdown/JSON est ajouté au résumé du job et déposé en artefact, même en cas d'échec.

### Jobs `files` (Zerobyte)

- `jobs.files.<clé>` : `nom`, `namespace`, `sources` (liste de `<serveur>/<stack>#<service>:<chemin conteneur>`), `cron`, `retention` (jamais vide), `check`, `stockage`, `agent`, `avant: sqlite|garage-meta`, `a_chaud`, `exclure`, `actif`. Les chemins ne sont jamais saisis : le deployer lit le bind mount du compose, déduit le chemin hôte puis celui vu par Zerobyte (`/mnt/hdd`, `/mnt/app-data`, `/mnt/app`) ; un volume nommé est refusé.
- Plusieurs sources = **une seule tâche** (un planning, un cron, un check) sur une même racine de disque (sinon « scindez le job »). Un volume Zerobyte `cloud-infra/<local|machine>/<racine>` par racine ; `includePaths` relatifs.
- Objets créés : dépôt restic S3 (nom = stockage ; jamais modifié ni supprimé), volumes, destinations « generic » `cloud-infra/ping-<slug>/ok`, `/fail` et `/start` (ping Healthchecks ; `/start` par défaut, `ping: { debut: false }` pour le retirer, jamais par un webhook pre), plannings nommés d'après le `nom` du job (sans namespace ; collision avec un planning non géré : erreur, ou `[OLD]` avec `ZEROBYTE_RETIRER_ANCIENS`). Upsert par nom, rapport créé / mis à jour / inchangé / orphelin ; suppression des seuls objets portant la marque `cloud-infra/` (avec `--supprimer-orphelins`, hors simulation).
- **`defauts` par type** : à la racine seulement `stockage` (unique, partagé) et `fuseau` (fuseau des jobs `files`, = `TZ` de Zerobyte) ; `defauts.database` (`fuseau` : `UTC` seul accepté, `mode`, `compte_lecture_seule`, `retention`, `check`) pour `jobs.database`, `defauts.files` (`retention`, `check`, `ping`) pour `jobs.files`. L'ancien agencement (clés database à plat, `defauts.fichiers`, `stockage` sous `database`/`files`) est refusé avec la correction à faire (le format reste `version: 2`).
- **Compression** : `stockages.<nom>.compression` (`off`/`auto`/`max`, défaut `auto`) règle le dépôt restic de Zerobyte ; sur un dépôt existant de ce nom, seul `compressionMode` est mis à jour (jamais config, secrets ni nom) ; les dépôts d'un autre nom ne sont jamais touchés.
- **Migration `ZEROBYTE_RETIRER_ANCIENS`** (défaut `false`, exige `ZEROBYTE_CREER_PLANNINGS=true`, agit seulement à l'application) : les plannings non gérés sont privés de leurs notifications, désactivés et renommés `[OLD] <nom>` ; leurs destinations de notification devenues inutiles sont supprimées ; aucun planning, dépôt, volume ni snapshot supprimé ; idempotent ; simulation par défaut.
- **Interrupteur `ZEROBYTE_CREER_PLANNINGS`** (variable de la gateway, défaut `false`, valeurs `true`/`false`, autre = erreur) : à `false`, seuls le dépôt restic et les checks Healthchecks des jobs `files` sont synchronisés ; aucun volume, planning, destination ni suppression côté Zerobyte, et le rapport liste « plannings non créés (…) » avec ce qui serait créé. À `true` : synchronisation complète.
- Le cron est lu par Zerobyte dans le fuseau de son conteneur (`TZ`) : **pas de conversion UTC** (erreur si `TZ` ≠ `defauts.fuseau`). Les `tags` de l'API ne sont pas conservés par Zerobyte 0.47.1.
- **Un bucket par outil** : `stockages.<nom>.buckets: { database, files }` (Zerobyte n'a pas de préfixe S3 et occupe la racine du sien) ; identiques, absents ou `A_FOURNIR`/`A_CONFIRMER` = erreur, aucun dépôt Zerobyte créé sans `files`, ni dans le bucket d'un stockage Databasus. Ancien `bucket` à plat refusé. Clés S3 communes aux deux buckets (`S3_<STOCKAGE>_ACCESS_KEY` / `_SECRET_KEY`). Dépôt restic déjà initialisé dans le bucket : `ZEROBYTE_ADOPTER_DEPOT_EXISTANT` (défaut false, même mot de passe exigé), jamais de suppression.
- Avertissements : copie à chaud d'un répertoire de base (`a_chaud`), agent absent (`project/backups-agent`), sidecar d'instantané absent (`avant:` refusé ; `actif: false` en attendant).
- `sauvegardes.zerobyte_url` de `ressources.yaml` (jamais dans la requête) ; secrets `ZEROBYTE_API_KEY` et `RESTIC_<STOCKAGE>_PASSWORD` (à conserver aussi hors machine) ; faux serveur de test : `legacy-go/internal/fakezerobyte`. Rien n'a été exécuté contre un vrai Zerobyte : voir « Points à tester en conditions réelles » dans `docs/specs/sauvegardes.md`.

### Secrets (variables d'environnement de la gateway uniquement)

| Variable | Rôle |
|---|---|
| `DATABASUS_EMAIL`, `DATABASUS_PASSWORD` | compte technique Databasus (administrateur de l'instance, sans 2FA ni Turnstile) |
| `HC_API_KEY_<NS>` | clé d'API (lecture/écriture) du projet Healthchecks du namespace. Pas de clé de ping : le webhook utilise l'uuid du check |
| `S3_<STOCKAGE>_ACCESS_KEY`, `S3_<STOCKAGE>_SECRET_KEY` | stockage S3 (la partie non sensible est dans `jobs.yaml`), partagé par Databasus et Zerobyte |
| `ZEROBYTE_API_KEY` | clé d'API Zerobyte (jobs `files`), créée à la main dans l'interface |
| `RESTIC_<STOCKAGE>_PASSWORD` | mot de passe du dépôt restic de Zerobyte pour ce stockage (chiffre les snapshots) |
| `DBADMIN_<JOB>_USER`, `DBADMIN_<JOB>_PASSWORD` | **repli facultatif** : compte administrateur de la base. Normalement inutile : la gateway le lit dans Coolify (ci-dessous). S'ils sont définis tous les deux, ils priment |

Aucun secret n'apparaît dans les journaux, rapports, plans ni messages d'erreur.

### Choix de conception

- `base:` (nom de la base à sauvegarder) : **obligatoire pour MongoDB**, facultatif pour PostgreSQL (défaut `postgres`, avec un avertissement si le compose indique un autre nom : `POSTGRES_DB`, `MONGO_INITDB_DATABASE` ou `POSTGRES_USER`). Un job sauvegarde **une** base (Databasus en déclare une par entrée) : deux bases d'un même serveur = deux jobs, même `source`, crons décalés.
- Namespaces explicites : `databasus.workspace` (nom exact du workspace, créé s'il manque ; défaut `nom`) et `healthchecks.projet` (nom du projet, **documentation** : l'API Healthchecks ne le lit pas, le projet est celui de la clé d'API). `valider-sauvegardes` affiche une ligne par namespace avec les variables attendues (`HC_API_KEY_<NS>`, présente ou absentes avec `--secrets`, jamais la valeur) et **échoue** si elle n'est pas déclarée dans l'`environment` du service de la gateway (`deployer:` dans `jobs.yaml`, défaut `project/deploy-gateway`, service `deploy-gateway`) : sans cette déclaration, Coolify ne la transmettrait pas.
- `healthchecks.projet_id` (UUID du projet Healthchecks, facultatif et validé) : affiché dans le rapport, les journaux et le résumé GitHub, avec le lien `<site>/projects/<uuid>/checks/` quand le site est connu (`healthchecks_site_url` dans la section `sauvegardes:` de `ressources.yaml`, ou `HC_SITE_URL` en local). **L'API Healthchecks v3 n'expose pas l'identifiant du projet** : il ne permet donc pas de vérifier que la clé d'API appartient à ce projet, seulement d'afficher le lien et de repérer une erreur de copie.
- **Canaux par identifiant** : `healthchecks.canaux` accepte `{ id: <uuid>, type: email }` (champ `id` de `GET /api/v3/channels/`, prioritaire sur le nom, qui devient facultatif) ; l'intégration e-mail est créée à la main dans le projet Healthchecks, l'adresse n'est jamais dans le dépôt, les journaux ni le résumé (seul « 🔔 canal email (5dff4735…) » apparaît). La synchronisation vérifie que l'id existe dans le projet du namespace (« canal <id> introuvable dans le projet : clé API du mauvais projet ? ») et que son type correspond, puis le rattache à chaque check (`channels`, jamais `*`), de façon idempotente ; un même id dans deux namespaces est refusé à la validation. En simulation : « rattacherait le canal (…) ».
- Alertes Healthchecks (e-mail) : `healthchecks.canaux` du namespace et `check.canaux` du job sont **facultatifs** pour l'instant (rattachement prévu dans un second temps). Clé absente : le check est créé sans intégration et les canaux d'un check existant ne sont pas touchés ; `canaux: []` explicite : les canaux du check sont retirés ; liste renseignée (`{ nom: <nom exact>, type: email }`, surcharge par job) : appariement par **nom exact ET type** via `GET /api/v3/channels/`, échec **sans créer de check** si l'intégration est absente, ambiguë ou d'un autre type, avec la marche à suivre (projet → *Integrations* → *Add Integration* → *Email*, puis nom exact). Sans canal, un avertissement « aucun canal d'alerte : les échecs ne seront pas notifiés » apparaît à la validation, dans les journaux et le résumé, sans faire échouer la validation.
- **Ce que l'API Healthchecks ne permet pas** : créer une intégration, la renommer, lire l'adresse e-mail ou son état de vérification (`GET /api/v3/channels/` ne renvoie que `id`, `name`, `kind`). L'adresse reste donc dans Healthchecks (aucune adresse dans le dépôt) ; une adresse autre que celle du compte exige de cliquer le lien de vérification reçu. Option non implémentée : créer l'intégration par `manage.py shell` sur l'instance (`Channel.objects.create(project=…, kind="email", name=…, value=json.dumps({"value": adresse, "up": True, "down": True}), email_verified=True)`), à n'utiliser que si la vérification par lien est impraticable ; `email_verified` doit alors être fixé à la main.
- Notifiers Databasus : un webhook de ping par job (`ping-<slug>`), créé dans le workspace du namespace et lié à la base ; pas d'autres notifiers (e-mail, Slack…) côté Databasus : les alertes passent par Healthchecks. Rien n'est supprimé dans Databasus (les notifiers orphelins ne sont que signalés).
- **Fuseau des cron** : Databasus lit ses cron en **UTC** (quel que soit le `TZ` de son conteneur) : les `cron` de `jobs.database` s'écrivent en UTC (`defauts.database.fuseau: UTC`, seule valeur acceptée, erreur sinon). **Aucune conversion** : le même cron (UTC) va à Databasus et à Healthchecks (`tz=UTC`, sans heure d'été) ; l'UI Sauvegardes affiche le fuseau de chaque job. La comparaison avec la configuration Databasus existante est une égalité de chaînes sur l'expression : aucun écart fantôme dû au fuseau. `defauts.fuseau` (ex. `Europe/Paris`) ne concerne que les jobs `files` : Zerobyte lit ses cron dans le `TZ` de son conteneur, check Healthchecks dans ce même fuseau (suit l'heure d'été).
- Base Databasus nommée comme le job ; notifier webhook `ping-<slug>` qui appelle `<ping>/<uuid du check>` (uuid renvoyé par Healthchecks à la création ou à la lecture du check ; la clé de ping n'est pas utilisée). Healthchecks traite cette URL comme celle par slug (mêmes filtres POST, mots-clés succès/échec). L'uuid est stable tant que le check existe ; un check recréé change d'uuid et le webhook est mis à jour à la synchronisation suivante ; check Healthchecks « Sauvegarde <job> »
  filtré sur le corps (`Backup completed` / `Backup failed`).
- Chiffrement `ENCRYPTED` (AES-256-GCM ; la clé maître est le fichier `secret.key` du volume de données de Databasus, `/databasus-data`, sauvegardé par Zerobyte : **sans elle les dumps sont inexploitables, la conserver aussi hors de la machine**), `sslMode` désactivé, rétention GFS plus valeurs neutres `period`/`count` : à confirmer (voir « Points à confirmer »).
- Préfixe S3 `<préfixe>/<namespace>` (figé à la création côté Databasus) ; `stockages.<nom>.path_style` (défaut **true** : style path, jamais virtual-hosted) → champ Databasus `isVirtualHostedStyle` = `!path_style` ; `path_style: false` active explicitement le virtual-hosted. Un stockage existant dont le style diffère est mis à jour à la synchronisation (idempotent).
- Compte en lecture seule : créé uniquement à la création de la base ou si son adresse change (le mot de passe n'est renvoyé qu'une fois).
- Adresses : aucune dans `jobs.yaml` ; déduites des compose. Les bases d'un autre serveur passent par la passerelle Tailscale
  (ports attribués dès 5440, stables via `jobs.lock.yaml`, `serve.json` existant préservé, redirections non gérées conservées avec avertissement).
- Pas de dépendance à l'opérateur Kubernetes tiers archivé.

### Comptes administrateurs des bases : lus dans Coolify

Aucun secret de base à saisir. Pour chaque job, `valider-sauvegardes` / `sync-sauvegardes` retrouvent la ressource Coolify de la stack de la `source` dans le fichier de liaison **`.coolify.yaml`** (écrit par un outil local interactif, sans secret ; schéma : [docs/schemas/coolify-lien.schema.json](docs/schemas/coolify-lien.schema.json), exemple : [docs/exemples/coolify-lien.yaml](docs/exemples/coolify-lien.yaml)). Le fichier se trouve dans `src/<serveur>/<stack>/` (clé `.`) ou dans un dossier parent d'une famille de sous-stacks (`src/data2/keycloak/.coolify.yaml`, clés `database` et `keycloak`) ; fichier absent ou sans entrée pour la stack : erreur « lancez l'outil local de liaison Coolify ». Le plan transmis à la gateway contient l'uuid, le type et le serveur de la ressource, jamais de valeur.

La gateway ne lit une ressource que si son uuid figure, avec le même serveur et le même type, dans la liste blanche **`sauvegardes.ressources`** de `ressources.yaml` (alias libre) ; seules les variables nommées dans `variables:` sont lues (jeton Coolify du serveur, `COOLIFY_<NOM>_URL/_TOKEN`, déjà configuré) :

```yaml
sauvegardes:
  ressources:
    keycloak-db:  { serveur: data2, uuid: <uuid de .coolify.yaml>, type: service, variables: [POSTGRES_PASSWORD, KEYCLOAK_DB_PASSWORD] }
    keycloak-app: { serveur: data2, uuid: <uuid>, type: service, variables: [KC_DB_USERNAME] }
```

Résolution par convention selon le moteur, première variable présente : PostgreSQL utilisateur `POSTGRES_USER`, `DB_USERNAME`, `KC_DB_USERNAME`, `PGUSER` ; mot de passe `POSTGRES_PASSWORD`, `DB_PASSWORD`, `KC_DB_PASSWORD`, `PGPASSWORD` ; MongoDB `MONGO_INITDB_ROOT_USERNAME` / `MONGO_INITDB_ROOT_PASSWORD`. Quand le compose écrit `POSTGRES_PASSWORD: ${KEYCLOAK_DB_PASSWORD:?}`, la variable référencée (`KEYCLOAK_DB_PASSWORD`, celle qui existe dans Coolify) est essayée d'abord. Un utilisateur non secret écrit en clair dans le dépôt (`stack.env`, compose) ou le défaut `postgres` sert de repli quand Coolify n'a aucune variable d'utilisateur. Surcharge facultative par job : `identifiants: { utilisateur: VAR, mot_de_passe: VAR, aussi: [data2/keycloak/keycloak] }` (`aussi` : stacks sœurs, par ex. celle qui porte `KC_DB_USERNAME`). Le rapport indique, sans valeur, la variable utilisée (« utilisateur ← KC_DB_USERNAME (ressource keycloak-app) »). Deux jobs d'une même ressource (Riftbound) lisent les mêmes identifiants. Erreurs explicites : ressource absente de la liste blanche, variable introuvable, valeur vide ou masquée (jeton sans `read:sensitive`).

Droits : le jeton Coolify de l'équipe de la ressource doit pouvoir **lire** les variables, y compris sensibles (`read:sensitive`), ce qui élargit ce que la gateway peut voir ; la liste blanche (uuid + noms de variables) borne l'usage, mais un jeton dédié en lecture seule est préférable. **Non vérifié ici** (pas d'instance Coolify) : les routes `/api/v1/applications/{uuid}/envs` et `/api/v1/services/{uuid}/envs`, la forme du masquage ; le type `database` n'est pas lisible.

### À tester sur de vraies instances (non faits ici)

Le contrat Databasus est figé par des fixtures et un faux serveur validé contre l'OpenAPI de la v3.67.1 (côté Rust : v3.86.0, voir `docs/rust/PARITE.md` et `docs/rust/SAUVEGARDES-LOCAL.md`) ; aucune instance réelle n'a été contactée.
À vérifier : le corps exact du webhook (mots-clés lus dans le code source de Databasus), la création réelle d'un compte limité,
l'accès de Databasus à la passerelle Tailscale, `path_style` sur S3 Infomaniak, le compte technique sans 2FA, l'API Healthchecks en production.

### Décalage de versions action / gateway

L'action envoie le plan produit par SA version du deployer (`@v2`) ; la gateway le décode avec la sienne. Un champ inconnu de la gateway (plan plus récent) est **ignoré avec un avertissement dans les journaux** (`⚠️ champs inconnus ignorés`, liste des champs, version de la gateway) au lieu de refuser toute la synchronisation ; le plan est de toute façon revalidé champ par champ. Une syntaxe invalide, un type inattendu ou un corps de plus de 512 Ko (413) sont refusés avec la cause utile (nom du champ ou position, jamais de valeur) dans la réponse et l'erreur complète dans les journaux. Mettez la gateway à jour **avant** de publier l'action qui envoie de nouveaux champs : un champ ignoré peut changer le comportement (ex. `cron_local`, `projet_id`).

### Hôte des passerelles : IP tailnet, jamais un nom

Databasus (réseau Docker, DNS `127.0.0.11`) ne résout pas les noms MagicDNS : `lookup git-db on 127.0.0.11:53: no such host` (`database_connection_failed`). Pour les jobs `via: <passerelle>`, le deployer fournit donc à Databasus l'**adresse IP tailnet** du nœud : `passerelles.<nom>.ip_cle` désigne une entrée de la section `noeuds` de `commun/headscale/ips-tailnet.yaml` (source unique des IP). Validation : IP présente (`A_FOURNIR` fait échouer avec un message explicite), IPv4 dans `100.64.0.0/10`, distincte des IP des serveurs et des autres nœuds. La gateway n'accepte comme hôte de passerelle qu'une telle IP, et journalise `hote_port` à chaque base envoyée à Databasus. Sans `ip_cle`, repli par nom (avertissement) : le conteneur Databasus doit alors le résoudre, par exemple `extra_hosts: ["git-db:<IP>"]`.

### Résumé de l'action `sauvegardes/`

Le résumé (résumé du job GitHub et artefact `sauvegardes-sync-resume`, même Markdown) est **groupé** pour se lire d'un coup d'œil : verdict et mode en tête (🧪 simulation `appliquer: false` ou ✍️ appliqué, jobs OK/échec, durée, commit, opération) ; **À traiter** (erreurs regroupées par cause avec l'action à mener, avertissements regroupés par type : « 8 jobs : aucun canal d'alerte » au lieu d'une ligne par job) ; **un bloc par namespace** (workspace Databasus, projet Healthchecks avec lien, tableau des jobs : source, accès, base, planning Paris/UTC, rétention, actions Databasus et Healthchecks) ; **Ce qui a changé** (ou « SERAIT fait » en simulation) groupé par type d'action ; **À savoir** (cron converti, compte existant) ; **Infrastructure** repliable (namespaces, stockage, passerelles, origine des identifiants). Rien de sensible. L'artefact JSON contient la même information structurée sous la clé `vue` (`entete`, `par_namespace`, `a_traiter`, `avertissements`, `notes`, `changements`, `identifiants_coolify`, `infrastructure`). Le rendu est fait par `scripts/sauvegardes-vue.jq` et `scripts/sauvegardes-resume.jq` (`scripts/sauvegardes-resume.sh`), testé par des golden files (`tests/golden/`) ; exemples : [simulation](docs/exemples/resume-simulation.md) et [erreurs](docs/exemples/resume-erreurs.md). Les journaux de fin d'exécution reprennent un récapitulatif groupé (📊).

### MongoDB (authSource) et comptes en lecture seule

- `auth_database` (jobs MongoDB, défaut `admin`) : base d'authentification ; l'utilisateur racine `MONGO_INITDB_ROOT_*` vit dans `admin`. Valeurs lues dans Coolify : espaces parasites retirés. Échec `AuthenticationFailed` : journal de la gateway avec authSource, utilisateur masqué (première lettre et longueur) et hôte:port ; message court de l'action avec la cause probable.
- `compte_lecture_seule: creer | utiliser_existant` (par job, défaut `defauts`) : `utiliser_existant` (ancien `aucun`) n'appelle pas la création de compte de Databasus et enregistre les identifiants Coolify tels quels, pour une réplique PostgreSQL en lecture seule (SQLSTATE 25006 : le message d'erreur indique cette option). La validation avertit à chaque emploi.

### Valeurs lues dans Coolify : références, `real_value`, guillemets

- L'API `/envs` renvoie `value` (telle que saisie) et `real_value` (résolue). La gateway préfère `real_value` quand elle est renseignée, ignore les entrées de prévisualisation et ne retire des guillemets englobants que pour une variable marquée multiligne ou littérale. Les journaux indiquent, sans valeur, la source (`value`/`real_value`), la longueur, la présence de caractères spéciaux et si une référence a été résolue.
- Une valeur qui est une **référence de variable partagée** (`{{team.X}}`, `{{project.X}}`, `{{environment.X}}`) est résolue quand Coolify ne l'a pas fait dans `real_value`, via l'API publique des variables partagées (`GET /team/envs`, `GET /projects/{uuid}/envs`, `GET /projects/{uuid}/environments/{env}/envs`). Il faut pour cela `projet` et `environnement` (uuid du `.coolify.yaml` de la stack) dans `sauvegardes.ressources.<ressource>` ; seules les variables nommées dans `variables` ou `variables_partagees` de la ressource sont lues ; profondeur maximale 3, cycles détectés ; le jeton de l'équipe doit avoir `read:sensitive`. **Le schéma de réponse de ces points d'accès n'est pas documenté** : la lecture suppose une liste d'objets `{key, value, real_value}` (à confirmer sur une vraie instance avec `diagnostic-sauvegardes`). Une référence non résolue (`${X}` compris) est refusée **avant tout appel Databasus**, avec le repli : une variable littérale propre à la ressource, nommée dans `variables` et dans `identifiants` du job. `deploy-gateway diagnostic-sauvegardes` indique pour chaque variable « littérale », « référence partagée résolue (portée …) » ou « référence NON résolue : cause », sans la valeur.
- MongoDB : `connexion_directe` (défaut `false`, comme la configuration saisie à la main qui fonctionne) règle « Connexion directe » de Databasus ; `auth_database` (défaut `admin`).

### Taille du corps des requêtes

La gateway borne le corps des requêtes : 8 Ko pour les déploiements, 512 Ko pour les tâches Traefik et sauvegardes, 64 Ko pour les crons (le corps de `POST /api/tasks` est borné à 768 Ko au total). Le plan de sauvegardes réel pèse environ 8,3 Ko (7 Ko pour les jobs) : il dépassait la limite globale de 8 Ko, qui coupait le corps avant celle du volet sauvegardes et provoquait un `HTTP 413` annonçant pourtant « limite 512 Ko ». Désormais le 413 indique la limite appliquée et la taille annoncée (journaux : `limite_octets`, `taille_annoncee_octets`), et l'action affiche la taille du plan envoyé. **Redéployer la gateway** (le correctif est côté gateway ; l'action seule ne suffit pas).

### Lecture des variables dans Coolify : équipe, repli, diagnostic

- Il y a **deux équipes Coolify**, `PROJECT` et `INFRA`, chacune avec son jeton (`COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN`). Chaque entrée de `sauvegardes.ressources` désigne l'équipe qui possède la ressource par `equipe: INFRA|PROJECT` (obligatoire ; l'ancien nom `coolify:` est accepté) : **le serveur n'a aucune importance** (`serveur:` est facultatif et indicatif, jamais utilisé pour choisir le jeton). L'équipe se lit dans `coolify:` du `.coolify.yaml` de la stack (`infra` → `INFRA`, `projet` → `PROJECT`). Avec le mauvais jeton, Coolify répond `404 Application not found`. Le nom d'équipe est insensible à la casse (`infra` → `INFRA`, `projet` → `PROJECT`). Au démarrage la gateway construit un client par équipe distincte de `sauvegardes.ressources` (variables `COOLIFY_<ÉQUIPE>_URL` / `_TOKEN` ; erreur de démarrage nommant les variables manquantes) et journalise les équipes disponibles (nom et hôte, jamais le jeton) ; une équipe inconnue à l'exécution donne « équipe X inconnue ; équipes disponibles : … ».
- Sur un 404, la gateway essaie l'autre type (application ↔ service) ; si la ressource répond ainsi, un avertissement des journaux demande de corriger `type:`. Sinon, une ligne `❌` des journaux (jamais dans l'action) donne l'équipe, l'hôte Coolify, la route essayée, le code, le message de Coolify et les causes probables (mauvais jeton/équipe, uuid mal copié, ressource `database` non lisible, jeton d'une autre équipe).
- Diagnostic local, sans valeur affichée : `deploy-gateway diagnostic-sauvegardes ressources.yaml` avec les `COOLIFY_<NOM>_URL` / `_TOKEN` locaux : pour chaque ressource, application puis service, existence de chaque variable, valeur masquée ou non.

### Répartition des checks Healthchecks (un projet par namespace)

- Chaque check est lu, créé et mis à jour avec la clé `HC_API_KEY_<NS>` du namespace de son job, jamais une autre (un test sur le faux Healthchecks à trois projets le verrouille). Le rapport, le résumé et les journaux donnent pour chaque check le namespace et le `projet_id` attendu, et pour chaque projet son lien et la liste des jobs.
- Un slug de check ne peut pas être partagé entre deux jobs, même de namespaces différents (erreur de validation).
- **Limite** : l'API d'un projet ne voit que ses propres checks ; un check de même slug créé dans un *autre* projet est invisible avec la clé du bon projet. Contrôle après synchronisation : avec la clé de chaque namespace, les checks marqués `cloud-infra-deployer` qui ne correspondent à aucun job de ce namespace sont signalés (⚠️ orphelin, ou « mal rangé » quand le slug appartient à un job d'un autre namespace) ; un check mal rangé n'est jamais supprimé automatiquement.

## Crons des dépôts applicatifs (Healthchecks)

Un dépôt applicatif déclare ses crons dans `.cloud-infra/crons.yaml` ([exemple](docs/exemples/crons.yaml)) ; l'action `crons/` envoie à la gateway un **plan résolu, sans secret ni destination**
(tâche `crons-synchronisation` : `POST /api/tasks`, puis `GET /api/tasks/{id}/result`, 64 Ko au plus), qui crée, met à jour et **purge** les checks du projet Healthchecks du namespace. La gateway revalide tout
(plan, empreinte `sha256`, bornes), construit elle-même les URL de ping depuis `sauvegardes.healthchecks_ping_url` et ne rend ces URL **qu'à l'appelant authentifié du même dépôt** (jamais dans les journaux, l'audit, le résumé ni l'artefact).
Spécification : `cloud-infra/docs/specs/crons-healthchecks.md`.

```yaml
# ressources.yaml : bloc facultatif d'une ressource ; absent = ce dépôt ne peut pas déclarer de crons
ressources:
  riftbound-batch:
    # … serveur, uuid, depots, environnements, variable
    crons:
      namespace: riftbound        # DOIT figurer dans sauvegardes.namespaces (HC_API_KEY_<NS> existe déjà)
      maximum: 20                 # défaut 20, au plus 200
      workflows: [.github/workflows/deploy.yml@refs/heads/main]   # facultatif : restreint job_workflow_ref
```

- **Marque d'appartenance** : tags `cloud-infra-crons` et `cron-source:<alias>` ; slug forcé `<ressource>-<clé>`. Seuls les checks portant les deux tags sont modifiés ou purgés ; un check de même slug sans la marque est une erreur (jamais écrasé). Les tags utilisateur commençant par `cloud-infra` ou `cron-source:` sont refusés. La synchronisation des sauvegardes ignore les checks `cloud-infra-crons`.
- **Purge** (`supprimer_orphelins`, vrai par défaut) : un cron retiré du fichier est supprimé. Gardes : jamais en simulation, refus d'un plan vide sauf `purge_complete: true`, refus de supprimer plus de la moitié des checks existants, aucune suppression si un cron est en échec. `actif: false` met en pause sans supprimer.
- **Reprise** (`adopter: <uuid>`) : reprend un check créé à la main (même UUID, donc même URL de ping et historique).
- **Canaux** : tous ceux du projet du namespace par défaut ; `canaux: [Email]` en choisit un sous-ensemble par nom.
- **Fuseau** : décrit celui dans lequel l'application s'exécute réellement ; il devient le `tz` du check et n'est écrit nulle part ailleurs (défaut `UTC`).

| Sous-commande | Rôle |
|---|---|
| `valider-crons <crons.yaml> --racine <dépôt> [--ressource alias] [--maximum n] [--plan plan.json]` | schéma strict, fuseaux, chemins, fichiers de destination existants et confinés au dépôt ; écrit le plan (sans secret). Utilisable seule dans la CI du dépôt applicatif |
| `ecrire-crons <crons.yaml> --racine <dépôt> --reponse <reponse.json> [--sortie sortie.json]` | écrit l'URL (ou l'UUID) de ping de la réponse de la gateway dans les fichiers de destination ; n'affiche jamais une valeur |

**Destinations** : fichiers du dépôt (5 au plus), au format `properties` (Spring), `dotenv` ou `yaml`, avec un chemin par cron (`app.job.prices.healthcheck-uuid`, `HC_PRICES`, `a.b[0].c`). L'édition (`legacy-go/internal/editeur`) est minimale et idempotente :
`properties` et `dotenv` remplacent la ligne de la clé (la dernière occurrence) ou l'ajoutent en fin de fichier ; une valeur Spring `${NOM:défaut}` voit seulement son défaut remplacé (la surcharge par variable d'environnement reste possible) ;
`yaml` remplace en place un scalaire sur une seule ligne, sinon ré-encode le document avec `yaml.v3` (commentaires et ordre conservés ; lignes vides et espaces avant les commentaires normalisés). Le fichier doit exister, rester dans le dépôt (liens symboliques sortants refusés) et faire 1 Mo au plus.

**Action** (`uses: silvainlud/cloud-infra-deployer/actions/crons@v2`, entrées `fichier`, `ressource`, `appliquer` (défaut `false` = simulation), `supprimer_orphelins`, `pr`, `github_token`, `url_proxy`, `audience`, `delai`, `nom-artefact` ; sorties `id`, `summary-dir`, `urls` (masquée), `modifie`, `pr`) :
validation locale, appel de la gateway, puis, si `appliquer: true`, écriture des destinations dans le workspace et, si `pr: true`, **un seul commit sur la branche `cloud-infra/crons` et une pull request** vers la branche du workflow (jamais de push sur cette branche, jamais depuis un tag ni une pull request ; commit limité aux fichiers de destination, HEAD et workspace intacts pour que le build qui suit les embarque).
Idempotente : branche non repoussée si identique, PR réutilisée, PR fermée avec un commentaire quand la base est à jour. Une PR ouverte avec `GITHUB_TOKEN` ne lance pas la CI (limite de GitHub) ; fournir un jeton d'App ou un PAT fin via `github_token` pour la lancer. Réglage requis : « Allow GitHub Actions to create and approve pull requests ».
L'URL de ping est une capacité (connaître l'UUID suffit à pinguer ce check) et entre dans l'historique Git : réservez cette fonction à un dépôt **privé** (avertissement si le dépôt est public). Ordre imposé dans le workflow : `crons`, puis build de l'image, puis déploiement.

```yaml
permissions: { id-token: write, deployments: write, contents: write, pull-requests: write }
steps:
  - uses: actions/checkout@v4
  - uses: silvainlud/cloud-infra-deployer/actions/crons@v2
    with: { appliquer: true }
  - run: ./build-image.sh                 # embarque les fichiers de destination modifiés
  - uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
```

Sur une pull request, seule la validation locale (`valider-crons`) peut tourner : les refs de PR n'ont pas d'autorisation OIDC. Rien n'a été exécuté contre un vrai Healthchecks : la mise en pause, la reprise par UUID (`POST /api/v3/checks/<uuid>`), `timeout` et la liste des canaux sont ceux de l'API v3 documentée et du faux `legacy-go/internal/fakehc` (à confirmer sur la v5.0.3 en place).

## Où voir les erreurs

Règle : **le détail des erreurs techniques est dans les journaux de la gateway (conteneur), pas dans l'action GitHub.**

- Journaux JSON sur la sortie standard du conteneur : une ligne `❌` (échec) ou `⏱️` (délai) par erreur, au moment où elle survient, avec `operation` (identifiant), `phase`, `ressource`, `code`, `erreur` (cause complète : délai atteint, cause réseau, code HTTP, méthode et route sans query, message court de l'API), et selon le cas `delai_secondes`, `delai_global_depasse`, `duree`, `indice`. Aucun secret ni corps de requête.
- Couverts : synchronisation des sauvegardes (délai global, connexion et appels Databasus / Healthchecks / Coolify), déploiements Coolify (lancement, lecture de l'état, délais de déploiement et de santé, échec, annulation), synchronisation Traefik et mise à jour du proxy (dont rollback).
- L'action et l'API ne reçoivent qu'un **code stable** (`delai_depasse`, `annule`, `reseau_indisponible`, `echec_databasus`, `echec_healthchecks`, `echec_coolify`, `echec_deploiement`), un message court et l'**identifiant d'opération** : « voir les logs de la gateway (opération <id> ) ». Cherchez cet identifiant dans les journaux du conteneur.
- Les erreurs de **configuration** actionnables (variable introuvable, canal manquant, jeton sans `read:sensitive`…) restent détaillées dans le résumé : elles ne sont pas sensibles.
- Le journal d'audit reste sans secret.

## Lancer en local

Sans Coolify ni GitHub : un faux Coolify et un faux émetteur OIDC fournissent tout ce qu'il faut (dans le dev container ou avec Go 1.23).

```bash
# Valider un fichier d'autorisation
(cd legacy-go && go run ./cmd/deploy-gateway valider internal/config/testdata/cloud-infra-pilote.yaml)
```

```bash
# Terminal 1 : faux Coolify (:18081), faux OIDC (:18082) et jeton valide 1 h dans /tmp/deploy-dev.jeton
make dev-gateway
```

```bash
# Terminal 2 : le proxy sur 127.0.0.1:8080 (RESSOURCES=... pour un autre fichier)
make run
```

```bash
# Terminal 3 : essais
curl -s localhost:8080/healthz
DEPLOY_LISTEN=127.0.0.1:8080 go run -C legacy-go ./cmd/deploy-gateway sante && echo ok
J=$(cat /tmp/deploy-dev.jeton)
curl -s -XPOST localhost:8080/api/tasks -H "Authorization: Bearer $J" \
  -d '{"pipeline":"deploiement","params":{"ressource":"riftbound-api","valeur":"1.4.2","cle_idempotence":"essai-1"}}'
curl -s localhost:8080/api/tasks/<id>/result -H "Authorization: Bearer $J"
```

Avec l'image : `docker build -t deploy-gateway .` puis `docker run --rm -p 8080:8080 -v $PWD/deploy:/config:ro -e DEPLOY_OWNER_ID=... -e COOLIFY_PROJECT_URL=... -e COOLIFY_PROJECT_TOKEN=... deploy-gateway`.

**Tester l'action** : en local, `make bats` rejoue les scripts de l'action (`deployer.sh`, Deployment, rapport, healthcheck) contre
`tests/fake_server.py`. Une exécution réelle exige un runner GitHub (jeton OIDC émis par GitHub) : c'est le rôle du job `action`
de `ci.yml`, puis du dépôt pilote une fois la stack du proxy déployée.

## Développement

```bash
make legacy-test    # go vet, go test, bats, shellcheck
tests/lancer.sh     # bats seul (Docker si bats n'est pas installé)
```

Un dev container est fourni (`.devcontainer/`). Le faux Coolify (`legacy-go/internal/fakecoolify`) et le faux proxy/GitHub
(`tests/fake_server.py`) rejouent succès, échec, délai et 5xx.

Le workflow `ci.yml` exécute les tests, construit l'image (sans la publier) et exécute l'action contre un faux proxy.

### Service web Rust en local (`.env.local`)

```bash
cp .env.local.example .env.local   # puis renseigner les jetons Coolify (fichier ignoré par Git et Docker)
make rust-run                      # le service charge .env.local au démarrage (noms journalisés, jamais les valeurs)
make web-dev                       # Vite sur :5173, proxy /api et /auth vers http://localhost:8080
```

Les variables déjà définies dans l'environnement priment sur `.env.local`. Pour viser un autre service local :
`VITE_API_TARGET=http://localhost:8765 npm run dev` (dans `web/`). Variables couvertes : `CLOUD_INFRA_DIR`,
`DEPLOYER_AUTH_DEV`, `DEPLOYER_DATA_DIR`, `DEPLOYER_DB_PATH`, `DEPLOYER_WEB_DIST`, `DEPLOYER_LISTEN`,
`COOLIFY_<NOM>_URL` / `_TOKEN` (`INFRA`, `PROJECT`), `OIDC_*` et les groupes `DEPLOYER_*_GROUPS`.

## Publier une version

Un seul workflow, `release.yml`, fait tout dans le même run, sans dépendre d'un autre déclencheur.

- **Automatique** : chaque push sur `main` publie une version dont le niveau est déduit des commits depuis le dernier tag stable :
  `BREAKING CHANGE` (ligne du message) ou `type!:` → **major** ; `feat:` / `feat(x):` → **minor** ; tout le reste (y compris les messages en
  français sans préfixe) → **patch** (`v1.0.3` → `v1.0.4`). Les tests passent d'abord : un échec bloque la release. Un push qui ne
  modifie que la documentation (`*.md`, `.devcontainer/`, `tests/`) n'en publie pas ; `[skip release]` dans le message du commit
  (ou `[skip ci]`, géré par GitHub) l'évite aussi. Le workflow ne pousse jamais de commit, seulement des tags : pas de boucle.
- **À la main** (depuis `main`) pour un minor, un major, une version exacte ou une préversion :

- **UI** : Actions → « Publier une version » → *Run workflow* ; choisir `niveau` (`patch`, `minor`, `major`, calculé depuis le dernier tag stable)
  ou saisir `version` (`v1.2.3`, ou `v1.3.0-rc.1` pour une préversion).
- **Ligne de commande** :

```bash
gh workflow run release.yml -f niveau=patch
gh workflow run release.yml -f version=v1.2.0
```

Le workflow : valide le semver et que le commit est dans `main` ; relance `go vet`, `go test`, shellcheck et bats ; crée le tag `vX.Y.Z` ;
construit et publie l'image **privée** `ghcr.io/silvainlud/cloud-infra-deployer:vX.Y.Z` (et `:X.Y.Z`), avec attestation de provenance
(non bloquante) ; déplace les tags glissants `vN` et `vN.M` de l'action (sauf pour un `-rc`) ; crée la GitHub Release avec les notes
générées (commits depuis la version précédente + notes GitHub catégorisées par `.github/release.yml`), marquée *prerelease* pour un `-rc`.

Une exécution à la fois (`concurrency`), un tag existant est refusé. Dans cloud-infra, mettre dans le compose le tag **exact** publié
(`ghcr.io/silvainlud/cloud-infra-deployer:vX.Y.Z`) ; les dépôts appelants utilisent `silvainlud/cloud-infra-deployer/actions/deployer@v2`.

## Diagnostic Coolify

Une erreur 502 du proxy nomme maintenant l'opération, la méthode et le chemin appelés (sans jeton ni query), avec un indice :
404 = uuid inconnu ou route `DEPLOY_COOLIFY_ENVS_PATH` inadaptée ; 401/403 = jeton ou droits ; 422 = valeur ou nom refusé. Le même
texte est dans `detail` du journal d'audit. Au démarrage, le proxy vérifie en plus que chaque uuid du fichier existe dans Coolify
(avertissement dans le journal, jamais bloquant).

Depuis le serveur, dans le conteneur du proxy (variables `COOLIFY_*` déjà présentes) :

```bash
/deploy-gateway diagnostic riftbound-api /config/ressources.yaml
```

`COOLIFY_<NOM>_URL` : `https://hôte[:port]`, avec ou sans slash final ; un suffixe `/api` ou `/api/v1` est toléré (retiré).

Routes Coolify utilisées (API v1, à vérifier sur la version installée) :

| Usage | Route |
|---|---|
| lire les variables | `GET /api/v1/applications/{uuid}/envs` |
| modifier une variable existante | `PATCH /api/v1/applications/{uuid}/envs` (corps `key`, `value`, `is_preview`) |
| créer une variable absente | `POST /api/v1/applications/{uuid}/envs` |
| déclencher le déploiement | `POST /api/v1/deploy?uuid={uuid}&force=false` (repli sur `GET` si 404/405, anciennes versions) |
| état du déploiement / de l'application | `GET /api/v1/deployments/{uuid}`, `GET /api/v1/applications/{uuid}` |

Variantes possibles selon la version de Coolify : une route différente pour les variables (réglable par `DEPLOY_COOLIFY_ENVS_PATH`),
ou une mise à jour groupée `PATCH .../envs/bulk` (non utilisée). Une application Docker Compose n'expose pas forcément ses
variables par cette route avant un premier déploiement : c'est ce que `diagnostic` permet de constater (« variable absente »).

## Points à confirmer (non inventés)

1. **Version de Coolify** (project) et route exacte de mise à jour des variables d'une application Docker Compose :
   configurable par `DEPLOY_COOLIFY_ENVS_PATH` ; le client fait `GET`, puis `PATCH` (variable existante) ou `POST` (absente).
   `url_coolify` reste vide tant que le format du lien n'est pas confirmé.
2. **Pilote Riftbound API** : dépôt GitHub exact, nom de la variable, environnements, regex de valeur (dans `ressources.yaml`).
3. **Jeton de lecture ghcr.io** (`read:packages`) pour que Coolify tire l'image privée ; le paquet doit rester privé.
4. Le **tag `v2`** de l'action et l'environnement GitHub `ci-test` (job `action` de la CI) sont à créer à la publication.
