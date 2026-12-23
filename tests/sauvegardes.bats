#!/usr/bin/env bats
load helper
setup() {
  demarrer_faux
  env_action
  export URL_PROXY="$BASE" PLAN="$BATS_TEST_TMPDIR/plan.json" SUMMARY_DIR="$BATS_TEST_TMPDIR/resume" COMMIT=abc1234def
  export ATTENTE_REESSAI=0 ATTENTE_SONDAGE=0 DELAI=20
  echo '{"version":1,"sha256":"x","namespaces":[{"cle":"infra","nom":"Infra"}],"jobs":[{"cle":"keycloak-primary","namespace":"infra","chemin":"reseau"}]}' >"$PLAN"
}
teardown() { arreter_faux; }

lancer() { run "$RACINE/scripts/sauvegardes-sync.sh"; }

@test "simulation par défaut : dry_run envoyé, résumé et sortie" {
  cat >"$SCEN/sauv_reponse.json" <<'JSON'
{"id":"sv1","etat":"reussi","rapport":{"dry_run":true,"elements":[{"type":"base","cle":"keycloak-primary","namespace":"infra","action":"cree (simulation)","detail":""}]}}
JSON
  lancer
  [ "$status" -eq 0 ]
  [ "$(sortie id)" = sv1 ]
  grep -q '"dry_run":true' "$SCEN/appels.log"
  grep -q '"supprimer_orphelins":false' "$SCEN/appels.log"
  grep -q 'Simulation réussie' "$SUMMARY_DIR/sauvegardes-sync-summary.md"
  grep -q 'simulation (appliquer: false)' "$SUMMARY_DIR/sauvegardes-sync-summary.md"
  grep -q 'keycloak-primary' "$SUMMARY_DIR/sauvegardes-sync-summary.md"
  [[ "$output" == *"::add-mask::jeton-oidc-test"* ]]
  # le plan est envoyé tel quel, sans variable d'environnement ni secret
  ! grep -qi 'password\|api_key' "$SCEN/appels.log"
}

@test "application demandée : dry_run=false, orphelins" {
  export APPLIQUER=true SUPPRIMER_ORPHELINS=true
  lancer
  [ "$status" -eq 0 ]
  grep -q '"dry_run":false' "$SCEN/appels.log"
  grep -q '"supprimer_orphelins":true' "$SCEN/appels.log"
}

@test "gateway occupée (409) : nouvel essai puis succès" {
  echo 2 >"$SCEN/sauv_busy"
  lancer
  [ "$status" -eq 0 ]
  [ "$(grep -c '^POST /v1/sauvegardes/syncs' "$SCEN/appels.log")" -eq 3 ]
}

@test "plan refusé (400) : échec avec le message de la gateway" {
  echo 400 >"$SCEN/sauv_post_code"
  lancer
  [ "$status" -eq 1 ]
  [[ "$output" == *"plan refusé"* ]]
  grep -q 'echec' "$SUMMARY_DIR/sauvegardes-sync-summary.json"
}

@test "synchronisation en échec : code 1 et erreur dans le résumé" {
  cat >"$SCEN/sauv_reponse.json" <<'JSON'
{"id":"sv1","etat":"echec","erreur":"1 élément(s) en échec","rapport":{"dry_run":false,"elements":[{"type":"base","cle":"immich","namespace":"infra","action":"echec","detail":"databasus : HTTP 400 database_connection_failed"}]}}
JSON
  lancer
  [ "$status" -eq 1 ]
  grep -q 'database_connection_failed' "$SUMMARY_DIR/sauvegardes-sync-summary.md"
  grep -q 'Échec' "$SUMMARY_DIR/sauvegardes-sync-summary.md"
}

@test "plan absent : échec sans appel à la gateway" {
  rm "$PLAN"
  lancer
  [ "$status" -eq 1 ]
  ! grep -q 'sauvegardes' "$SCEN/appels.log"
}

@test "refus 413 : l'action indique la taille du plan envoyé" {
  echo 413 >"$SCEN/sauv_post_code"
  lancer
  [ "$status" -ne 0 ]
  [[ "$output" == *"HTTP 413"* ]]
  [[ "$output" == *"plan envoyé : "*" octets"* ]]
}

# Résumé groupé : golden files (succès appliqué, simulation, erreurs + avertissements). Régénérer avec :
#   scripts/sauvegardes-resume.sh tests/golden/<cas>.json tests/golden/plan.json /tmp/x.json tests/golden/<cas>.md
@test "résumé : golden succès, simulation, erreurs" {
  for cas in succes simulation erreurs; do
    "$RACINE/scripts/sauvegardes-resume.sh" "$RACINE/tests/golden/$cas.json" "$RACINE/tests/golden/plan.json" "$BATS_TEST_TMPDIR/$cas.json" "$BATS_TEST_TMPDIR/$cas.md"
    diff -u "$RACINE/tests/golden/$cas.md" "$BATS_TEST_TMPDIR/$cas.md"
    # la vue groupée est dans l'artefact JSON
    jq -e '.vue.par_namespace | length > 0' "$BATS_TEST_TMPDIR/$cas.json" >/dev/null
  done
}

@test "résumé : golden jobs files (Zerobyte), simulation et application" {
  for cas in simulation-fichiers succes-fichiers; do
    "$RACINE/scripts/sauvegardes-resume.sh" "$RACINE/tests/golden/$cas.json" "$RACINE/tests/golden/plan-fichiers.json" "$BATS_TEST_TMPDIR/$cas.json" "$BATS_TEST_TMPDIR/$cas.md"
    diff -u "$RACINE/tests/golden/$cas.md" "$BATS_TEST_TMPDIR/$cas.md"
    jq -e '[.vue.par_namespace[].fichiers[]] | length == 3' "$BATS_TEST_TMPDIR/$cas.json" >/dev/null
  done
}

@test "résumé : le summary de l'action est le même Markdown que l'artefact" {
  cat >"$SCEN/sauv_reponse.json" <<'JSON'
{"id":"sv1","etat":"reussi","rapport":{"dry_run":true,"elements":[{"type":"base","cle":"keycloak-primary","namespace":"infra","action":"cree (simulation)","detail":""}]}}
JSON
  lancer
  [ "$status" -eq 0 ]
  diff "$GITHUB_STEP_SUMMARY" "$SUMMARY_DIR/sauvegardes-sync-summary.md"
  grep -q '📊' <<<"$output"
}
