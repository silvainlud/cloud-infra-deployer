# Droits par périmètre : inventaire des routes et tâches, état de mise en œuvre

Complète [`DROITS-PERIMETRES.md`](DROITS-PERIMETRES.md) (§7, §8 étape 1). État au dernier commit de cette série.

## Mécanisme en place

- Réglage `DEPLOYER_DROITS_MODELE` : absent ou `historique` (rôle unique viewer/operator, comportement actuel) ou `perimetres`
  (permissions par périmètre lues dans le claim `deployer_acces`). Toute autre valeur : le service refuse de démarrer.
  C'est le **seul** commutateur de la bascule ; l'ancien modèle n'est retiré qu'après validation (§8, voir `DROITS-BASCULE.md`).
- En modèle `perimetres` : une route qui utilise encore l'extracteur `Authed` répond `403 non_classee` ; une tâche absente de
  `application/src/access.rs` est refusée de même. **Une route ou une tâche non classée n'est jamais ouverte.**
- Extracteur `Access` (`rust/web/src/access.rs`) : session valide ; instantané de droits non expiré (sinon relecture par le jeton de
  renouvellement, `401 droits_expires` si impossible, `503 keycloak_indisponible` si Keycloak ne répond pas : aucune liste vide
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
| `GET /api/traefik` | `admin.traefik` (global) | fait |
| `GET /api/pipelines` | `admin.pipelines` (global) | fait |
| `GET /api/confirmations`, `/suivi`, `PUT /decision` | `confirmations.read` / `confirmations.write` (global) | fait |
| `GET/PUT /api/conformite/coolify/*` | `coolify-links.read` / `coolify-links.write` (global) | fait |
| `GET /api/tasks`, `/{id}`, `/{id}/result` | `executions.read`, filtrées avant total et pagination | fait |
| `POST /api/tasks` | admission par classement de la tâche (ci-dessous) | fait pour les tâches classées |
| `GET /api/depot` | `executions.read` (au moins un périmètre) ou `admin.pipelines` | fait |
| `POST /api/step-up*`, `/api/step-up-test*` | — | **refusées** : l'intention compare les groupes de la session ; à adapter (instantané des droits) avant d'ouvrir |
| `GET /api/docker-images*`, `POST …/assistant/*` | `docker-images.read` filtrée par stack de l'utilisation ; publication : `docker-images.operate` sur **chaque** stack sélectionnée | fait |
| `GET /api/keycloak`, `/inventaire`, `/liens`, `/clients/{realm}/{client}` | `keycloak.read`, filtrées par la ressource déclarée du client (`keycloak.yaml`) ; client sans ressource ou non résolu : invisible (404 pour la fiche) | fait |
| `GET /api/keycloak/{brouillon,plan,derive,variables}` | transversales : `keycloak.read` sur `tous` | fait |
| `GET /api/keycloak/audit` | `keycloak.admin` sur `tous` | fait |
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
| `sauvegardes-sync`, `sauvegardes-lecture` | périmétré, impact = **toutes** les stacks principales du catalogue (`backups.operate` / `backups.read` sur chacune, ou `tous`) ; un objet non résolu dans le catalogue refuse l'opération (impact non établi) |
| `deploiement`, `deblocage-ressource` | périmétré : alias `ressource` → équipe Coolify du serveur + uuid → `.coolify.yaml` → stack ; `applications.operate` sur cette stack ; alias inconnu ou liaison absente/en conflit = refus |
| `crons-synchronisation` | périmétré : alias `plan.ressource` résolu de même ; `crons.operate` |
| `applications-lecture` | impact = toutes les stacks (`applications.read` sur `tous`) : pas encore de lecture filtrée par stack |
| `images-docker-analyse`, `images-docker-scan` | toutes les stacks (`docker-images.operate`) |
| `keycloak-lecture` | toutes les stacks (`keycloak.read`) |
| `keycloak-*` autres (plan, adoption, suppression, injection, application, liens), `cluster-*`, `deploiement-retour-arriere` | **non classées** (refusées) : gardes-fous et step-up à rouvrir un par un |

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
