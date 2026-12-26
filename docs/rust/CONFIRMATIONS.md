# Onglet « Confirmations »

Permet de confirmer ou d'infirmer les éléments « à confirmer » du dépôt cloud-infra depuis l'interface, puis de proposer les décisions
dans une **pull request**. Le deployer ne modifie jamais le dépôt cloud-infra autrement que par cette pull request.

## Ce qui est « à confirmer »

Seuls les **flux** de `reseau.yaml` sont repérés. Les mentions « à confirmer » du texte (notes `*.md`, compose, README) ne sont plus repérées : elles ont été retirées de la page, des contrôles et de l'API (les décisions déjà enregistrées pour des mentions sont ignorées, comme obsolètes).

| Origine | Repérage | Confirmer | Infirmer |
|---|---|---|---|
| Flux de `diagrammes/reseau.yaml` | ligne `a_confirmer: true` d'un flux (trait en pointillés) | supprime la ligne `a_confirmer: true` | supprime le flux entier |

Un élément a un identifiant dérivé du **texte** (pas du numéro de ligne) : un fichier qui bouge n'invalide pas les décisions. Une
décision dont l'élément a disparu (pull request fusionnée, phrase réécrite) est comptée « obsolète » et ignorée. Les flux écrits en
style inline (`- {de: …, a_confirmer: true}`) ne sont pas repérés. Les diagrammes générés (`RESEAU.md`, `.puml`, `.svg`, `.png`) ne
sont pas touchés : la description de la pull request rappelle de relancer `make diagramme` quand un flux change.

## Fonctionnement

1. `GET /api/confirmations` lit le dépôt (`CLOUD_INFRA_DIR`, lecture seule) et renvoie les éléments, l'état du brouillon, l'aperçu du diff
   et l'état de la publication.
2. `PUT /api/confirmations/decision` enregistre `confirme`, `infirme` ou `attente` dans la table SQLite `confirmation_decisions`
   (migration `0005`), dans la base partagée du deployer. Rôle **opérateur** (groupes `DEPLOYER_OPERATOR_GROUPS`) et en-tête
   `X-Requested-With: deployer`.
3. la tâche `confirmations-pull-request` (`POST /api/tasks`, même rôle) applique les décisions non encore proposées sur le contenu lu, puis, via l'API
   GitHub : lit la tête de la base, **vérifie que chaque fichier distant est identique à celui lu** (sinon `409`, rien n'est créé),
   crée un arbre et **un commit**, la branche `confirmations/AAAAMMJJ-HHMMSS` et la pull request. Les décisions sont alors rattachées à
   la pull request (lien sur les cartes). En cas d'échec après la création de la branche, elle est supprimée ; le brouillon est conservé.

Garde-fous : jamais d'écriture sur la branche de base (la branche proposée doit être sous `confirmations/` et différer de la base),
jamais d'écriture disque dans cloud-infra, le jeton n'apparaît ni dans l'API, ni dans les journaux, ni dans les erreurs.

## Variables d'environnement

| Variable | Défaut | Rôle |
|---|---|---|
| `DEPLOY_GITHUB_TOKEN` | (absent : bouton désactivé, avec l'explication affichée) | jeton fine-grained limité au dépôt cible, permissions **Contents** et **Pull requests** en écriture. Secret : dans Coolify, jamais dans le dépôt |
| `DEPLOY_GITHUB_REPO` | `silvainlud/cloud-infra` | `propriétaire/dépôt` cible |
| `DEPLOY_GITHUB_BASE_BRANCH` | `main` | branche de base de la pull request |
| `DEPLOY_GITHUB_API_URL` | `https://api.github.com` | adresse de l'API (GitHub Enterprise, tests) |

`CLOUD_INFRA_DIR` doit pointer vers un clone **à jour** de la branche de base : si le fichier distant diffère, la proposition est refusée
avec « mettez le clone à jour (git pull) ».

## Architecture

- `domain::confirmations` : repérage, décisions, édition du texte et diff unifié (pur, sans E/S).
- `application::confirmations` : ports `ConfigSource`, `DraftStore`, `PullRequestPublisher` ; `ConfirmationService` ; doubles `fakes`.
- `adapters` : `FsConfigSource` (lecture), `SqliteDraftStore`, `GithubPullRequests` (REST, un seul commit).
- `web::confirmations_api` : routes ; `web/src/pages/Confirmations.tsx` : cartes, aperçu du diff, assistant « Valider le brouillon » (récapitulatif, diffs, vérifications, création, résultat), propre à cette page.

## Tests

- Rust : `cargo test -p deployer-domain confirmations`, `-p deployer-application confirmations`, `-p deployer-adapters --test github_pr`
  (faux serveur HTTP GitHub), `--test sqlite_store`, `-p deployer-web --test confirmations`.
- Playwright : `web/tests/confirmations.e2e.cjs` avec `web/tests/mock/mock.py` (scénarios `normal`, `viewer`, `sans-jeton`, `echec-pr`, `vide`,
  voir l'en-tête du fichier).
