# Tests e2e (Playwright)

Les tests sont des scripts `tests/*.e2e.cjs` qui pilotent Chrome contre une **API simulée** (`tests/mock/*.py`) servant aussi `dist/`.
Rien ne touche un vrai Coolify, GitHub ou cloud-infra.

## Prérequis
- **Node 22** : `export PATH=$HOME/.nvm/versions/node/v22.17.1/bin:$PATH`. Le Node 16 par défaut fait échouer `tsc` (build) et Playwright (« requires Node.js 18 or higher »).
- **google-chrome** à `/usr/bin/google-chrome` (chemin écrit en dur dans les scripts).
- **playwright-core**, résolu par `NODE_PATH` (pas une dépendance du projet). Ici, il vient du cache npx :
  `NODE_PATH=/home/ludwig/.npm/_npx/e41f203b7505f1fb/node_modules`. Pour en obtenir un : `npx --yes playwright-core --version` puis chercher
  `~/.npm/_npx/*/node_modules/playwright-core` (non revérifié). Aucun navigateur à télécharger : Chrome système.
- `npm ci` puis `npm run build` dans `web/` (le mock sert `dist/`, à refaire après chaque changement du front).

## Lancer
Tout enchaîner (Liens Coolify : operator, viewer, sans-jeton ; Confirmations : normal, viewer, sans-jeton, vide) :
```bash
cd web && npm run build && npm run test:e2e
```
Un seul scénario, à la main :
```bash
cd web
(python3 tests/mock/fmock.py 8765 operator >/dev/null 2>&1 &)     # operator | viewer | sans-jeton
NODE_PATH=/home/ludwig/.npm/_npx/e41f203b7505f1fb/node_modules SCENARIO=operator CAPTURES=/tmp/ BASE=http://127.0.0.1:8765 node tests/conformite.e2e.cjs
pkill -f fmock.py
```
Variables : `BASE` (défaut `http://127.0.0.1:8765`), `CAPTURES` (dossier des captures, avec « / » final), `SCENARIO`.
Confirmations : `tests/confirmations.e2e.cjs` avec `SCENARIO=normal|viewer|sans-jeton|vide` (le mock se lance avec le même rôle ; `EMPTY=1` pour « vide »).
Les autres pages (tableau de bord, barre latérale, pipelines…) utilisent `tests/mock/mock.py 8765` : `python3 tests/mock/mock.py 8765`, puis `node tests/sidebar.e2e.cjs`.

Sortie : une ligne `OK`/`KO` par vérification ; code de sortie 1 au premier échec. Captures : `$CAPTURES*.png` (par défaut `captures/` ou `/tmp/`). Pas de traces Playwright.
Le serveur Rust n'est pas utilisé ici ; ses tests sont `cd rust && cargo test`.
