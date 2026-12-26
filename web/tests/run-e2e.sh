#!/usr/bin/env bash
# Enchaîne les scénarios e2e des deux pages Conformité (Liens Coolify, Confirmations) contre l'API simulée fmock.py, puis écrit un rapport HTML.
# Prérequis : Node >= 18 (22 recommandé), google-chrome, playwright-core résolu via NODE_PATH, `npm run build` déjà fait (le mock sert dist/).
# Variables : PORT (8765), REPORT (dossier du rapport, défaut tests/rapport), NODE_PATH (node_modules contenant playwright-core).
# Le code de sortie est celui des tests ; le rapport est écrit même en cas d'échec.
set -u
cd "$(dirname "$0")/.."
PORT="${PORT:-8765}"; REPORT="${REPORT:-tests/rapport}"; BASE="http://127.0.0.1:$PORT"
mkdir -p "$REPORT/logs" "$REPORT/captures"
rm -f "$REPORT"/logs/*.log "$REPORT"/captures/*.png "$REPORT"/resultats.tsv "$REPORT"/index.html   # résultats de la dernière exécution seulement
export CAPTURES="$PWD/$REPORT/captures/" BASE
case "$REPORT" in /*) export CAPTURES="$REPORT/captures/" ;; esac
if [ -z "${NODE_PATH:-}" ]; then
  for d in "$HOME"/.npm/_npx/*/node_modules; do [ -d "$d/playwright-core" ] && NODE_PATH="$d" && break; done
fi
[ -n "${NODE_PATH:-}" ] || { echo "playwright-core introuvable : voir web/tests/README.md" >&2; exit 2; }
export NODE_PATH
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
node tests/rapport.cjs "$REPORT" || echo "rapport non généré" >&2
[ "$fail" -eq 0 ] && echo "TOUT OK" || echo "ÉCHECS"
exit "$fail"
