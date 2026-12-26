#!/usr/bin/env bash
# Enchaîne les scénarios e2e des deux pages Conformité (Liens Coolify, Confirmations) contre l'API simulée fmock.py.
# Prérequis : Node >= 18 (22 recommandé), google-chrome, playwright-core résolu via NODE_PATH, `npm run build` déjà fait (le mock sert dist/).
# Variables : PORT (8765), CAPTURES (/tmp/, « / » final), NODE_PATH (dossier node_modules contenant playwright-core).
set -u
cd "$(dirname "$0")/.."
PORT="${PORT:-8765}"; export CAPTURES="${CAPTURES:-/tmp/}" BASE="http://127.0.0.1:$PORT"
export NODE_PATH="${NODE_PATH:-$(ls -d "$HOME"/.npm/_npx/*/node_modules 2>/dev/null | while read -r d; do [ -d "$d/playwright-core" ] && echo "$d" && break; done)}"
[ -n "$NODE_PATH" ] || { echo "playwright-core introuvable : voir web/tests/README.md" >&2; exit 2; }
fail=0
lancer() { # nom  scénario-mock  script  scénario-test  [VAR=valeur…]
  local nom="$1" mock="$2" script="$3" sc="$4"; shift 4
  env "$@" python3 tests/mock/fmock.py "$PORT" "$mock" >/dev/null 2>&1 & local pid=$!
  sleep 1.5
  echo "== $nom"
  SCENARIO="$sc" timeout 120 node "tests/$script" 2>&1 | grep -E '^(KO|TOUT|ÉCHEC)|Error|waiting for' ; [ "${PIPESTATUS[0]}" -eq 0 ] || fail=1
  kill "$pid" 2>/dev/null; wait "$pid" 2>/dev/null
}
for sc in operator viewer sans-jeton; do lancer "Liens Coolify ($sc)" "$sc" conformite.e2e.cjs "$sc" X=1; done
lancer "Confirmations (normal)" operator confirmations.e2e.cjs normal X=1
lancer "Confirmations (viewer)" viewer confirmations.e2e.cjs viewer X=1
lancer "Confirmations (sans-jeton)" sans-jeton confirmations.e2e.cjs sans-jeton X=1
lancer "Confirmations (vide)" operator confirmations.e2e.cjs vide EMPTY=1
[ "$fail" -eq 0 ] && echo "TOUT OK" || echo "ÉCHECS"
exit "$fail"
