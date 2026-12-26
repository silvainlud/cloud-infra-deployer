#!/usr/bin/env bats
load helper
setup() { demarrer_faux; env_action; }
teardown() { arreter_faux; }

lancer() { run "$RACINE/scripts/deployer.sh"; }

@test "succès : statut, sorties, rapport, clé d'idempotence" {
  echo "en_cours en_cours termine" >"$SCEN/statuts.txt"
  lancer
  [ "$status" -eq 0 ]
  [ "$(sortie statut)" = reussi ]
  [ "$(sortie deploiement_id)" = dep1 ]
  [ "$(sortie ancienne_valeur)" = 1.0.0 ]
  [ "$(sortie sante)" = running:healthy ]
  grep -q 'Déploiement de `riftbound-api` : reussi' "$GITHUB_STEP_SUMMARY"
  grep -q 'cle_idempotence":"77-1-riftbound-api' "$SCEN/appels.log"
  # jeton neuf à chaque appel, masqué
  [ "$(grep -c '^GET /token' "$SCEN/appels.log")" -ge 4 ]
  [[ "$output" == *"::add-mask::jeton-oidc-test"* ]]
  # le corps n'envoie jamais de nom de variable
  ! grep -q 'IMAGE_TAG' "$SCEN/appels.log"
}

@test "refus 403 du proxy : échec, message, aucun polling" {
  echo 403 >"$SCEN/post_code"
  lancer
  [ "$status" -ne 0 ]
  [ "$(sortie statut)" = echec ]
  [[ "$output" == *"non_autorise"* ]]
  ! grep -q '^GET /api/tasks' "$SCEN/appels.log"
}

@test "déploiement en échec sans rollback" {
  echo "echec" >"$SCEN/statuts.txt"
  lancer
  [ "$status" -ne 0 ]
  [ "$(sortie statut)" = echec ]
  ! grep -q "/rollback" "$SCEN/appels.log"
}

@test "déploiement en échec avec rollback réussi : restaure" {
  echo "echec" >"$SCEN/statuts.txt"; echo "en_cours termine" >"$SCEN/rollback_statuts.txt"
  export DEP_ROLLBACK=true
  lancer
  [ "$status" -ne 0 ]
  [ "$(sortie statut)" = restaure ]
  grep -q 'POST /api/tasks .*deploiement-retour-arriere' "$SCEN/appels.log"
  grep -q 'Rollback' "$GITHUB_STEP_SUMMARY"
}

@test "rollback refusé (409) : message d'intervention manuelle" {
  echo "echec" >"$SCEN/statuts.txt"; echo 409 >"$SCEN/rollback_code"
  export DEP_ROLLBACK=true
  lancer
  [ "$status" -ne 0 ]
  [ "$(sortie statut)" = echec ]
  grep -qi 'intervention manuelle' "$GITHUB_STEP_SUMMARY"
}

@test "rollback qui échoue aussi : echec + intervention manuelle" {
  echo "echec" >"$SCEN/statuts.txt"; echo "echec" >"$SCEN/rollback_statuts.txt"
  export DEP_ROLLBACK=true
  lancer
  [ "$(sortie statut)" = echec ]
  grep -qi 'intervention manuelle' "$GITHUB_STEP_SUMMARY"
}

@test "healthcheck réussi sur une donnée" {
  echo '{"version":"1.4.2"}' >"$SCEN/health.json"
  export HC_ACTIF=true HC_URL="$BASE/health" HC_JSONPATH='$.version' HC_OPERATEUR=egal HC_ESSAIS=2 HC_INTERVALLE=0
  lancer
  [ "$status" -eq 0 ]
  [ "$(sortie healthcheck_valeur)" = 1.4.2 ]
  grep -q 'Healthcheck | réussi' "$GITHUB_STEP_SUMMARY"
}

@test "healthcheck en échec = échec de déploiement, rollback demandé" {
  echo '{"version":"0.0.1"}' >"$SCEN/health.json"; echo "termine" >"$SCEN/rollback_statuts.txt"
  export HC_ACTIF=true HC_URL="$BASE/health" HC_JSONPATH='$.version' HC_ESSAIS=2 HC_INTERVALLE=0 DEP_ROLLBACK=true
  lancer
  [ "$status" -ne 0 ]
  [ "$(sortie statut)" = restaure ]
  grep -q 'Healthcheck | échec' "$GITHUB_STEP_SUMMARY"
}

@test "délai global dépassé" {
  echo "en_cours" >"$SCEN/statuts.txt"
  export DEP_DELAI=0
  lancer
  [ "$status" -ne 0 ]
  [ "$(sortie statut)" = echec ]
  [[ "$output" == *"delai_depasse"* ]]
}

@test "url_proxy en http refusée" {
  export DEP_URL_PROXY=http://deploy.example.org
  lancer
  [ "$status" -ne 0 ]
  [ ! -s "$SCEN/appels.log" ]
}

@test "sans jeton OIDC : message sur la permission" {
  export ACTIONS_ID_TOKEN_REQUEST_URL="$BASE/absent"
  lancer
  [ "$status" -ne 0 ]
  grep -q 'id-token' "$GITHUB_STEP_SUMMARY"
}

@test "régression : POST 200 sans corps (rejeu vide) = échec explicite, pas de GET sur /api/tasks/" {
  : >"$SCEN/post_raw"; echo 200 >"$SCEN/post_code"
  export DEP_ROLLBACK=true
  lancer
  [ "$status" -ne 0 ]
  [[ "$output" == *"sans identifiant"* && "$output" == *"HTTP 200"* && "$output" == *"(vide)"* ]]
  ! grep -q '^GET /api/tasks' "$SCEN/appels.log"
  ! grep -q '/rollback' "$SCEN/appels.log"
}

@test "régression : GET non JSON (404 texte) : code HTTP et extrait dans le message" {
  printf '404 page not found' >"$SCEN/get_raw"; echo 404 >"$SCEN/get_code"
  lancer
  [ "$status" -ne 0 ]
  [[ "$output" == *"HTTP 404"* && "$output" == *"réponse non JSON: 404 page not found"* ]]
  ! grep -q 'jeton-oidc-test' "$GITHUB_STEP_SUMMARY"
}

@test "erreur JSON du proxy : code HTTP, code et message" {
  echo '{"code":"coolify_indisponible","message":"Coolify a répondu HTTP 404 (écriture variable)"}' >"$SCEN/post_raw"; echo 400 >"$SCEN/post_code"
  lancer
  [[ "$output" == *"HTTP 400 coolify_indisponible: Coolify a répondu HTTP 404"* ]]
}

@test "attente : états bruts Coolify affichés, puis healthcheck HTTP dès « termine »" {
  echo "en_cours en_cours termine" >"$SCEN/statuts.txt"; echo in_progress >"$SCEN/etat_coolify"; echo running:starting >"$SCEN/sante"
  echo '{"version":"1.4.2"}' >"$SCEN/health.json"
  export HC_ACTIF=true HC_URL="$BASE/health" HC_JSONPATH='$.version' HC_ESSAIS=2 HC_INTERVALLE=0
  lancer
  [ "$status" -eq 0 ]
  [[ "$output" == *"déploiement Coolify : in_progress · santé : running:starting"* ]]
  [[ "$output" == *"le healthcheck HTTP démarre maintenant"* ]]
  [[ "$output" == *"tentative 1/2 : HTTP 200, valeur lue « 1.4.2 »"* ]]
  grep -q 'Déploiement Coolify | in_progress' "$GITHUB_STEP_SUMMARY"
}

@test "expiration côté proxy : cause et dernier état brut dans le message" {
  echo "delai_depasse" >"$SCEN/statuts.txt"
  echo "délai de santé dépassé (120 s après la fin du déploiement) : dernier état Coolify « running:unhealthy »" >"$SCEN/erreur"
  export HC_ACTIF=true HC_URL="$BASE/health"
  lancer
  [ "$status" -ne 0 ]
  [[ "$output" == *"délai de santé dépassé"*"running:unhealthy"* ]]
  ! grep -q '/health' "$SCEN/appels.log"   # pas de healthcheck HTTP tant que le déploiement n'est pas terminé
}

@test "expiration côté action : la tâche non terminée est nommée" {
  echo "en_cours" >"$SCEN/statuts.txt"; echo in_progress >"$SCEN/etat_coolify"; echo running:starting >"$SCEN/sante"
  export DEP_DELAI=0
  lancer
  [[ "$output" == *"délai de l'action dépassé"*"tk-dep1"* ]]
}

@test "coupure de l'API pendant le redéploiement : nouvelles tentatives puis lecture du résultat final" {
  printf 'en_cours\ncoupure\ncoupure\ncoupure\ntermine\n' >"$SCEN/statuts.txt"
  lancer
  [ "$status" -eq 0 ]
  [ "$(sortie statut)" = reussi ]
  [[ "$output" == *"gateway injoignable (HTTP 502)"* && "$output" == *"répond de nouveau"* ]]
}

@test "tâche interrompue (service arrêté sans reprise) : échec explicite avec la cause" {
  printf 'en_cours\ninterrompue\n' >"$SCEN/statuts.txt"
  lancer
  [ "$status" -ne 0 ]
  [ "$(sortie statut)" = echec ]
  [[ "$output" == *"interrompue : le service a redémarré"* ]]
}
