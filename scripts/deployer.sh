#!/usr/bin/env bash
# Appelle le proxy : met à jour la variable, déploie, attend, healthcheck, rollback éventuel, rapport.
# Entrées par variables d'environnement (jamais interpolées dans un shell par le workflow) :
#   DEP_RESSOURCE DEP_VALEUR DEP_ENVIRONNEMENT DEP_URL_PROXY DEP_AUDIENCE DEP_ROLLBACK DEP_DELAI
#   HC_ACTIF HC_URL HC_JSONPATH HC_CODE HC_ATTENDU HC_OPERATEUR HC_DELAI HC_ESSAIS HC_INTERVALLE
#   DEP_GH_ID DEP_POLL (secondes entre deux interrogations, défaut 10)
#   DEP_TOLERER_COUPURE (true : une réponse 404 pendant l'attente est une coupure transitoire, pour la gateway qui se redéploie elle-même)
# shellcheck disable=SC2034
set -uo pipefail
# shellcheck source=lib.sh
. "$(dirname "$0")/lib.sh"

: "${DEP_RESSOURCE:?}" "${DEP_VALEUR:?}" "${DEP_ENVIRONNEMENT:?}" "${DEP_URL_PROXY:?}"
DEP_URL_PROXY="${DEP_URL_PROXY%/}"
DEP_AUDIENCE="${DEP_AUDIENCE:-deploy-gateway}"
DEP_DELAI="${DEP_DELAI:-1800}"
DEP_POLL="${DEP_POLL:-10}"
DEP_TOLERER_COUPURE="${DEP_TOLERER_COUPURE:-false}"
HC_ACTIF="${HC_ACTIF:-false}"
OUT="${GITHUB_OUTPUT:-/dev/null}"
SUMMARY="${GITHUB_STEP_SUMMARY:-/dev/null}"
TMP="$(mktemp -d)"
RAPPORT="${RUNNER_TEMP:-$TMP}/rapport-deploiement.md"

STATUT=echec; MESSAGE=""; DEP_ID=""; ANCIENNE=""; URL_COOLIFY=""; SANTE=""; ETAT_COOLIFY=""; ERREUR_PROXY=""; COMMIT=""; HC_RES="non demandé"; HC_VAL=""
ROLLBACK_RES=""; T_DEPLOIEMENT=0; T_HC=0; T_ROLLBACK=0; DEBUT=$SECONDS
ETAPES=()   # « emoji|libellé|résultat|durée en s » pour le récapitulatif et le rapport
etape() { ETAPES+=("$1|$2|$3|$4"); }
NONTERMINAUX='en_attente|en_cours'

recap_console() {
  local e ico lib res d
  echo
  echo "━━━━━━━━━━━━━━━━ 📝 Récapitulatif ━━━━━━━━━━━━━━━━"
  for e in "${ETAPES[@]:-}"; do
    [[ -z "$e" ]] && continue
    IFS='|' read -r ico lib res d <<<"$e"
    printf '  %s %-34s %-22s %s\n' "$ico" "$lib" "$res" "$(chrono "$d")"
  done
  case "$STATUT" in
    reussi) echo "  ✅ Déploiement réussi en $(chrono $((SECONDS - DEBUT))) : $DEP_RESSOURCE → $DEP_VALEUR" ;;
    restaure) echo "  ↩️  Échec, ancienne valeur restaurée (${ANCIENNE:-?}) en $(chrono $((SECONDS - DEBUT)))" ;;
    *) echo "  ❌ Échec en $(chrono $((SECONDS - DEBUT)))${MESSAGE:+ : $MESSAGE}" ;;
  esac
}

fin() {
  local rc=$?
  recap_console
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
    echo "| Déploiement Coolify | ${ETAT_COOLIFY:-n/a} |"
    echo "| Santé Coolify | ${SANTE:-n/a} |"
    echo "| Durée du déploiement | $(duree_txt "$T_DEPLOIEMENT") |"
    echo "| Healthcheck | $(md "$HC_RES")$([[ -n "$HC_VAL" ]] && echo " (valeur lue : \`$(md "$HC_VAL")\`)") |"
    [[ "$HC_ACTIF" == true ]] && echo "| Durée du healthcheck | $(duree_txt "$T_HC") |"
    [[ -n "$ROLLBACK_RES" ]] && echo "| Rollback | $(md "$ROLLBACK_RES") ($(duree_txt "$T_ROLLBACK")) |"
    echo "| Durée totale | $(duree_txt "$((SECONDS - DEBUT))") |"
    echo "| Run | ${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-?}/actions/runs/${GITHUB_RUN_ID:-0} |"
    [[ -n "$URL_COOLIFY" ]] && echo "| Coolify | $URL_COOLIFY |"
    [[ -n "$DEP_GH_ID" ]] && echo "| Deployment GitHub | ${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-?}/deployments |"
    if [[ ${#ETAPES[@]} -gt 0 ]]; then
      echo; echo "### Étapes"; echo
      echo "| | Étape | Résultat | Durée |"
      echo "|---|---|---|---|"
      local e ico lib res d
      for e in "${ETAPES[@]}"; do
        IFS='|' read -r ico lib res d <<<"$e"
        echo "| $ico | $(md "$lib") | $(md "$res") | $(chrono "$d") |"
      done
    fi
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
  DERNIER_STATUT=""; DERNIER_LOG=$SECONDS
  FIN_STATUT=""
  while :; do
    if proxy GET "/v1/deployments/$id"; then
      FIN_STATUT="$(jq -r '.statut' <<<"$HTTP_BODY")"
      SANTE="$(jq -r '.sante // ""' <<<"$HTTP_BODY")"
      ETAT_COOLIFY="$(jq -r '.etat_coolify // ""' <<<"$HTTP_BODY")"
      ERREUR_PROXY="$(jq -r '.erreur // ""' <<<"$HTTP_BODY")"
      COMMIT="$(jq -r '.commit // ""' <<<"$HTTP_BODY")"
      local u; u="$(jq -r '.url_coolify // ""' <<<"$HTTP_BODY")"; [[ -n "$u" ]] && URL_COOLIFY="$u"
      [[ "$FIN_STATUT" =~ ^($NONTERMINAUX)$ ]] || return 0
      if [[ "$FIN_STATUT" != "$DERNIER_STATUT" || $((SECONDS - DERNIER_LOG)) -ge 60 ]]; then
        info "⏳ [$(chrono $((SECONDS - debut)))] $FIN_STATUT · déploiement Coolify : ${ETAT_COOLIFY:-n/a} · santé : ${SANTE:-n/a}"
        DERNIER_STATUT="$FIN_STATUT"; DERNIER_LOG=$SECONDS
      fi
    elif [[ "$HTTP_CODE" != 000 && "$HTTP_CODE" != 502 && "$HTTP_CODE" != 503 && "$HTTP_CODE" != 504 \
      && ! ( "$DEP_TOLERER_COUPURE" == true && "$HTTP_CODE" == 404 ) ]]; then
      MESSAGE="Lecture du déploiement $id refusée: $(erreur_proxy "$HTTP_BODY")"; FIN_STATUT=erreur; return 1
    fi
    if (( SECONDS - debut >= DEP_DELAI )); then
      FIN_STATUT=delai_depasse
      ERREUR_PROXY="délai de l'action dépassé (${DEP_DELAI} s) : dernier état du proxy « ${DERNIER_STATUT:-?} », déploiement Coolify « ${ETAT_COOLIFY:-?} », santé « ${SANTE:-?} »"
      return 0
    fi
    sleep "$DEP_POLL"
  done
}

rollback() {
  local t0=$SECONDS id
  groupe "↩️ Rollback : restauration de l'ancienne valeur (${ANCIENNE:-inconnue})"
  if ! proxy_retry POST "/v1/deployments/$DEP_ID/rollback"; then
    ROLLBACK_RES="refusé: $(erreur_proxy "$HTTP_BODY")"
    MESSAGE="${MESSAGE:+$MESSAGE. }Rollback impossible (${ROLLBACK_RES}). Intervention manuelle requise."
    fin_groupe; etape "↩️" "Rollback" "❌ refusé" "$((SECONDS - t0))"; erreur_gha "↩️ $MESSAGE"
    return 1
  fi
  id="$(jq -er 'select(type=="object") | .id | select(type=="string" and length>0)' <<<"$HTTP_BODY" 2>/dev/null)" || id=""
  if [[ -z "$id" ]]; then
    ROLLBACK_RES="réponse sans identifiant ($(extrait "$HTTP_BODY"))"
    MESSAGE="${MESSAGE:+$MESSAGE. }Rollback non suivi : intervention manuelle requise."
    fin_groupe; etape "↩️" "Rollback" "❌ sans identifiant" "$((SECONDS - t0))"; erreur_gha "↩️ $MESSAGE"
    return 1
  fi
  info "📡 rollback $id lancé"
  attendre "$id"
  T_ROLLBACK=$((SECONDS - t0))
  if [[ "$FIN_STATUT" == termine ]]; then
    ROLLBACK_RES="restauré (ancienne valeur rétablie, migrations de données non annulées)"
    STATUT=restaure
    info "↩️ ancienne valeur rétablie ; les migrations de données ne sont pas annulées"
    fin_groupe; etape "↩️" "Rollback" "✅ restauré" "$T_ROLLBACK"
    printf '::warning::↩️ Rollback effectué : %s est revenu à %s\n' "$DEP_RESSOURCE" "${ANCIENNE:-?}"
    return 0
  fi
  ROLLBACK_RES="échec du rollback ($FIN_STATUT)"
  MESSAGE="${MESSAGE:+$MESSAGE. }Le rollback a échoué : intervention manuelle requise."
  fin_groupe; etape "↩️" "Rollback" "❌ $FIN_STATUT" "$T_ROLLBACK"; erreur_gha "↩️ $MESSAGE"
  return 1
}

main() {
  local t_prep=$SECONDS cle body t0 t1
  groupe "🔎 Préparation et validation des entrées"
  info "📦 Ressource      : $DEP_RESSOURCE"
  info "🌍 Environnement  : $DEP_ENVIRONNEMENT"
  info "🏷️  Valeur         : $DEP_VALEUR"
  info "📂 Dépôt / ref    : ${GITHUB_REPOSITORY:-?} @ ${GITHUB_REF:-${GITHUB_SHA:0:7}}"
  info "📡 Proxy          : $DEP_URL_PROXY (audience $DEP_AUDIENCE)"
  info "🩺 Healthcheck    : $([[ "$HC_ACTIF" == true ]] && echo "activé (${HC_URL:-?}${HC_JSONPATH:+, $HC_JSONPATH})" || echo "désactivé")"
  info "↩️  Rollback       : $([[ "${DEP_ROLLBACK:-false}" == true ]] && echo "activé" || echo "désactivé")"
  if ! url_https_ou_local "$DEP_URL_PROXY"; then
    MESSAGE="url_proxy doit être en HTTPS"
    fin_groupe; etape "🔎" "Préparation" "❌ entrées invalides" 0; erreur_gha "❌ $MESSAGE"
    return 1
  fi
  cle="${GITHUB_RUN_ID:-0}-${GITHUB_RUN_ATTEMPT:-1}-$DEP_RESSOURCE"
  body="$(jq -nc --arg r "$DEP_RESSOURCE" --arg v "$DEP_VALEUR" --arg c "$cle" --argjson rb "$([[ "${DEP_ROLLBACK:-false}" == true ]] && echo true || echo false)" \
    '{ressource:$r, valeur:$v, cle_idempotence:$c, rollback:$rb}')"
  info "🔑 Clé d'idempotence : $cle"
  fin_groupe
  etape "🔎" "Préparation" "✅ ok" "$((SECONDS - t_prep))"

  t0=$SECONDS
  groupe "🔐 Jeton OIDC et 📡 demande au proxy"
  if ! proxy_retry POST /v1/deployments "$body"; then
    MESSAGE="${MESSAGE:-Proxy ($DEP_URL_PROXY/v1/deployments): $(erreur_proxy "$HTTP_BODY")}"
    fin_groupe; etape "📡" "Demande au proxy" "❌ refusée" "$((SECONDS - t0))"
    erreur_gha "❌ $MESSAGE"
    return 1
  fi
  DEP_ID="$(jq -er 'select(type=="object") | .id | select(type=="string" and length>0)' <<<"$HTTP_BODY" 2>/dev/null)" || DEP_ID=""
  if [[ -z "$DEP_ID" ]]; then
    MESSAGE="Réponse du proxy sans identifiant de déploiement (HTTP $HTTP_CODE, corps: $(extrait "$HTTP_BODY"))"
    fin_groupe; etape "📡" "Demande au proxy" "❌ sans identifiant" "$((SECONDS - t0))"
    erreur_gha "❌ $MESSAGE"
    return 1
  fi
  ANCIENNE="$(jq -r '.ancienne_valeur // ""' <<<"$HTTP_BODY")"
  URL_COOLIFY="$(jq -r '.url_coolify // ""' <<<"$HTTP_BODY")"
  info "🔐 jeton OIDC obtenu (masqué)"
  info "✅ accepté (HTTP $HTTP_CODE) : déploiement $DEP_ID, ancienne valeur ${ANCIENNE:-inconnue}"
  fin_groupe
  etape "📡" "Demande au proxy" "✅ acceptée" "$((SECONDS - t0))"

  groupe "⏳ Déploiement Coolify en cours"
  t0=$SECONDS
  attendre "$DEP_ID"
  T_DEPLOIEMENT=$((SECONDS - t0))
  local echec=""
  if [[ "$FIN_STATUT" != termine ]]; then
    echec="Déploiement Coolify : ${FIN_STATUT:-inconnu}${ERREUR_PROXY:+ (${ERREUR_PROXY})}"
    [[ "$FIN_STATUT" == erreur ]] && echec="$MESSAGE"
    info "❌ $echec"
    fin_groupe; etape "⏳" "Déploiement Coolify" "❌ ${FIN_STATUT:-inconnu}" "$T_DEPLOIEMENT"
  else
    info "✅ déploiement terminé · déploiement Coolify : ${ETAT_COOLIFY:-n/a} · santé : ${SANTE:-n/a}${COMMIT:+ · commit ${COMMIT:0:7}}"
    [[ "$HC_ACTIF" == true ]] && info "🩺 le healthcheck HTTP démarre maintenant"
    fin_groupe; etape "⏳" "Déploiement Coolify" "✅ terminé" "$T_DEPLOIEMENT"
    if [[ "$HC_ACTIF" == true ]]; then
      local attendu="${HC_ATTENDU:-$DEP_VALEUR}"
      [[ -z "$attendu" ]] && attendu="$DEP_VALEUR"
      t1=$SECONDS
      groupe "🩺 Healthcheck de donnée"
      info "URL : ${HC_URL:?healthcheck_url requis}"
      info "Attendu : HTTP ${HC_CODE:-200}${HC_JSONPATH:+, ${HC_JSONPATH} ${HC_OPERATEUR:-egal} « $attendu »}"
      if hc_boucle "$HC_URL" "${HC_CODE:-200}" "${HC_JSONPATH:-}" "${HC_OPERATEUR:-egal}" "$attendu" \
          "${HC_DELAI:-300}" "${HC_ESSAIS:-30}" "${HC_INTERVALLE:-10}"; then
        HC_RES="réussi après $HC_TENTATIVES tentative(s)"; HC_VAL="$HC_VALEUR"
        T_HC=$((SECONDS - t1)); fin_groupe; etape "🩺" "Healthcheck" "✅ $HC_TENTATIVES tentative(s)" "$T_HC"
      else
        HC_RES="échec après $HC_TENTATIVES tentative(s) (HTTP $HC_CODE)"; HC_VAL="$HC_VALEUR"
        echec="Healthcheck en échec"
        T_HC=$((SECONDS - t1)); fin_groupe; etape "🩺" "Healthcheck" "❌ $HC_TENTATIVES tentative(s)" "$T_HC"
      fi
    fi
  fi

  if [[ -z "$echec" ]]; then
    STATUT=reussi
    printf '::notice::✅ %s déployé en %s (%s)\n' "$DEP_RESSOURCE" "$(chrono $((SECONDS - DEBUT)))" "$DEP_VALEUR"
    return 0
  fi
  STATUT=echec
  MESSAGE="$echec"
  erreur_gha "❌ $echec"
  if [[ "${DEP_ROLLBACK:-false}" == true && -n "$DEP_ID" ]]; then rollback; fi
  return 1
}

main
exit $?
