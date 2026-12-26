# Tests e2e (Playwright)

Les tests sont des scripts `tests/*.e2e.cjs` qui pilotent Chrome contre une **API simulée** (`tests/mock/*.py`) servant aussi `dist/`.
Rien ne touche un vrai Coolify, GitHub ou cloud-infra.

## Prérequis
- **Node 22** (>= 20 pour playwright-core) : `export PATH=$HOME/.nvm/versions/node/v22.17.1/bin:$PATH`. Le Node 16 par défaut fait échouer `tsc` (build) et Playwright.
- **playwright-core** est une devDependency de `web/` : `npm ci` suffit (fait automatiquement par `make test-e2e` / `npm run test:e2e` s'il manque). Plus de `NODE_PATH` ni de cache npx.
- **Navigateur**, trouvé par `tests/lib/navigateur.cjs` dans cet ordre : `CHROME_PATH` (ou `PLAYWRIGHT_CHROMIUM_EXECUTABLE`) › `google-chrome`, `google-chrome-stable`,
  `chromium`, `chromium-browser` (PATH, `/usr/bin`) › Chromium de Playwright déjà téléchargé (`~/.cache/ms-playwright`). Sinon `run-e2e.sh` lance
  `npx playwright-core install chromium`. `node tests/lib/navigateur.cjs` affiche celui qui sera utilisé.
- `npm run build` dans `web/` (le mock sert `dist/`, à refaire après chaque changement du front ; `make test-e2e` le fait).

### Devcontainer / Docker / root
**Chrome du devcontainer qui meurt avec « error while loading shared libraries: libglib-2.0.so.0 »** : il manque les bibliothèques système. Une fois : `cd web && sudo env "PATH=$PATH" npx playwright-core install-deps chromium`
(`run-e2e.sh` le fait tout seul si vous êtes root ou avez `sudo` sans mot de passe, et le `postCreateCommand` du devcontainer l'exécute pour les nouveaux conteneurs).

`tests/lib/navigateur.cjs` lance Chrome **en headless** avec `--disable-gpu`, et, si le processus est root ou dans un conteneur (`/.dockerenv`, `REMOTE_CONTAINERS`, `CODESPACES`, cgroup docker…),
`--no-sandbox --disable-setuid-sandbox --disable-dev-shm-usage` (le `/dev/shm` des conteneurs est petit). `E2E_CHROME_ARGS="--foo --bar"` ajoute des arguments ; `E2E_CHROME_ARGS="!--no-sandbox"` en retire un.
Avant les 7 scénarios, `run-e2e.sh` lance une fois le navigateur sur `about:blank` (`node tests/lib/navigateur.cjs --verifier`, à relancer à la main pour diagnostiquer). S'il ne démarre pas, rien d'autre ne
tourne et le rapport (page « interrompu ») donne la vraie raison : binaire, arguments, sortie de Chrome, pistes. Causes fréquentes : bibliothèques manquantes
(`sudo apt-get install -y libnss3 libgbm1 libatk-bridge2.0-0 libxkbcommon0 libasound2 libcups2 libxdamage1 libxrandr2 libxcomposite1`, ou `npx playwright-core install-deps chromium`),
Chrome/Chromium installé par **snap** (inutilisable en conteneur : prenez le `.deb` de google-chrome, ou `CHROME_PATH`), `/dev/shm` minuscule.

## Lancer
Depuis la racine du dépôt, **tout en une commande** (Node 22 détecté, build web, 7 scénarios, rapport ouvert à la fin) :
```bash
make test-e2e
```
Le rapport HTML autonome est `web/tests/rapport/index.html` (ignoré par git) : par scénario, chaque vérification OK/KO, la durée et la sortie complète ;
en bas, les captures. Il est écrit aussi en cas d'échec, et le code de sortie de `make` reste celui des tests (sauf Ctrl+C pendant que le rapport est servi). Le chemin est affiché.
**Ouverture** (`tests/ouvrir-rapport.sh`) : avec un écran et `xdg-open`, le fichier s'ouvre ; **dans un devcontainer / en SSH** (pas d'écran), le dossier est servi au premier plan sur
`http://localhost:8099/` (VS Code redirige le port ; `$BROWSER`, s'il est défini, reçoit l'URL ; Ctrl+C pour arrêter ; `E2E_RAPPORT_PORT=<port>` pour changer). Sans terminal (CI), seul le chemin est affiché.
`make e2e-rapport` rouvre/sert le dernier rapport **sans relancer les tests** (URL `http://localhost:8099/index.html`). Un « 404 File not found » signifie que `web/tests/rapport/index.html` n'existe pas (tests jamais lancés, ou serveur démarré depuis un autre dossier) : `make test-e2e` écrit toujours un rapport, y compris, avec la raison, si le build, `npm ci` ou le navigateur échouent avant le premier scénario. `REPORT=<dossier>` change le dossier (avec `npm run test:e2e`). Le générateur est `tests/rapport.cjs` (sans dépendance), le collecteur `tests/run-e2e.sh`.

À la main :
Tout enchaîner (Liens Coolify : operator, viewer, sans-jeton ; Confirmations : normal, viewer, sans-jeton, vide) :
```bash
cd web && npm run build && npm run test:e2e
```
Un seul scénario, à la main :
```bash
cd web
(python3 tests/mock/fmock.py 8765 operator >/dev/null 2>&1 &)     # operator | viewer | sans-jeton
SCENARIO=operator CAPTURES=/tmp/ BASE=http://127.0.0.1:8765 node tests/conformite.e2e.cjs
pkill -f fmock.py
```
Variables : `BASE` (défaut `http://127.0.0.1:8765`), `CAPTURES` (dossier des captures, avec « / » final), `SCENARIO`.
Confirmations : `tests/confirmations.e2e.cjs` avec `SCENARIO=normal|viewer|sans-jeton|vide` (le mock se lance avec le même rôle ; `EMPTY=1` pour « vide »).
Les autres pages (tableau de bord, barre latérale, pipelines…) utilisent `tests/mock/mock.py 8765` : `python3 tests/mock/mock.py 8765`, puis `node tests/sidebar.e2e.cjs`.

Sortie : une ligne `OK`/`KO` par vérification ; code de sortie 1 au premier échec. Captures : `$CAPTURES*.png` (avec `npm run test:e2e` : `web/tests/rapport/captures/`). Pas de traces Playwright.
Le serveur Rust n'est pas utilisé ici ; ses tests sont `cd rust && cargo test`.
