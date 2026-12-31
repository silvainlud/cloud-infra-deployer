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
| `GET /api/depot` | — | **à classer** (refusée) : état de fraîcheur du dépôt ; proposition : toute personne ayant au moins un droit |
| `POST /api/step-up*`, `/api/step-up-test*` | — | **à classer** (refusées) : dépendent des tâches Keycloak/clusters |
| `GET /api/docker-images*`, `POST …/assistant/*` | — | **à faire** : `docker-images.read/operate`, filtrer chaque utilisation par ressource |
| `GET /api/keycloak*` (8 routes) | — | **à faire** : `keycloak.read/operate/admin` ; rattacher chaque client à ses stacks (déclarations `keycloak.yaml`, `injection.ressource`) |
| `GET /api/clusters*` | — | **à faire** : `clusters.read` ; membres → stacks principales, ne rien exposer d'un membre hors périmètre ; garde-fous propres à chaque cluster conservés |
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
| `applications-lecture`, `deblocage-ressource`, `deploiement*` | **à classer** (refusées) : alias `ressources.yaml` → serveur + uuid → `.coolify.yaml` → stack. La page Applications doit devenir une lecture filtrée plutôt qu'une tâche de lecture globale |
| `crons-synchronisation` | **à classer** (refusée) : `plan.ressource` → stack ; refuser l'impact global indéterminé |
| `keycloak-*` (11) | **à classer** (refusées) : realm + client → stacks ; gardes-fous et ré-authentification existants conservés |
| `cluster-*` (3) | **à classer** (refusées) : cluster → stacks de tous ses membres ; instantané, confirmation forte et droits propres au cluster conservés |
| `images-docker-analyse`, `images-docker-scan` | **à classer** (refusées) |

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
