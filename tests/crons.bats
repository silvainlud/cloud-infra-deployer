#!/usr/bin/env bats
load helper

U1=05712bf6-23b8-4713-ac4d-ff3aec11f734
U2=6a720d1f-8921-4207-a2d3-dc9416b71552

setup() {
  demarrer_faux
  env_action
  export URL_PROXY="$BASE" PLAN="$BATS_TEST_TMPDIR/plan.json" SUMMARY_DIR="$BATS_TEST_TMPDIR/resume" COMMIT=abc1234def
  export REPONSE="$BATS_TEST_TMPDIR/reponse.json" ATTENTE_REESSAI=0 ATTENTE_SONDAGE=0 DELAI=20
  echo '{"version":1,"ressource":"riftbound-batch","sha256":"x","crons":[{"cle":"prices","slug":"riftbound-batch-prices","nom":"Prix","cron":"0 6 * * *","fuseau":"UTC","grace_s":7200,"actif":true},{"cle":"news","slug":"riftbound-batch-news","nom":"News","periode_s":3600,"grace_s":1800,"actif":false}]}' >"$PLAN"
}
teardown() { arreter_faux; }

lancer() { run "$RACINE/scripts/crons-sync.sh"; }

reponse_appliquee() {
  cat >"$SCEN/crons_reponse.json" <<JSON
{"id":"cr1","etat":"reussi","dry_run":false,"ressource":"riftbound-batch","rapport":{"dry_run":false,"ressource":"riftbound-batch","avertissements":["un avertissement"],"elements":[
 {"type":"cron","cle":"prices","slug":"riftbound-batch-prices","etat":"cree","url_ping":"https://ping.example/ping/$U1"},
 {"type":"cron","cle":"news","slug":"riftbound-batch-news","etat":"adopte","detail":"grace","url_ping":"https://ping.example/ping/$U2"},
 {"type":"check","cle":"ancien","slug":"riftbound-batch-ancien","etat":"supprime","detail":"absent de crons.yaml"}]}}
JSON
}

@test "simulation par défaut : dry_run et suppression des orphelins envoyés, résumé, aucune URL" {
  lancer
  [ "$status" -eq 0 ]
  [ "$(sortie id)" = cr1 ]
  grep -q '"dry_run":true' "$SCEN/appels.log"
  grep -q '"supprimer_orphelins":true' "$SCEN/appels.log"
  grep -q 'POST /v1/crons/syncs auth=oui' "$SCEN/appels.log"
  [ "$(sortie urls)" = '{}' ]
  [[ "$output" == *"::add-mask::jeton-oidc-test"* ]]
  grep -q 'simulation (appliquer: false)' "$SUMMARY_DIR/crons-sync-summary.md"
  # le plan envoyé ne porte aucun chemin de destination ni secret
  ! grep -qi 'password\|api_key\|fichier' "$SCEN/appels.log"
}

@test "application : dry_run=false, URL masquées avant toute sortie, absentes du résumé et du journal" {
  export APPLIQUER=true SUPPRIMER_ORPHELINS=false
  reponse_appliquee
  lancer
  [ "$status" -eq 0 ]
  grep -q '"dry_run":false' "$SCEN/appels.log"
  grep -q '"supprimer_orphelins":false' "$SCEN/appels.log"
  # masques émis pour chaque URL et chaque UUID
  [[ "$output" == *"::add-mask::https://ping.example/ping/$U1"* ]]
  [[ "$output" == *"::add-mask::$U1"* ]]
  [[ "$output" == *"::add-mask::$U2"* ]]
  # aucune autre occurrence d'un UUID, d'une URL de ping dans les journaux (hors lignes ::add-mask::)
  ! grep -v '^::add-mask::' <<<"$output" | grep -q "$U1\|$U2\|ping.example"
  # ni dans le résumé Markdown, JSON, ni dans le résumé du job
  ! grep -rq "$U1\|$U2\|ping.example\|url_ping" "$SUMMARY_DIR" "$GITHUB_STEP_SUMMARY"
  grep -q 'riftbound-batch-prices' "$SUMMARY_DIR/crons-sync-summary.md"
  grep -q '🗑️ supprime' "$SUMMARY_DIR/crons-sync-summary.md"
  grep -q 'un avertissement' "$SUMMARY_DIR/crons-sync-summary.md"
  # sortie masquée urls et réponse complète pour l'écriture des destinations (droits 600)
  [ "$(sortie urls | jq -r .prices)" = "https://ping.example/ping/$U1" ]
  [ "$(jq -r '.rapport.elements[0].url_ping' "$REPONSE")" = "https://ping.example/ping/$U1" ]
  [ "$(stat -c %a "$REPONSE")" = 600 ]
}

@test "gateway occupée (409) : nouvel essai puis succès" {
  echo 2 >"$SCEN/crons_busy"
  lancer
  [ "$status" -eq 0 ]
  [ "$(grep -c '^POST /v1/crons/syncs' "$SCEN/appels.log")" -eq 3 ]
}

@test "plan refusé (400) : échec avec le message de la gateway" {
  echo 400 >"$SCEN/crons_post_code"
  lancer
  [ "$status" -eq 1 ]
  [[ "$output" == *"plan refusé"* ]]
  grep -q 'échec' "$SUMMARY_DIR/crons-sync-summary.md"
}

@test "refus d'autorisation (403) : pas de nouvel essai" {
  echo 403 >"$SCEN/crons_post_code"
  lancer
  [ "$status" -eq 1 ]
  [ "$(grep -c '^POST /v1/crons/syncs' "$SCEN/appels.log")" -eq 1 ]
}

@test "synchronisation en échec côté gateway : code 1, URL masquées, résumé sans URL" {
  export APPLIQUER=true
  cat >"$SCEN/crons_reponse.json" <<JSON
{"id":"cr1","etat":"echec","erreur":"1 élément(s) en échec","dry_run":false,"rapport":{"dry_run":false,"ressource":"riftbound-batch","elements":[
 {"type":"cron","cle":"prices","slug":"riftbound-batch-prices","etat":"cree","url_ping":"https://ping.example/ping/$U1"},
 {"type":"cron","cle":"news","slug":"riftbound-batch-news","etat":"echec","detail":"canal introuvable"}]}}
JSON
  lancer
  [ "$status" -eq 1 ]
  [[ "$output" == *"::add-mask::$U1"* ]]
  ! grep -rq "$U1" "$SUMMARY_DIR"
  grep -q 'canal introuvable' "$SUMMARY_DIR/crons-sync-summary.md"
}

@test "plan absent ou illisible : échec explicite" {
  echo 'pas du json' >"$PLAN"
  lancer
  [ "$status" -eq 1 ]
  [[ "$output" == *"plan illisible"* ]]
}

# ---------------- PR des destinations ----------------

depot_git() {
  ORIGINE="$BATS_TEST_TMPDIR/origine.git"
  TRAVAIL="$BATS_TEST_TMPDIR/travail"
  git init -q --bare -b main "$ORIGINE"
  git init -q -b main "$TRAVAIL"
  cd "$TRAVAIL"
  git config user.email t@example.test; git config user.name t
  mkdir -p src
  printf 'app.job.prices.healthcheck-uuid=${P:}\nautre=1\n' >src/app.properties
  printf 'A=1\n' >.env.prod
  echo "autre" >README.md
  git add -A && git commit -q -m base
  git remote add origin "$ORIGINE"
  git push -q origin main
  printf 'src/app.properties\n.env.prod\n' >"$BATS_TEST_TMPDIR/fichiers.txt"
  export FICHIERS="$BATS_TEST_TMPDIR/fichiers.txt" GH_TOKEN=ghs_secret REMOTE_URL="$ORIGINE" BASE=main GITHUB_REF=refs/heads/main GITHUB_REF_TYPE=branch
  export GITHUB_EVENT_NAME=push GITHUB_REPOSITORY=silvainlud/riftbound-tracker-batch GITHUB_SERVER_URL=https://github.example
}

pr() { cd "$TRAVAIL"; run "$RACINE/scripts/crons-pr.sh"; }

modifier() { printf 'app.job.prices.healthcheck-uuid=${P:%s}\nautre=1\n' "$U1" >"$TRAVAIL/src/app.properties"; echo "bidule" >>"$TRAVAIL/README.md"; }

@test "PR : un seul commit sur cloud-infra/crons (fichiers de destination seulement), workspace et HEAD intacts, PR ouverte" {
  depot_git
  modifier
  head_avant="$(git -C "$TRAVAIL" rev-parse HEAD)"
  pr
  [ "$status" -eq 0 ]
  [ "$(git -C "$TRAVAIL" rev-parse HEAD)" = "$head_avant" ]
  # le workspace garde ses modifications (le build qui suit les embarque)
  grep -q "$U1" "$TRAVAIL/src/app.properties"
  # branche distante : un commit au-dessus de la base, contenant uniquement le fichier de destination
  [ "$(git -C "$ORIGINE" rev-parse refs/heads/cloud-infra/crons^)" = "$head_avant" ]
  [ "$(git -C "$ORIGINE" diff --name-only main refs/heads/cloud-infra/crons)" = "src/app.properties" ]
  [ "$(git -C "$ORIGINE" log -1 --format=%s refs/heads/cloud-infra/crons)" = "chore(crons): URL de ping Healthchecks" ]
  # main du dépôt distant intacte
  [ "$(git -C "$ORIGINE" rev-parse main)" = "$head_avant" ]
  grep -q 'POST /repos/silvainlud/riftbound-tracker-batch/pulls auth=oui .*"head":"cloud-infra/crons".*"base":"main"' "$SCEN/appels.log"
  [ "$(sortie pr)" = https://github.example/pull/7 ]
  # aucune valeur dans les journaux ni dans la description de la PR
  ! grep -q "$U1" <<<"$output"
  ! grep 'POST /repos/.*/pulls' "$SCEN/appels.log" | grep -q "$U1"
  # le jeton n'est jamais dans la sortie
  ! grep -q 'ghs_secret' <<<"$output"
}

@test "PR : seconde exécution identique → branche non repoussée, PR existante réutilisée" {
  depot_git
  modifier
  pr
  [ "$status" -eq 0 ]
  tete="$(git -C "$ORIGINE" rev-parse refs/heads/cloud-infra/crons)"
  echo '[{"number":7}]' >"$SCEN/pulls.json"
  : >"$SCEN/appels.log"
  pr
  [ "$status" -eq 0 ]
  [[ "$output" == *"déjà à jour"* ]]
  [ "$(git -C "$ORIGINE" rev-parse refs/heads/cloud-infra/crons)" = "$tete" ]
  ! grep -q 'POST /repos/silvainlud/riftbound-tracker-batch/pulls ' "$SCEN/appels.log"
  grep -q 'PATCH /repos/silvainlud/riftbound-tracker-batch/pulls/7' "$SCEN/appels.log"
}

@test "PR : contenu différent → commit remplacé (force) et PR réutilisée" {
  depot_git
  modifier
  pr
  tete="$(git -C "$ORIGINE" rev-parse refs/heads/cloud-infra/crons)"
  printf 'app.job.prices.healthcheck-uuid=${P:%s}\nautre=1\n' "$U2" >"$TRAVAIL/src/app.properties"
  echo '[{"number":7}]' >"$SCEN/pulls.json"
  pr
  [ "$status" -eq 0 ]
  [ "$(git -C "$ORIGINE" rev-parse refs/heads/cloud-infra/crons)" != "$tete" ]
  [ "$(git -C "$ORIGINE" rev-list --count main..refs/heads/cloud-infra/crons)" -eq 1 ]
  git -C "$ORIGINE" show refs/heads/cloud-infra/crons:src/app.properties | grep -q "$U2"
}

@test "PR : base déjà à jour → rien, et la PR ouverte est fermée avec un commentaire" {
  depot_git
  echo '[{"number":7}]' >"$SCEN/pulls.json"
  pr
  [ "$status" -eq 0 ]
  grep -q 'POST /repos/silvainlud/riftbound-tracker-batch/issues/7/comments' "$SCEN/appels.log"
  grep -q 'PATCH /repos/silvainlud/riftbound-tracker-batch/pulls/7 auth=oui {"state":"closed"}' "$SCEN/appels.log"
  ! git -C "$ORIGINE" rev-parse --verify -q refs/heads/cloud-infra/crons
}

@test "PR : base déjà à jour et aucune PR → rien du tout" {
  depot_git
  pr
  [ "$status" -eq 0 ]
  ! grep -q 'PATCH\|POST' "$SCEN/appels.log"
}

@test "PR : jamais depuis un tag, une pull request ni la branche des crons" {
  depot_git
  modifier
  GITHUB_REF_TYPE=tag GITHUB_REF=refs/tags/v1 pr
  [ "$status" -eq 0 ]
  GITHUB_EVENT_NAME=pull_request pr
  [ "$status" -eq 0 ]
  GITHUB_REF=refs/heads/cloud-infra/crons BASE=cloud-infra/crons pr
  [ "$status" -eq 0 ]
  ! git -C "$ORIGINE" rev-parse --verify -q refs/heads/cloud-infra/crons
  ! grep -q 'POST /repos' "$SCEN/appels.log"
}

@test "PR : chemin de destination interdit refusé" {
  depot_git
  modifier
  printf '../evil\n' >"$FICHIERS"
  pr
  [ "$status" -eq 1 ]
  [[ "$output" == *"interdit"* ]]
}

@test "PR : dépôt public → avertissement" {
  depot_git
  modifier
  echo '{"private":false}' >"$SCEN/repo.json"
  pr
  [ "$status" -eq 0 ]
  [[ "$output" == *"::warning::"*"public"* ]]
}

@test "PR : création refusée par GitHub → échec avec la marche à suivre" {
  depot_git
  modifier
  echo 403 >"$SCEN/pr_post_code"
  pr
  [ "$status" -eq 1 ]
  [[ "$output" == *"Allow GitHub Actions to create and approve pull requests"* ]]
}
