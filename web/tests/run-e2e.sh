#!/usr/bin/env bash
# Enchaîne les scénarios e2e contre l'API simulée fmock.py, puis écrit un rapport HTML.
# Prérequis : Node >= 20 (22 recommandé), `npm run build` déjà fait (le mock sert dist/). playwright-core et le navigateur sont gérés ici.
# Variables : PORT (8765), REPORT (dossier du rapport, défaut tests/rapport), CHROME_PATH (navigateur à utiliser).
# Le code de sortie est celui des tests ; le rapport est écrit même en cas d'échec.
set -u
cd "$(dirname "$0")/.."
PORT="${PORT:-8765}"; REPORT="${REPORT:-tests/rapport}"; BASE="http://127.0.0.1:$PORT"
mkdir -p "$REPORT/logs" "$REPORT/captures"
rm -f "$REPORT"/logs/*.log "$REPORT"/captures/*.png "$REPORT"/resultats.tsv "$REPORT"/index.html   # résultats de la dernière exécution seulement
rm -f "$REPORT"/erreur.txt
# Arrêt avant tout scénario : un rapport d'erreur est quand même écrit (sinon le serveur du rapport répondrait 404).
abandon() { echo "$1" >&2; echo "$1" > "$REPORT/erreur.txt"; node tests/rapport.cjs "$REPORT" >/dev/null 2>&1 || true; exit 2; }
export CAPTURES="$PWD/$REPORT/captures/" BASE
case "$REPORT" in /*) export CAPTURES="$REPORT/captures/" ;; esac
# playwright-core est une devDependency de web/ : récupérée par npm ci si absente (aucun NODE_PATH, aucun cache npx).
[ -d node_modules/playwright-core ] || { echo "playwright-core absent : npm ci"; npm ci || abandon "npm ci a échoué : playwright-core introuvable (voir la sortie du terminal)"; }
# Navigateur : CHROME_PATH, Chrome/Chromium du système, sinon celui de Playwright ; à défaut, téléchargement de Chromium.
if ! node tests/lib/navigateur.cjs >/dev/null 2>&1; then
  echo "Aucun Chrome/Chromium trouvé : npx playwright-core install chromium"
  npx playwright-core install chromium || abandon "Aucun Chrome/Chromium et l'installation de Chromium a échoué : installez google-chrome/chromium ou définissez CHROME_PATH"
fi
echo "Navigateur : $(node tests/lib/navigateur.cjs)"
# Vérification préalable : un lancement unique sur about:blank, avec les mêmes arguments que les scénarios.
verifier() { verif="$(timeout 60 node tests/lib/navigateur.cjs --verifier 2>&1)"; }
if ! verifier && echo "$verif" | grep -q "error while loading shared libraries"; then
  # Bibliothèques système manquantes (cas du devcontainer) : installation automatique si root ou sudo sans mot de passe.
  echo "Bibliothèques système manquantes pour Chrome : installation (npx playwright-core install-deps chromium)"
  if [ "$(id -u)" -eq 0 ]; then npx playwright-core install-deps chromium
  elif sudo -n true 2>/dev/null; then sudo -n env "PATH=$PATH" npx playwright-core install-deps chromium
  else echo "Ni root ni sudo sans mot de passe : lancez-le à la main (voir web/tests/README.md)" >&2; fi
  verifier
fi
if [ -n "${verif:-}" ] && ! echo "$verif" | grep -q "^Navigateur OK"; then
  abandon "Le navigateur ne démarre pas, aucun scénario lancé :
$verif"
fi
echo "$verif"
: > "$REPORT/resultats.tsv"
fail=0
lancer() { # nom  scénario-mock  script  scénario-test  [VAR=valeur…]
  local nom="$1" mock="$2" script="$3" sc="$4"; shift 4
  local slug; slug="$(echo "$nom" | tr -cs 'A-Za-z0-9' '-' | sed 's/-*$//')"
  env "$@" python3 tests/mock/fmock.py "$PORT" "$mock" >/dev/null 2>&1 & local pid=$!
  sleep 1.5
  echo "== $nom"
  local t0 t1 code; t0=$(date +%s)
  SCENARIO="$sc" timeout 180 node "tests/$script" > "$REPORT/logs/$slug.log" 2>&1; code=$?
  t1=$(date +%s)
  grep -E '^(KO|TOUT|ÉCHEC)|Error|waiting for' "$REPORT/logs/$slug.log" | head -8
  printf '%s\t%s\t%s\t%s\t%s\n' "$nom" "$slug" "$code" "$((t1 - t0))" "$script" >> "$REPORT/resultats.tsv"
  [ "$code" -eq 0 ] || fail=1
  kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
}
for sc in operator viewer sans-jeton; do lancer "Liens Coolify ($sc)" "$sc" conformite.e2e.cjs "$sc" X=1; done
lancer "Confirmations (normal)" operator confirmations.e2e.cjs normal X=1
lancer "Confirmations (viewer)" viewer confirmations.e2e.cjs viewer X=1
lancer "Confirmations (sans-jeton)" sans-jeton confirmations.e2e.cjs sans-jeton X=1
lancer "Confirmations (vide)" operator confirmations.e2e.cjs vide EMPTY=1
lancer "Documentation" operator documentation.e2e.cjs normal
lancer "Plan Keycloak (step-up)" operator keycloak-plan-step-up.e2e.cjs normal
node tests/rapport.cjs "$REPORT" || echo "rapport non généré" >&2
[ "$fail" -eq 0 ] && echo "TOUT OK" || echo "ÉCHECS"
exit "$fail"
