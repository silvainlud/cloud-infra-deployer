# Menu « Conformité »

> Évolution proposée, non implémentée : [domaines Coolify et cohérence DNS Headscale](SPEC-DOMAINES-COOLIFY.md).

Regroupe, dans **un sous-menu de la barre latérale**, deux pages qui peuvent modifier cloud-infra : **Liens Coolify** (`/liens-coolify`, fichiers `.coolify.yaml`)
et **Confirmations** (`/confirmations`, voir `CONFIRMATIONS.md`). Les anciennes adresses `/conformite`, `/conformite/coolify` et `/conformite/confirmations`
redirigent vers ces pages.

## Deux pages, deux brouillons, deux pull requests

Rien n'est partagé entre les deux pages : ni lien de navigation, ni compteur, ni composant d'état.
- **Brouillons distincts** : `coolify_link_drafts` (liens) et les décisions de confirmations (tables propres) ; aucune migration n'a été nécessaire, les deux
  étaient déjà séparés en base.
- **Suivi distinct** : `GET /api/conformite/coolify/suivi` (liens) et `GET /api/confirmations/suivi` (confirmations) : compte, aperçu du diff, dernière pull
  request, raison d'un éventuel blocage. Chacun est un `ComplianceService` à une seule source (`Portee` : préfixe de branche, titre, message « vide »).
- **Pull request distincte** : pipeline `liens-coolify-pull-request` (branche `liens-coolify/AAAAMMJJ-HHMMSS`) et `confirmations-pull-request` (branche Le client GitHub n'accepte que les préfixes `liens-coolify/`, `confirmations/` et (anciennes branches) `conformite/`, sans joker.
  `confirmations/…`). Chaque PR ne contient que son brouillon. L'ancienne pipeline unique `conformite-pull-request` et `GET /api/conformite` n'existent plus.
- Les deux pages partagent seulement l'adaptateur GitHub (`DEPLOY_GITHUB_*`). Le menu Traefik reste une page de consultation.

## Interface

En-tête discret sur une ligne (`EnTete`) : titre, pastilles de comptage (dont « au brouillon »), bouton « Ouvrir la PR » dès qu'une pull request existe, chevron pour
déplier le détail. Dès qu'un élément est au brouillon, une **barre fixe en bas** affiche « Valider le brouillon (N) » ; elle mène à la **page de validation**,
en pleine page et sans modale (`/liens-coolify/valider`, `/confirmations/valider` ; composant `ValidationWizard`, le même des deux côtés, chacun avec SON brouillon), en cinq étapes
dont l'adresse garde l'étape (`?etape=recap|diffs|verifs|creation|resultat`), fil cliquable, ← précédent, → ou Entrée suivant, Échap retour à la page d'origine :
1. **Récapitulatif** des éléments, avec « Retirer » ; 2. **Diffs** fichier par fichier ; 3. **Vérifications** (rôle, brouillon non vide et applicable, publication
GitHub disponible, nombre de fichiers) : une erreur bloque la suite ; 4. **Création** (titre et dépôt pré-remplis, progression, « Réessayer » en cas d'échec) ;
5. **Résultat** avec « Ouvrir la PR ». Sur Liens Coolify, ajouter une stack affiche seulement une confirmation simple.

L'**assistant de liaison** (« Lier… » / « Lier les stacks à corriger ») est aussi une page : `/liens-coolify/lier?stack=data2/immich&stack=…` (la file des stacks est dans l'adresse ;
Échap ou « Retour » ramène à Liens Coolify, qui indique les stacks ajoutées). Seule la validation du brouillon Keycloak garde pour l'instant sa présentation en modale.

La barre latérale est en sections repliables (Déploiement, Infrastructure, Conformité) : état mémorisé, section de la page active ouverte d'office, ↑/↓/Début/Fin,
→ ouvre, ← ou Échap ferme.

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

**Commentaires conservés.** Quand le deployer met à jour un `.coolify.yaml` existant (`render_preserving`), les commentaires d'en-tête, les lignes commentées et les commentaires de fin de
ligne sont gardés à l'identique : seules les lignes dont la valeur change sont réécrites (avec leur commentaire de fin) et les nouvelles ressources s'insèrent à leur place triée. Un
fichier à la mise en page inhabituelle, ou dont le résultat ne se relirait pas comme voulu, retombe sur le rendu standard. Un nouveau fichier garde le format habituel.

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

`GET /api/conformite/coolify/suivi` et `GET /api/confirmations/suivi` (suivis), les tâches `liens-coolify-pull-request` et `confirmations-pull-request` (`POST /api/tasks`, opérateur), `GET /api/conformite/coolify`, `GET /api/conformite/coolify/ressources` (liste de choix), `GET /api/conformite/coolify/apercu?stack&equipe&uuid`, `PUT /api/conformite/coolify/brouillon` (opérateur ; `ressource: {equipe, uuid}` optionnel pour un choix manuel).
Tests : `cargo test -p deployer-domain coolify_link`, `-p deployer-application compliance`, `-p deployer-web --test api` ; Playwright : `cd web && npm run test:e2e` (voir `web/tests/README.md`).
