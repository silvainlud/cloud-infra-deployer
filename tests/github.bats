#!/usr/bin/env bats
load helper
setup() { demarrer_faux; env_action; }
teardown() { arreter_faux; }

@test "Deployment : création puis in_progress" {
  run "$RACINE/scripts/github-deployment.sh" creer
  [ "$status" -eq 0 ]
  [ "$(sortie deployment_github_id)" = 42 ]
  grep -q '"auto_merge":false' "$SCEN/appels.log"
  grep -q '"required_contexts":\[\]' "$SCEN/appels.log"
  grep -q '"production_environment":true' "$SCEN/appels.log"
  grep -q '"ref":"abc123"' "$SCEN/appels.log"
  grep -q 'statuses.*"state":"in_progress"' "$SCEN/appels.log"
}

@test "Deployment : environnement non production" {
  DEP_ENVIRONNEMENT=staging run "$RACINE/scripts/github-deployment.sh" creer
  grep -q '"production_environment":false' "$SCEN/appels.log"
}

@test "finaliser : success, failure, restaure, inactive" {
  cd "$RACINE"
  STATUT=reussi DEP_URL_ENV=https://app.example run scripts/finaliser.sh
  grep -q '"state":"success".*"environment_url":"https://app.example"' "$SCEN/appels.log"
  STATUT=echec MESSAGE=oups run scripts/finaliser.sh
  grep -q '"state":"failure"' "$SCEN/appels.log"
  STATUT=restaure run scripts/finaliser.sh
  grep -q 'ancienne valeur restaurée' "$SCEN/appels.log"
  ANNULE=true run scripts/finaliser.sh
  grep -q '"state":"inactive"' "$SCEN/appels.log"
}

@test "finaliser : statut vide (étape précédente plantée) = failure" {
  STATUT= run "$RACINE/scripts/finaliser.sh"
  grep -q '"state":"failure"' "$SCEN/appels.log"
}

@test "commentaire : ignoré hors PR, créé puis mis à jour avec PR" {
  echo rapport >"$BATS_TEST_TMPDIR/r.md"
  GITHUB_EVENT_NAME=push run "$RACINE/scripts/github-deployment.sh" commenter "$BATS_TEST_TMPDIR/r.md"
  [ "$status" -eq 0 ]; ! grep -q comments "$SCEN/appels.log"
  echo '{"pull_request":{"number":9}}' >"$BATS_TEST_TMPDIR/ev.json"
  export GITHUB_EVENT_NAME=pull_request GITHUB_EVENT_PATH="$BATS_TEST_TMPDIR/ev.json"
  run "$RACINE/scripts/github-deployment.sh" commenter "$BATS_TEST_TMPDIR/r.md"
  grep -q 'POST /repos/silvainlud/riftbound-api/issues/9/comments' "$SCEN/appels.log"
  echo '[{"id":5,"body":"<!-- cloud-infra-deployer:riftbound-api:production -->\nancien"}]' >"$SCEN/comments.json"
  run "$RACINE/scripts/github-deployment.sh" commenter "$BATS_TEST_TMPDIR/r.md"
  grep -q 'PATCH /repos/silvainlud/riftbound-api/issues/comments/5' "$SCEN/appels.log"
}
