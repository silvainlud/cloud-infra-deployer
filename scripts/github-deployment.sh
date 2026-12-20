#!/usr/bin/env bash
# Deployments GitHub (API REST, GITHUB_TOKEN du dépôt appelant).
#   github-deployment.sh creer
#   github-deployment.sh statut <id> <state> <description> [environment_url]
set -euo pipefail
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"

API="${GITHUB_API_URL:-https://api.github.com}"

gh_api() { # methode chemin corps
  local code out; out="$(mktemp)"
  code="$(curl -sS --max-time 30 -o "$out" -w '%{http_code}' -X "$1" \
    -H "Authorization: Bearer ${GH_TOKEN:?}" -H 'Accept: application/vnd.github+json' \
    -H 'X-GitHub-Api-Version: 2022-11-28' ${3:+--data "$3"} "$API$2")" || code=000
  API_CODE="$code"; API_BODY="$(cat "$out")"; rm -f "$out"
  [[ "$code" == 2* ]]
}

lien_run() { printf '%s/%s/actions/runs/%s' "${GITHUB_SERVER_URL:-https://github.com}" "$GITHUB_REPOSITORY" "$GITHUB_RUN_ID"; }

creer() {
  local prod=false body id
  groupe "🚀 Création du Deployment GitHub"
  [[ "${DEP_ENVIRONNEMENT:?}" == "production" ]] && prod=true
  body="$(jq -nc --arg ref "$GITHUB_SHA" --arg env "$DEP_ENVIRONNEMENT" --argjson prod "$prod" \
    --arg desc "Déploiement de ${DEP_RESSOURCE:?} via cloud-infra-deployer" \
    '{ref:$ref, environment:$env, auto_merge:false, required_contexts:[], production_environment:$prod, task:"deploy", description:$desc}')"
  if ! gh_api POST "/repos/$GITHUB_REPOSITORY/deployments" "$body"; then
    fin_groupe
    erreur_gha "❌ Création du Deployment GitHub impossible (HTTP $API_CODE) : vérifier permissions: deployments: write"
    exit 1
  fi
  id="$(jq -er '.id' <<<"$API_BODY")" || { fin_groupe; erreur_gha "❌ Réponse GitHub inattendue"; exit 1; }
  info "✅ Deployment #$id créé (environnement $DEP_ENVIRONNEMENT, ref ${GITHUB_SHA:0:7}, production=$prod)"
  statut "$id" in_progress "Déploiement en cours" ""
  printf 'deployment_github_id=%s\n' "$id" >>"${GITHUB_OUTPUT:?}"
  fin_groupe
}

statut() { # id state description [environment_url]
  local id="$1" state="$2" desc="${3:0:140}" envurl="${4:-}" body
  body="$(jq -nc --arg s "$state" --arg d "$desc" --arg l "$(lien_run)" --arg e "$envurl" --arg env "${DEP_ENVIRONNEMENT:-}" \
    '{state:$s, description:$d, log_url:$l, auto_inactive:true} + (if $e != "" then {environment_url:$e} else {} end) + (if $env != "" then {environment:$env} else {} end)')"
  gh_api POST "/repos/$GITHUB_REPOSITORY/deployments/$id/statuses" "$body" \
    || { printf '::warning::⚠️ Statut %s du Deployment %s refusé (HTTP %s)\n' "$state" "$id" "$API_CODE"; return 1; }
  info "📌 Deployment #$id → $state"
}

# Commentaire de PR unique, mis à jour (marqueur HTML). Sans PR liée à l'événement : rien.
commenter() { # fichier_rapport
  local pr marqueur="<!-- cloud-infra-deployer:${DEP_RESSOURCE:?}:${DEP_ENVIRONNEMENT:?} -->" corps cid
  case "${GITHUB_EVENT_NAME:-}" in pull_request|pull_request_target) ;; *) info "💬 pas de PR liée à l'événement : commentaire ignoré"; return 0 ;; esac
  pr="$(jq -er '.pull_request.number' "${GITHUB_EVENT_PATH:?}" 2>/dev/null)" || return 0
  corps="$(jq -nc --arg m "$marqueur" --rawfile r "$1" '{body: ($m + "\n" + $r)}')"
  gh_api GET "/repos/$GITHUB_REPOSITORY/issues/$pr/comments?per_page=100" "" || { journal "Lecture des commentaires refusée (HTTP $API_CODE)"; return 1; }
  info "💬 commentaire de la PR #$pr"
  cid="$(jq -r --arg m "$marqueur" '[.[] | select(.body | startswith($m))][0].id // empty' <<<"$API_BODY")"
  if [[ -n "$cid" ]]; then
    gh_api PATCH "/repos/$GITHUB_REPOSITORY/issues/comments/$cid" "$corps"
  else
    gh_api POST "/repos/$GITHUB_REPOSITORY/issues/$pr/comments" "$corps"
  fi || { journal "Commentaire refusé (HTTP $API_CODE) : permissions: pull-requests: write ?"; return 1; }
}

case "${1:-}" in
  creer) creer ;;
  commenter) shift; commenter "$@" ;;
  statut) shift; statut "$@" ;;
  *) echo "usage: $0 creer | statut <id> <state> <description> [url]" >&2; exit 2 ;;
esac
