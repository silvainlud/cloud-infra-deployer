#!/usr/bin/env bash
# Appelle le proxy : met à jour la variable, déploie, attend, healthcheck, rollback éventuel, rapport.
# Entrées par variables d'environnement (jamais interpolées dans un shell par le workflow) :
#   DEP_RESSOURCE DEP_VALEUR DEP_ENVIRONNEMENT DEP_URL_PROXY DEP_AUDIENCE DEP_ROLLBACK DEP_DELAI
#   HC_ACTIF HC_URL HC_JSONPATH HC_CODE HC_ATTENDU HC_OPERATEUR HC_DELAI HC_ESSAIS HC_INTERVALLE
#   DEP_GH_ID DEP_POLL (secondes entre deux interrogations, défaut 10)
# shellcheck disable=SC2034
set -uo pipefail
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"

: "${DEP_RESSOURCE:?}" "${DEP_VALEUR:?}" "${DEP_ENVIRONNEMENT:?}" "${DEP_URL_PROXY:?}"
DEP_URL_PROXY="${DEP_URL_PROXY%/}"
DEP_AUDIENCE="${DEP_AUDIENCE:-deploy-gateway}"
DEP_DELAI="${DEP_DELAI:-1800}"
DEP_POLL="${DEP_POLL:-10}"
HC_ACTIF="${HC_ACTIF:-false}"
OUT="${GITHUB_OUTPUT:-/dev/null}"
SUMMARY="${GITHUB_STEP_SUMMARY:-/dev/null}"
TMP="$(mktemp -d)"
RAPPORT="${RUNNER_TEMP:-$TMP}/rapport-deploiement.md"

STATUT=echec; MESSAGE=""; DEP_ID=""; ANCIENNE=""; URL_COOLIFY=""; SANTE=""; COMMIT=""; HC_RES="non demandé"; HC_VAL=""
ROLLBACK_RES=""; T_DEPLOIEMENT=0; T_HC=0; T_ROLLBACK=0; DEBUT=$SECONDS
NONTERMINAUX='en_attente|en_cours'

fin() {
  local rc=$?
  ecrire_sorties
  ecrire_rapport
  rm -rf "$TMP"
  exit "$rc"
}
trap fin EXIT

ecrire_sorties() {
  {
    printf 'deploiement_id=%s\n' "$DEP_ID"
    printf 'statut=%s\n' "$STATUT"
    printf 'ancienne_valeur=%s\n' "$ANCIENNE"
    printf 'duree=%s\n' "$((SECONDS - DEBUT))"
    printf 'url_coolify=%s\n' "$URL_COOLIFY"
    printf 'sante=%s\n' "$SANTE"
    printf 'healthcheck_valeur=%s\n' "$HC_VAL"
    printf 'message=%s\n' "${MESSAGE//$'\n'/ }"
    printf 'rapport=%s\n' "$RAPPORT"
  } >>"$OUT"
}

ecrire_rapport() {
  local icone="❌"; [[ "$STATUT" == reussi ]] && icone="✅"; [[ "$STATUT" == restaure ]] && icone="↩️"
  {
    echo "## $icone Déploiement de \`$(md "$DEP_RESSOURCE")\` : $STATUT"
    echo
    echo "| Élément | Valeur |"
    echo "|---|---|"
    echo "| Ressource | \`$(md "$DEP_RESSOURCE")\` |"
    echo "| Environnement | $(md "$DEP_ENVIRONNEMENT") |"
    echo "| Nouvelle valeur | \`$(md "$DEP_VALEUR")\` |"
    echo "| Ancienne valeur | $([[ -n "$ANCIENNE" ]] && echo "\`$(md "$ANCIENNE")\`" || echo "inconnue") |"
    echo "| Commit | \`${GITHUB_SHA:-?}\` |"
    echo "| Déploiement (proxy) | \`${DEP_ID:-aucun}\` |"
    echo "| Santé Coolify | ${SANTE:-n/a} |"
    echo "| Durée du déploiement | $(duree_txt "$T_DEPLOIEMENT") |"
    echo "| Healthcheck | $(md "$HC_RES")$([[ -n "$HC_VAL" ]] && echo " (valeur lue : \`$(md "$HC_VAL")\`)") |"
    [[ "$HC_ACTIF" == true ]] && echo "| Durée du healthcheck | $(duree_txt "$T_HC") |"
    [[ -n "$ROLLBACK_RES" ]] && echo "| Rollback | $(md "$ROLLBACK_RES") ($(duree_txt "$T_ROLLBACK")) |"
    echo "| Durée totale | $(duree_txt "$((SECONDS - DEBUT))") |"
    echo "| Run | ${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-?}/actions/runs/${GITHUB_RUN_ID:-0} |"
    [[ -n "$URL_COOLIFY" ]] && echo "| Coolify | $URL_COOLIFY |"
    [[ -n "$DEP_GH_ID" ]] && echo "| Deployment GitHub | ${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-?}/deployments |"
    if [[ -n "$MESSAGE" ]]; then echo; echo "> $(md "$MESSAGE")"; fi
  } >"$RAPPORT"
  cat "$RAPPORT" >>"$SUMMARY"
}

# --- proxy ---

obtenir_jeton() {
  local rep jeton sep='?'
  [[ "${ACTIONS_ID_TOKEN_REQUEST_URL:-}" == *\?* ]] && sep='&'
  rep="$(curl -sS --max-time 20 -H "Authorization: Bearer ${ACTIONS_ID_TOKEN_REQUEST_TOKEN:-}" \
    "${ACTIONS_ID_TOKEN_REQUEST_URL:-}${sep}audience=$(jq -rn --arg a "$DEP_AUDIENCE" '$a|@uri')")" || return 1
  jeton="$(jq -er '.value' <<<"$rep")" || return 1
  printf '%s' "$jeton"
}

# proxy METHODE CHEMIN [CORPS] -> HTTP_CODE, HTTP_BODY. Un jeton neuf à chaque appel (durée de vie courte).
proxy() {
  local jeton args=()
  jeton="$(obtenir_jeton)" || { HTTP_CODE=000; HTTP_BODY=""; MESSAGE="Jeton OIDC indisponible (permission id-token: write ?)"; return 1; }
  printf '::add-mask::%s\n' "$jeton"
  [[ -n "${3:-}" ]] && args=(--data "$3")
  HTTP_CODE="$(curl -sS --max-time 30 -o "$TMP/rep" -w '%{http_code}' -X "$1" \
    -H "Authorization: Bearer $jeton" -H 'Content-Type: application/json' "${args[@]}" "$DEP_URL_PROXY$2" 2>/dev/null)" || HTTP_CODE=000
  HTTP_BODY="$(cat "$TMP/rep" 2>/dev/null || true)"
  [[ "$HTTP_CODE" == 2* ]]
}

# proxy_retry : les appels sont idempotents (clé d'idempotence), on réessaie sur panne réseau et 502-504.
proxy_retry() {
  local i
  for i in 1 2 3; do
    proxy "$@" && return 0
    case "$HTTP_CODE" in 000|502|503|504) sleep "${DEP_POLL_RETRY:-3}" ;; *) return 1 ;; esac
  done
  return 1
}

# Attend un état terminal du déploiement proxy $1. Écrit FIN_STATUT. Plafond global DEP_DELAI.
attendre() {
  local id="$1" debut=$SECONDS
  FIN_STATUT=""
  while :; do
    if proxy GET "/v1/deployments/$id"; then
      FIN_STATUT="$(jq -r '.statut' <<<"$HTTP_BODY")"
      SANTE="$(jq -r '.sante // ""' <<<"$HTTP_BODY")"
      COMMIT="$(jq -r '.commit // ""' <<<"$HTTP_BODY")"
      local u; u="$(jq -r '.url_coolify // ""' <<<"$HTTP_BODY")"; [[ -n "$u" ]] && URL_COOLIFY="$u"
      [[ "$FIN_STATUT" =~ ^($NONTERMINAUX)$ ]] || return 0
      journal "… $FIN_STATUT (santé: ${SANTE:-n/a})"
    elif [[ "$HTTP_CODE" != 000 && "$HTTP_CODE" != 502 && "$HTTP_CODE" != 503 && "$HTTP_CODE" != 504 ]]; then
      MESSAGE="Lecture du déploiement $id refusée: $(erreur_proxy "$HTTP_BODY")"; FIN_STATUT=erreur; return 1
    fi
    if (( SECONDS - debut >= DEP_DELAI )); then FIN_STATUT=delai_depasse; return 0; fi
    sleep "$DEP_POLL"
  done
}

rollback() {
  local t0=$SECONDS id
  journal "Rollback demandé"
  if ! proxy_retry POST "/v1/deployments/$DEP_ID/rollback"; then
    ROLLBACK_RES="refusé: $(erreur_proxy "$HTTP_BODY")"
    MESSAGE="${MESSAGE:+$MESSAGE. }Rollback impossible (${ROLLBACK_RES}). Intervention manuelle requise."
    return 1
  fi
  id="$(jq -er 'select(type=="object") | .id | select(type=="string" and length>0)' <<<"$HTTP_BODY" 2>/dev/null)" || id=""
  if [[ -z "$id" ]]; then
    ROLLBACK_RES="réponse sans identifiant ($(extrait "$HTTP_BODY"))"
    MESSAGE="${MESSAGE:+$MESSAGE. }Rollback non suivi : intervention manuelle requise."
    return 1
  fi
  attendre "$id"
  T_ROLLBACK=$((SECONDS - t0))
  if [[ "$FIN_STATUT" == termine ]]; then
    ROLLBACK_RES="restauré (ancienne valeur rétablie, migrations de données non annulées)"
    STATUT=restaure
    return 0
  fi
  ROLLBACK_RES="échec du rollback ($FIN_STATUT)"
  MESSAGE="${MESSAGE:+$MESSAGE. }Le rollback a échoué : intervention manuelle requise."
  return 1
}

main() {
  url_https_ou_local "$DEP_URL_PROXY" || { MESSAGE="url_proxy doit être en HTTPS"; return 1; }
  local cle body t0=$SECONDS
  cle="${GITHUB_RUN_ID:-0}-${GITHUB_RUN_ATTEMPT:-1}-$DEP_RESSOURCE"
  body="$(jq -nc --arg r "$DEP_RESSOURCE" --arg v "$DEP_VALEUR" --arg c "$cle" --argjson rb "$([[ "${DEP_ROLLBACK:-false}" == true ]] && echo true || echo false)" \
    '{ressource:$r, valeur:$v, cle_idempotence:$c, rollback:$rb}')"
  if ! proxy_retry POST /v1/deployments "$body"; then
    MESSAGE="${MESSAGE:-Proxy ($DEP_URL_PROXY/v1/deployments): $(erreur_proxy "$HTTP_BODY")}"
    erreur_gha "$MESSAGE"
    return 1
  fi
  DEP_ID="$(jq -er 'select(type=="object") | .id | select(type=="string" and length>0)' <<<"$HTTP_BODY" 2>/dev/null)" || DEP_ID=""
  if [[ -z "$DEP_ID" ]]; then
    MESSAGE="Réponse du proxy sans identifiant de déploiement (HTTP $HTTP_CODE, corps: $(extrait "$HTTP_BODY"))"
    erreur_gha "$MESSAGE"
    return 1
  fi
  ANCIENNE="$(jq -r '.ancienne_valeur // ""' <<<"$HTTP_BODY")"
  URL_COOLIFY="$(jq -r '.url_coolify // ""' <<<"$HTTP_BODY")"
  journal "Déploiement $DEP_ID lancé"

  attendre "$DEP_ID"
  T_DEPLOIEMENT=$((SECONDS - t0))
  local echec=""
  if [[ "$FIN_STATUT" != termine ]]; then
    echec="Déploiement Coolify : ${FIN_STATUT:-inconnu}"
    [[ "$FIN_STATUT" == erreur ]] && echec="$MESSAGE"
  elif [[ "$HC_ACTIF" == true ]]; then
    local t1=$SECONDS attendu="${HC_ATTENDU:-$DEP_VALEUR}"
    [[ -z "$attendu" ]] && attendu="$DEP_VALEUR"
    if hc_boucle "${HC_URL:?healthcheck_url requis}" "${HC_CODE:-200}" "${HC_JSONPATH:-}" "${HC_OPERATEUR:-egal}" "$attendu" \
        "${HC_DELAI:-300}" "${HC_ESSAIS:-30}" "${HC_INTERVALLE:-10}"; then
      HC_RES="réussi après $HC_TENTATIVES tentative(s)"; HC_VAL="$HC_VALEUR"
    else
      HC_RES="échec après $HC_TENTATIVES tentative(s) (HTTP $HC_CODE)"; HC_VAL="$HC_VALEUR"
      echec="Healthcheck en échec"
    fi
    T_HC=$((SECONDS - t1))
  fi

  if [[ -z "$echec" ]]; then STATUT=reussi; return 0; fi
  STATUT=echec
  MESSAGE="$echec"
  erreur_gha "$echec"
  if [[ "${DEP_ROLLBACK:-false}" == true && -n "$DEP_ID" ]]; then rollback; fi
  return 1
}

main
exit $?
