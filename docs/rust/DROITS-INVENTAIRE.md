# Droits par périmètre : inventaire des routes et tâches, état de mise en œuvre

Complète [`DROITS-PERIMETRES.md`](DROITS-PERIMETRES.md) (§7, §8 étape 1). État au dernier commit de cette série.

## Mécanisme en place

- Réglage `DEPLOYER_DROITS_MODELE` : absent ou `historique` (rôle unique viewer/operator, comportement actuel) ou `perimetres`
  (permissions par périmètre lues dans le claim `deployer_acces`). Toute autre valeur : le service refuse de démarrer.
  C'est le **seul** commutateur de la bascule ; l'ancien modèle n'est retiré qu'après validation (§8, voir `DROITS-BASCULE.md`).
- En modèle `perimetres` : toutes les routes passent par l'extracteur `Access` (l'ancien `Authed` est supprimé) ; une tâche absente de
  `application/src/access.rs` (ou des `cluster-*`, classés côté web) est refusée `403 non_classee`. **Une route ou une tâche non classée n'est jamais ouverte.**
- Extracteur `Access` (`rust/web/src/access.rs`) : session valide ; instantané de droits non expiré (sinon nouveau jeton obtenu par le jeton de
  renouvellement (le jeton fait foi, aucune lecture des groupes dans Keycloak), `401 droits_expires` si impossible, `503 keycloak_indisponible` si Keycloak ne répond pas : aucune liste vide
  prise pour une lecture réussie, aucun droit prolongé). Les droits expirent au plus tard avec le jeton d'identité (`exp`).
- Décision : `deployer_domain::access` (catalogue, périmètres, claim, `AccessGrants`, résolution, filtre de diagramme, délégation).
- Exécutions : l'impact (stacks principales) est enregistré avec la tâche à l'admission (`runs.impact_json`, migration 0016) ;
  liste, total, pagination, lecture par identifiant et résultat sont filtrés ; hors périmètre = `404`.

## Routes

| Route | Modèle `perimetres` | État |
|---|---|---|
| `GET /healthz`, `/auth/*` | publiques / session | inchangées |
| `GET /api/me` | session ; ajoute `acces` (aide visuelle) | fait |
| `GET /api/diagram`, `/api/diagram/status` | `diagram.read`, filtrées (liens aux deux extrémités visibles, non résolus exclus) | fait |
| `GET /api/icones`, `/api/icones/{*chemin}` | `diagram.read`, filtrées | fait |
| `GET /api/icones/noms` | `diagram.read` (noms d'icône selfh.st à essayer, règle du domaine) | fait |
| `GET /api/traefik` | `admin.traefik` (global) | fait |
| `GET /api/pipelines` | `admin.pipelines` (global) | fait |
| `GET /api/confirmations`, `/suivi`, `PUT /decision` | `confirmations.read` / `confirmations.write` (global) | fait |
| `GET/PUT /api/conformite/coolify/*` | `coolify-links.read` / `coolify-links.write` (global) | fait |
| `GET /api/tasks`, `/{id}`, `/{id}/result` | `executions.read`, filtrées avant total et pagination | fait |
| `POST /api/tasks` | admission par classement de la tâche (ci-dessous) | fait pour les tâches classées |
| `GET /api/depot` | `executions.read` (au moins un périmètre) ou `admin.pipelines` | fait |
| `POST /api/step-up`, `GET /api/step-up/{id}` | session ; la préparation applique **les mêmes contrôles que l'admission de la tâche** (classement, permission sur chaque stack touchée, gardes propres du cluster, ré-authentification) avant et après l'instantané | fait |
| `POST /api/step-up-test*` | `admin.pipelines` (diagnostic global) | fait |
| `GET /api/docker-images*`, `POST …/assistant/*` | `docker-images.read` filtrée par stack de l'utilisation ; publication : `docker-images.operate` sur **chaque** stack sélectionnée | fait |
| `GET /api/keycloak`, `/inventaire`, `/liens`, `/clients/{realm}/{client}` | `keycloak.read`, filtrées par la ressource déclarée du client (`keycloak.yaml`) ; client sans ressource ou non résolu : invisible (404 pour la fiche) | fait |
| `GET /api/keycloak/{brouillon,plan,derive,variables}` | transversales : `keycloak.read` sur `tous` | fait |
| `GET /api/keycloak/audit` | `keycloak.admin` sur `tous` | fait |
| `POST /api/depot/webhook` | signature GitHub, hors droits utilisateur | inchangée |
| `GET /api/clusters`, `/{nom}` | `clusters.read` sur **toutes** les stacks des ressources de tous les membres ; sinon invisible (404) ; `peut_lancer` toujours faux en modèle `perimetres` | fait (lecture) |
| `GET /api/clusters/audit` | `admin.pipelines` | fait |
| `/api/openapi.json`, `/api/docs` | développement local seulement | inchangées |

L'écoute GitHub (`gateway`) n'est pas concernée : elle reste régie par les revendications du jeton GitHub (§1 de la spec).

## Tâches (`POST /api/tasks`)

| Tâche | Classement en modèle `perimetres` |
|---|---|
| `verification-coherence`, `depot-synchronisation` | global, `admin.pipelines` |
| `confirmations-pull-request` | global, `confirmations.write` |
| `liens-coolify-pull-request` | global, `coolify-links.write` |
| `traefik-synchronisation`, `-restauration`, `-proxy` | global, `admin.traefik` |
| `sauvegardes-lecture` | **A** : admise dès un périmètre ; le résultat est restreint à la lecture aux jobs dont **toutes** les sources sont dans la portée (orphelins et avertissements : `tous` seulement) |
| `sauvegardes-sync` | **C** : synchronisation globale indivisible, `backups.operate` sur toutes les stacks ; un objet non résolu refuse l'opération |
| `deploiement`, `deblocage-ressource` | périmétré : alias `ressource` → équipe Coolify du serveur + uuid → `.coolify.yaml` → stack ; `applications.operate` sur cette stack ; alias inconnu ou liaison absente/en conflit = refus |
| `crons-synchronisation` | périmétré : alias `plan.ressource` résolu de même ; `crons.operate` |
| `applications-lecture` | **A** : admise dès un périmètre ; le serveur fixe `alias_autorises` (applications dont la stack est dans la portée) et le résultat enregistré ne contient que celles-là |
| `images-docker-analyse` | **A** (sans `entree`) : admise dès un périmètre avec `docker-images.operate` ; le serveur fixe `chemins_autorises` (dossiers de stack de la portée) et l'analyse ne lit que ces utilisations ; **B** (avec `entree`) : la stack de l'entrée doit être couverte |
| `images-docker-scan` | **C** : toutes les stacks (tâche enfant de l'analyse, non lancée à la main) |
| `keycloak-lecture` | **A** : admise dès un périmètre ; le résultat est restreint à la lecture aux clients dont la ressource déclarée est dans la portée du lecteur (problèmes de configuration jamais montrés) |
| `keycloak-plan`, `-application`, `-injection`, `-lien-*`, `-resync` | `keycloak.operate` sur **toutes** les stacks (ou `tous`), mêmes niveaux que l'ancien rôle opérateur Keycloak ; `keycloak-application` garde le step-up ; impact = toutes les stacks (aucune résolution par client à ce jour) |
| `keycloak-adoption`, `-suppression`, `-suppression-preparation` | `keycloak.admin` sur toutes les stacks ; connexion récente exigée comme avant |
| `cluster-lecture` | `clusters.read` sur **toutes** les stacks du cluster visé ; cluster inconnu : refus |
| `cluster-redemarrage` (et aperçu) | `clusters.operate` sur toutes les stacks des ressources de tous les membres du cluster **et** gardes propres inchangés : groupes de la définition reconnus par le deployer, mode off/lecture/écriture, ré-authentification, confirmation forte, exclusions, step-up avec instantané ; impact enregistré avec l'exécution. Les clusters Keycloak (membres data2/project) relèvent du périmètre dont dépendent leurs ressources |
| `deploiement-retour-arriere` | **non classée** (refusée) : tâche déclenchée par l'écoute GitHub, jamais depuis l'interface |

Les tâches enfants héritent de l'impact de leur parent. Une tâche d'impact inconnu ou globale n'est visible dans les exécutions
qu'avec `admin.pipelines` (décision de sécurité, §10). Les tâches de l'écoute GitHub, du minuteur et du démarrage n'ont pas
d'impact : visibles seulement avec `admin.pipelines`.

## Résolution (§5)

`rust/domain/src/access/resolve.rs` : la stack principale est le 2ᵉ segment du chemin d'un dossier **présent au catalogue**
(1ᵉʳ segment = serveur du nœud) ; références `<serveur>/<chemin>[#service]` (sources de sauvegarde), `/service`, uuid Coolify via
`.coolify.yaml`. Absent, ambigu, conflictuel, service inconnu ou chemin avec `.`/`..` : **non résolu** (warning d'administration
`droits : objet non résolu`, jamais dans la réponse). Les dossiers de serveur sans compose (`src/<serveur>`) sont ignorés : leurs
services agrègent ceux de stacks masquées.

À brancher quand les routes concernées seront migrées : `jobs.yaml` (sources de sauvegarde), `keycloak.yaml` (fichier + injections),
`config/clusters/*.yaml` (membres), alias `ressources.yaml`. Le résolveur et ses tests couvrent déjà les formes de référence.


## Catégories de tâches et matrice d'admission

- **A** : lecture ou collecte dont le résultat peut être restreint à la portée de l'appelant. Admise avec la permission sur **au moins un** périmètre ; l'impact enregistré est la portée de l'appelant ; le résultat stocké est restreint par le serveur (à l'exécution ou à chaque lecture) aux objets résolus de la portée du **lecteur** ; aucun objet non résolu n'est montré.
- **B** : action ciblée sur une ressource : la permission est exigée sur toutes les stacks de **cette** ressource (alias → stack par `.coolify.yaml`, `entree` d'image…).
- **C** : opération globale indivisible : permission sur **toutes** les stacks. Liste exhaustive et justifiée : `sauvegardes-sync` (réécrit tous les jobs), `keycloak-plan|application|injection|lien-*|resync|adoption|suppression` (modifient le realm ou le dépôt Keycloak sans résolution par client), `images-docker-scan` (enfant d'analyse), `verification-coherence` et les tâches globales (droit global).

| Famille | Profil losc seul (permission requise seule) | `tous` | Autre domaine seulement | Aucun droit |
|---|---|---|---|---|
| applications-lecture (A) | admise, résultat losc | admise, tout résolu | 403 `droit_manquant : applications.read` | 403 |
| sauvegardes-lecture (A) | admise, jobs losc | admise | 403 `droit_manquant : backups.read` | 403 |
| keycloak-lecture (A) | admise, clients losc | admise | 403 `droit_manquant : keycloak.read` | 403 |
| images-docker-analyse (A/B) | admise, utilisations losc | admise | 403 `droit_manquant : docker-images.operate` | 403 |
| déploiement, déblocage, crons (B) | admise si l'alias est losc, sinon 403 `perimetre_non_couvert` ; alias non résolu : 403 `impact_indetermine` | admise | 403 `droit_manquant` | 403 |
| sauvegardes-sync, keycloak-plan/adoption, images-docker-scan (C) | 403 `perimetre_non_couvert` | admise | 403 `droit_manquant` | 403 |
| cluster-lecture / cluster-redemarrage (B) | selon les stacks du cluster, plus gardes propres | admise | 403 | 403 |

Tests : `task_admission_matrix_by_category`, `droits_applications.rs`, `default_groups_as_emitted_by_the_mapper…` (profils par défaut, cohérence menu / routes), `read_scope` (filtres Keycloak et sauvegardes).

## Résolution sur le dépôt cloud-infra réel (vérifiée le 31/12/2026)

Rejouée sur `cloud-infra` (lecture seule, sans le modifier) : 41 dossiers du catalogue, 7 alias de `ressources.yaml`, toutes les sources de `src/data2/backups/jobs.yaml` (bases et fichiers, riftbound et keycloak compris), tous les `ressource:` des `keycloak.yaml`, toutes les utilisations d'images Docker : **tout se résout** vers la stack principale attendue (`riftbound`, `keycloak`, `losc`, `deployer`…).

Défaut trouvé et corrigé : les alias ne se résolvaient jamais, car l'équipe de `ressources.yaml` (`PROJECT`, suffixe des variables d'environnement) était comparée à celle des `.coolify.yaml` (`projet`) ; la résolution se fait désormais par serveur et uuid. Une page Diagnostic réservée à `access.manage` (`GET /api/acces/non-resolus`) liste les dossiers, alias et clients Keycloak non résolus avec leur motif.

Hors de la vérification : les clusters (`config/clusters/*.yaml`) et le diagramme n'ont pas été rejoués sur le dépôt réel dans cette passe ; les sources de sauvegardes inconnues du catalogue sont listées par les journaux (warning), pas encore par le Diagnostic.

## Consultation Keycloak et montée de version des groupes par défaut

- `keycloak.read` est le droit de consultation seule (clients, realms, liens, plans en lecture ; aucune écriture, aucun secret) : il figure dans `Deployer | Viewer` (toutes les lectures) et donc dans `Deployer | Operator`. Il n'y a pas de droit distinct à créer.
- Les groupes par défaut déjà présents dans le realm ne sont pas recréés. À chaque synchronisation, un groupe reconnu par `deployer_default` **reçoit les rôles de son profil qui lui manquent** (journalisé `droits : rôles ajoutés au groupe par défaut`) ; jamais de retrait de rôle, de renommage, de changement d'attribut ni de membre. Idempotent ; testé sur le faux Keycloak (`an_existing_default_group_only_gains_missing_roles_never_loses_any`) et sur la synchronisation.
- Inventaire Keycloak : il n'est pas dans Redis (Redis ne sert qu'au cache des images) mais en mémoire du processus, donc vide après chaque redémarrage. La page Keycloak le charge maintenant automatiquement à l'ouverture s'il est absent (tâche `keycloak-lecture`, une seule à la fois côté serveur ; si une autre est en cours, la page attend son résultat). Le résultat complet reste côté serveur, chaque lecture est filtrée par portée.

### Groupes périmétrés de profil déjà existants

Au démarrage, la synchronisation ajoute `keycloak.read` aux groupes nommés **exactement** `Deployer | <périmètre> - Viewer` ou `- Operator` (périmètre valide) dont les rôles contiennent déjà tous ceux du profil sauf celui-là. Décisions : un groupe personnalisé, renommé, ou aux droits volontairement réduits n'est jamais modifié ; l'opération est faite **une seule fois par groupe** (attribut marqueur `deployer_migration=keycloak-read-1`, écrit aussi pour les groupes examinés non modifiés), donc un rôle retiré ensuite à la main n'est pas remis. Jamais de retrait de rôle, ni de modification des membres ou du périmètre. Journal : `droits : keycloak.read ajouté au groupe de profil existant`. Avec `keycloak.read` sur `losc` seul : menu Keycloak visible en lecture seule, clients filtrés sur `losc`.
