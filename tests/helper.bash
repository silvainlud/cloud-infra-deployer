# Aides communes aux tests bats.
RACINE="$(cd "$BATS_TEST_DIRNAME/.." && pwd)"

demarrer_faux() {
  SCEN="$BATS_TEST_TMPDIR/scen"; mkdir -p "$SCEN"
  # Le système choisit le port (bind sur 0) et le serveur l'écrit dans $SCEN/port : pas de collision possible.
  python3 "$RACINE/tests/fake_server.py" 0 "$SCEN" &
  FAUX_PID=$!
  local i
  for i in $(seq 100); do
    [[ -s "$SCEN/port" ]] && break
    kill -0 "$FAUX_PID" 2>/dev/null || { echo "le faux serveur s'est arrêté au démarrage" >&2; return 1; }
    sleep 0.1
  done
  [[ -s "$SCEN/port" ]] || { echo "le faux serveur n'a pas publié son port" >&2; return 1; }
  PORT=$(<"$SCEN/port")
  for i in $(seq 50); do curl -s "http://127.0.0.1:$PORT/token" >/dev/null && break; sleep 0.1; done
  : >"$SCEN/appels.log"
  BASE="http://127.0.0.1:$PORT"
}

arreter_faux() {
  if [[ -n "${FAUX_PID:-}" ]]; then kill "$FAUX_PID" 2>/dev/null || true; wait "$FAUX_PID" 2>/dev/null || true; fi
}

env_action() {
  export GITHUB_OUTPUT="$BATS_TEST_TMPDIR/out" GITHUB_STEP_SUMMARY="$BATS_TEST_TMPDIR/summary" RUNNER_TEMP="$BATS_TEST_TMPDIR"
  : >"$GITHUB_OUTPUT"; : >"$GITHUB_STEP_SUMMARY"
  export GITHUB_REPOSITORY=silvainlud/riftbound-api GITHUB_SHA=abc123 GITHUB_RUN_ID=77 GITHUB_RUN_ATTEMPT=1
  export GITHUB_API_URL="$BASE" GH_TOKEN=ghs_secret
  export ACTIONS_ID_TOKEN_REQUEST_URL="$BASE/token?api=1" ACTIONS_ID_TOKEN_REQUEST_TOKEN=rt
  export DEP_RESSOURCE=riftbound-api DEP_VALEUR=1.4.2 DEP_ENVIRONNEMENT=production DEP_URL_PROXY="$BASE"
  export DEP_POLL=0 DEP_POLL_RETRY=0 DEP_DELAI=30 DEP_GH_ID=42
}

sortie() { grep "^$1=" "$GITHUB_OUTPUT" | tail -1 | cut -d= -f2-; }
