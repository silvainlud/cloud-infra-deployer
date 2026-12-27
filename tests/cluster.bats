#!/usr/bin/env bats
load helper

setup() {
  demarrer_faux
  env_action
  export URL_PROXY="$BASE" SUMMARY_DIR="$BATS_TEST_TMPDIR/resume" ATTENTE_REESSAI=0 ATTENTE_SONDAGE=0 DELAI=20
  export CLUSTER=keycloak CONFIRMER=true DEP_URL_UI=https://deploy.example
}
teardown() { arreter_faux; }

lancer() { run "$RACINE/scripts/cluster-redemarrage.sh"; }

@test "sans groupe : aucun groupe optionnel envoyé, confirmation forte, résumé avec lien vers le run" {
  lancer
  [ "$status" -eq 0 ]
  [ "$(sortie id)" = tk-cl1 ]
  grep -q '"pipeline":"cluster-redemarrage-github"' "$SCEN/appels.log"
  grep -q '"groupes_optionnels":\[\]' "$SCEN/appels.log"
  grep -q '"confirmation_forte":true' "$SCEN/appels.log"
  grep -q 'POST /api/tasks auth=oui' "$SCEN/appels.log"
  [[ "$output" == *"::add-mask::jeton-oidc-test"* ]]
  grep -q 'https://deploy.example/runs/tk-cl1' "$SUMMARY_DIR/cluster-resume.md"
  grep -q 'aucun (ressources de base seulement)' "$SUMMARY_DIR/cluster-resume.md"
  grep -q '1. `project` : redémarré (26.0.1 → 26.0.1)' "$SUMMARY_DIR/cluster-resume.md"
  grep -q '2. `data2`' "$SUMMARY_DIR/cluster-resume.md"
  grep -q '✅ réussi' "$SUMMARY_DIR/cluster-resume.md"
  [ "$(sortie issue)" = reussi ]
  [ "$(jq -r .issue "$SUMMARY_DIR/cluster-resume.json")" = reussi ]
}

@test "groupes au choix de l'appelant : liste séparée par virgules et retours à la ligne, dédoublonnée" {
  export GROUPES=$'database, redis\ndatabase'
  lancer
  [ "$status" -eq 0 ]
  grep -q '"groupes_optionnels":\["database","redis"\]' "$SCEN/appels.log"
  grep -q 'groupes optionnels : inclus : database, redis' "$SUMMARY_DIR/cluster-resume.md"
}

@test "sans confirmer : refus avant tout appel à la gateway" {
  export CONFIRMER=false
  lancer
  [ "$status" -eq 1 ]
  [[ "$output" == *"confirmer: true est requis"* ]]
  ! grep -q '^POST' "$SCEN/appels.log"
}

@test "aperçu : pas de confirmation exigée, aucune confirmation_forte envoyée" {
  export CONFIRMER=false APERCU=true
  lancer
  [ "$status" -eq 0 ]
  grep -q '"apercu":true' "$SCEN/appels.log"
  ! grep -q confirmation_forte "$SCEN/appels.log"
}

@test "nom de groupe ou de cluster non admis : échec sans appel" {
  export GROUPES='base;rm'
  lancer
  [ "$status" -eq 1 ]
  ! grep -q '^POST' "$SCEN/appels.log"
  export GROUPES='' CLUSTER='../x'
  lancer
  [ "$status" -eq 1 ]
}

@test "opération en échec : code 1, cause et lien du run dans le résumé" {
  cat >"$SCEN/cluster_reponse.json" <<'JSON'
{"id":"tk-cl1","statut":"failed","termine":true,"resume":"échec (santé) : project ne redevient pas sain","resultat":{"cluster":"keycloak","echec":{"etape":"santé","cause":"project ne redevient pas sain"},"membres":[{"id":"project","statut":"échec","avant":"26.0.1","apres":"?","duree_s":30}]}}
JSON
  lancer
  [ "$status" -eq 1 ]
  [[ "$output" == *"opération terminée en failed"* ]]
  grep -q 'ne redevient pas sain' "$SUMMARY_DIR/cluster-resume.md"
  grep -q '❌ échec' "$SUMMARY_DIR/cluster-resume.md"
  grep -q 'étape en échec : santé' "$SUMMARY_DIR/cluster-resume.md"
  ! grep -q '✅' "$SUMMARY_DIR/cluster-resume.md"
  grep -q 'https://deploy.example/runs/tk-cl1' "$SUMMARY_DIR/cluster-resume.md"
}

@test "suivi : plusieurs lectures tant que l'opération est en cours" {
  printf 'en_cours en_cours termine\n' >"$SCEN/cluster_statuts.txt"
  lancer
  [ "$status" -eq 0 ]
  [ "$(grep -c 'result' "$SCEN/appels.log")" -ge 3 ]
}

@test "gateway occupée (409) : nouvel essai puis succès ; refus 403 : aucun nouvel essai" {
  echo 2 >"$SCEN/cluster_busy"
  lancer
  [ "$status" -eq 0 ]
  [ "$(grep -c '^POST /api/tasks' "$SCEN/appels.log")" -eq 3 ]
  : >"$SCEN/appels.log"; rm "$SCEN/cluster_busy"; echo 403 >"$SCEN/cluster_post_code"
  lancer
  [ "$status" -eq 1 ]
  [ "$(grep -c '^POST /api/tasks' "$SCEN/appels.log")" -eq 1 ]
  [[ "$output" == *"refus de la gateway (HTTP 403)"* ]]
}

@test "mode lecture du deployer : échec clair, résumé « rien n'a été redémarré », jamais un succès" {
  echo 403 >"$SCEN/cluster_post_code"
  echo "mode Lecture : le redémarrage est refusé (DEPLOYER_CLUSTER_MODE=ecriture requis)" >"$SCEN/cluster_post_message"
  lancer
  [ "$status" -eq 1 ]
  [ "$(sortie issue)" = mode_lecture ]
  grep -q "mode lecture du deployer : rien n'a été redémarré" "$SUMMARY_DIR/cluster-resume.md"
  ! grep -q '✅' "$SUMMARY_DIR/cluster-resume.md"
}

@test "refus (liste blanche) : issue refusé, rien redémarré" {
  echo 403 >"$SCEN/cluster_post_code"
  lancer
  [ "$status" -eq 1 ]
  [ "$(sortie issue)" = refuse ]
  grep -q 'rien redémarré' "$SUMMARY_DIR/cluster-resume.md"
}

@test "délai dépassé : issue indéterminée, jamais un succès, résumé écrit" {
  printf 'en_cours\n' >"$SCEN/cluster_statuts.txt"
  export DELAI=1 ATTENTE_SONDAGE=1
  lancer
  [ "$status" -eq 1 ]
  [ "$(sortie issue)" = indetermine ]
  grep -q 'indéterminé' "$SUMMARY_DIR/cluster-resume.md"
  grep -q 'https://deploy.example/runs/tk-cl1' "$SUMMARY_DIR/cluster-resume.md"
  ! grep -q '✅' "$SUMMARY_DIR/cluster-resume.md"
}

@test "aperçu réussi : issue aperçu, rien redémarré" {
  export CONFIRMER=false APERCU=true
  lancer
  [ "$status" -eq 0 ]
  [ "$(sortie issue)" = apercu ]
  grep -q 'aperçu réussi' "$SUMMARY_DIR/cluster-resume.md"
}
