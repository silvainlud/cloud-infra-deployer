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
  grep -q 'Synchronisation des sauvegardes (simulation)' "$SUMMARY_DIR/sauvegardes-sync-summary.md"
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
  grep -q 'En échec\|en échec\|echec' "$SUMMARY_DIR/sauvegardes-sync-summary.md"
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
