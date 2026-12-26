# Menu « Conformité »

Regroupe ce qui peut modifier cloud-infra : les **liaisons `.coolify.yaml`** et les **confirmations** (voir `CONFIRMATIONS.md`). Un **en-tête de suivi commun**
affiche, par source, le nombre de changements en attente, l'aperçu du diff global, la dernière pull request proposée et le bouton unique
« Proposer une pull request ».

## Choix : une seule pull request

Toutes les sources prêtes partent dans **une** pull request (branche `conformite/AAAAMMJJ-HHMMSS`, un commit), avec une section par source dans le corps.
Les deux sources partagent le même adaptateur GitHub (`DEPLOY_GITHUB_*`) ; chacune garde son brouillon (SQLite) et est marquée « proposée » avec le lien.
La page Confirmations garde son propre bouton (route `/confirmations`) : il propose une pull request limitée à cette source (branche `confirmations/…`).
Deux sources ne peuvent pas modifier le même fichier dans la même proposition (refus expliqué). Le menu Traefik reste une page de consultation (aucune
modification à proposer).

## Liaisons `.coolify.yaml`

Pour chaque stack déployable (dossier avec un compose), l'état est : **lié**, **manquant**, **incohérent**, **illisible** ou **non vérifiable** (API Coolify de
l'équipe illisible : seuls les contrôles locaux sont faits). Contrôles contre Coolify (lecture seule) : uuid inconnu, type, nom, Base Directory + Docker Compose
Location (doit désigner `/src/<stack>`), projet, environnement, serveur (avertissement seulement ; la clé du fichier est cohérente si elle égale le nom Coolify ou son premier label DNS, `data2` pour `data2.silvain.eu`, sans casse), et serveur
du fichier ≠ serveur du dossier. La correction proposée est un texte complet (style des fichiers existants, relu par le schéma) :
- ressource candidate = celle dont Base Directory/Docker Compose Location pointent la stack (100) ou dont le nom est celui de la stack (60) ; proposée seulement si elle est sans ambiguïté et n'est pas déjà liée ailleurs ;
- stack d'une famille (`src/project/keycloak/{database,keycloak}`) : la clé est ajoutée au fichier du dossier parent, sans toucher aux autres.

**Choisir à la main** (équivalent de `scripts/coolify-lien.py lier` de cloud-infra, intégré à l'interface) : le bouton « Choisir… » d'une carte (opérateur) ouvre la liste
des ressources de **toutes** les équipes Coolify configurées côté serveur (`COOLIFY_<ÉQUIPE>_URL` / `_TOKEN`, jamais envoyés au navigateur : la liste ne porte que équipe,
uuid, nom, type, serveur, projet, environnement). Une ressource déjà liée à une autre stack est grisée. Le choix affiche d'abord le fichier qui serait écrit (aperçu,
rien d'enregistré), puis « Ajouter au brouillon » l'y inscrit. Même moteur et même format que la correction automatique (`render`, schéma `coolify-lien.schema.json`,
aucune clé ajoutée) ; refusé (409) si la ressource est d'une autre équipe que le fichier existant, déjà liée ailleurs, ou déjà au brouillon. Un nouveau fichier prend
l'équipe, le projet et l'environnement de la ressource choisie.

« Ajouter au brouillon » (opérateur, CSRF) enregistre la correction (table `coolify_link_drafts`, migration 0006) ; plusieurs stacks d'un même fichier s'y cumulent,
le retrait retire tout le fichier. Un brouillon est **obsolète** si le fichier a changé dans le dépôt depuis la décision, et disparaît une fois la pull request fusionnée
(le clone contient alors le texte proposé). Jamais d'écriture sur le disque de cloud-infra.

## Chargement progressif

La page n'attend pas Coolify : `GET /api/conformite/coolify/local` rend tout de suite les stacks et les contrôles locaux (cartes avec squelette, `attente` = équipe
attendue), puis une requête `GET /api/conformite/coolify/etape?equipe=<id>` **par équipe** complète ses cartes, et une dernière (sans `equipe`) propose une
ressource aux stacks sans fichier. Un indicateur par équipe (en cours, ok, illisible) ; une équipe en erreur (429…) n'affecte que ses cartes. Côté serveur, les
listings Coolify (un par équipe et par type, 30 s) sont partagés entre ces étapes, la liste de choix et l'aperçu ; HTTP 429 : 3 reprises avec attente
(`Retry-After` ou délai doublé avec gigue). `GET /api/conformite/coolify` (vue complète) reste disponible.

## Nom de l'équipe « project »

L'équipe Coolify du serveur `project` s'appelle **project** partout (interface, messages, API d'affichage, docs, `COOLIFY_PROJECT_*`). Seul l'**identifiant stocké**
dans `coolify:` des `.coolify.yaml` existants reste `projet` : il n'est jamais réécrit (les fichiers et le schéma sont inchangés) et `normalize_team` le rattache à
`PROJECT`. L'affichage passe par `team_label` (Rust) et `equipeLabel` (web) ; les requêtes (`equipe=projet`) gardent l'identifiant.

## API

`GET /api/conformite` (suivi), la tâche `conformite-pull-request` (`POST /api/tasks`, opérateur), `GET /api/conformite/coolify`, `GET /api/conformite/coolify/ressources` (liste de choix), `GET /api/conformite/coolify/apercu?stack&equipe&uuid`, `PUT /api/conformite/coolify/brouillon` (opérateur ; `ressource: {equipe, uuid}` optionnel pour un choix manuel).
Tests : `cargo test -p deployer-domain coolify_link`, `-p deployer-application compliance`, `-p deployer-web --test api` ; Playwright
`web/tests/conformite.e2e.cjs` avec `web/tests/mock/fmock.py` (scénarios `operator`, `viewer`, `sans-jeton`).
