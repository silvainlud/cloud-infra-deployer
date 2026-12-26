#!/usr/bin/env bash
# Soumet la tâche « deploiement » à la gateway (POST /api/tasks) : met à jour la variable, déploie, attend, healthcheck, rollback éventuel, rapport.
# Entrées par variables d'environnement (jamais interpolées dans un shell par le workflow) :
#   DEP_RESSOURCE DEP_VALEUR DEP_ENVIRONNEMENT DEP_URL_PROXY DEP_AUDIENCE DEP_ROLLBACK DEP_DELAI
#   HC_ACTIF HC_URL HC_JSONPATH HC_CODE HC_ATTENDU HC_OPERATEUR HC_DELAI HC_ESSAIS HC_INTERVALLE
#   DEP_GH_ID DEP_POLL (secondes entre deux interrogations, défaut 10)
#   DEP_URL_UI (URL publique de l'interface du deployer, pour le lien vers la page du run)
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
DEP_URL_UI="${DEP_URL_UI:-https://deployer.project.silvain.eu}"; DEP_URL_UI="${DEP_URL_UI%/}"
DEP_TOLERER_COUPURE="${DEP_TOLERER_COUPURE:-false}"
HC_ACTIF="${HC_ACTIF:-false}"
OUT="${GITHUB_OUTPUT:-/dev/null}"
SUMMARY="${GITHUB_STEP_SUMMARY:-/dev/null}"
TMP="$(mktemp -d)"
RAPPORT="${RUNNER_TEMP:-$TMP}/rapport-deploiement.md"

STATUT=echec; MESSAGE=""; DEP_ID=""; RUN_ID=""; RUN_URL=""; ANCIENNE=""; URL_COOLIFY=""; SANTE=""; ETAT_COOLIFY=""; ERREUR_PROXY=""; COMMIT=""; HC_RES="non demandé"; HC_VAL=""
ROLLBACK_RES=""; T_DEPLOIEMENT=0; T_HC=0; T_ROLLBACK=0; DEBUT=$SECONDS
ETAPES=()   # « emoji|libellé|résultat|durée en s » pour le récapitulatif et le rapport
etape() { ETAPES+=("$1|$2|$3|$4"); }

recap_console() {
  local e ico lib res d
  echo
  echo "━━━━━━━━━━━━━━━━ 📝 Récapitulatif ━━━━━━━━━━━━━━━━"
  [[ -n "$RUN_ID" ]] && echo "  🆔 Run deployer : $RUN_ID${RUN_URL:+ · $RUN_URL}"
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
    printf 'run_id=%s\n' "$RUN_ID"
    printf 'run_url=%s\n' "$RUN_URL"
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
    if [[ -n "$RUN_ID" ]]; then echo "| Run deployer | [\`$RUN_ID\`]($RUN_URL) |"; else echo "| Run deployer | aucun |"; fi
    echo "| Ressource | \`$(md "$DEP_RESSOURCE")\` |"
    echo "| Environnement | $(md "$DEP_ENVIRONNEMENT") |"
    echo "| Nouvelle valeur | \`$(md "$DEP_VALEUR")\` |"
    echo "| Ancienne valeur | $([[ -n "$ANCIENNE" ]] && echo "\`$(md "$ANCIENNE")\`" || echo "inconnue") |"
    echo "| Commit | \`${GITHUB_SHA:-?}\` |"
    echo "| Déploiement (id interne) | \`${DEP_ID:-aucun}\` |"
    echo "| Déploiement Coolify | ${ETAT_COOLIFY:-n/a} |"
    echo "| Santé Coolify | ${SANTE:-n/a} |"
    echo "| Durée du déploiement | $(duree_txt "$T_DEPLOIEMENT") |"
    echo "| Healthcheck | $(md "$HC_RES")$([[ -n "$HC_VAL" ]] && echo " (valeur lue : \`$(md "$HC_VAL")\`)") |"
    [[ "$HC_ACTIF" == true ]] && echo "| Durée du healthcheck | $(duree_txt "$T_HC") |"
    [[ -n "$ROLLBACK_RES" ]] && echo "| Rollback | $(md "$ROLLBACK_RES") ($(duree_txt "$T_ROLLBACK")) |"
    echo "| Durée totale | $(duree_txt "$((SECONDS - DEBUT))") |"
    echo "| Run GitHub Actions | ${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-?}/actions/runs/${GITHUB_RUN_ID:-0} |"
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

# Soumet une tâche (POST /api/tasks) et ramène son identifiant dans TACHE_ID. Mêmes retries que `proxy_retry`.
soumettre() { # pipeline paramètres_json
  local corps
  corps="$(jq -nc --arg p "$1" --argjson params "$2" '{pipeline: $p, params: $params}')"
  proxy_retry POST /api/tasks "$corps" || return 1
  TACHE_ID="$(jq -er 'select(type=="object") | .id | select(type=="string" and length>0)' <<<"$HTTP_BODY" 2>/dev/null)" || TACHE_ID=""
  [[ -n "$TACHE_ID" ]] && return 0
  MESSAGE="Réponse de la gateway sans identifiant de tâche (HTTP $HTTP_CODE, corps: $(extrait "$HTTP_BODY"))"
  return 1
}

# Attend la fin de la tâche $1 (GET /api/tasks/{id}/result : 202 tant qu'elle tourne, 200 une fois finie). Le résultat est la vue du
# déploiement : écrit FIN_STATUT (termine, echec, …), SANTE, ETAT_COOLIFY, ERREUR_PROXY, COMMIT, URL_COOLIFY, RES_DEP_ID, RES_ANCIENNE.
# Plafond global DEP_DELAI.
attendre() {
  local id="$1" debut=$SECONDS coupure_debut="" coupures=0
  DERNIER_STATUT=""; DERNIER_LOG=$SECONDS
  FIN_STATUT=""; RES_DEP_ID=""; RES_ANCIENNE=""
  while :; do
    if proxy GET "/api/tasks/$id/result"; then
      if [[ -n "$coupure_debut" ]]; then
        info "✅ la gateway répond de nouveau après $(chrono $((SECONDS - coupure_debut))) de coupure ($coupures tentative(s)) : lecture du résultat du run $id"
        coupure_debut=""; coupures=0
      fi
      if [[ "$HTTP_CODE" == 200 ]]; then
        FIN_STATUT="$(jq -r '.resultat.statut // ""' <<<"$HTTP_BODY")"
        if [[ -z "$FIN_STATUT" ]]; then
          # Refus constaté à l'exécution (résultat.erreur) ou tâche interrompue : pas de vue de déploiement.
          local etat; etat="$(jq -r '.statut // ""' <<<"$HTTP_BODY")"
          MESSAGE="Run $id $([[ "$etat" == interrupted ]] && echo interrompue || echo "en échec") : $(jq -r '.resultat.erreur.message // .resume // "sans résultat"' <<<"$HTTP_BODY")"
          FIN_STATUT=erreur; return 1
        fi
        SANTE="$(jq -r '.resultat.sante // ""' <<<"$HTTP_BODY")"
        ETAT_COOLIFY="$(jq -r '.resultat.etat_coolify // ""' <<<"$HTTP_BODY")"
        ERREUR_PROXY="$(jq -r '.resultat.erreur // ""' <<<"$HTTP_BODY")"
        COMMIT="$(jq -r '.resultat.commit // ""' <<<"$HTTP_BODY")"
        RES_DEP_ID="$(jq -r '.resultat.deploiement_id // ""' <<<"$HTTP_BODY")"
        RES_ANCIENNE="$(jq -r '.resultat.ancienne_valeur // ""' <<<"$HTTP_BODY")"
        local u; u="$(jq -r '.resultat.url_coolify // ""' <<<"$HTTP_BODY")"; [[ -n "$u" ]] && URL_COOLIFY="$u"
        return 0
      fi
      if [[ "$DERNIER_STATUT" != en_cours || $((SECONDS - DERNIER_LOG)) -ge 60 ]]; then
        info "⏳ [$(chrono $((SECONDS - debut)))] run $id en cours (déploiement Coolify et santé suivis par la gateway)"
        DERNIER_STATUT=en_cours; DERNIER_LOG=$SECONDS
      fi
    elif [[ "$HTTP_CODE" != 000 && "$HTTP_CODE" != 502 && "$HTTP_CODE" != 503 && "$HTTP_CODE" != 504 \
      && ! ( "$DEP_TOLERER_COUPURE" == true && "$HTTP_CODE" == 404 ) ]]; then
      MESSAGE="Lecture du run $id refusée: $(erreur_proxy "$HTTP_BODY")"; FIN_STATUT=erreur; return 1
    else
      # Coupure de l'API (la gateway se redéploie, ou le réseau tombe) : on réessaie après la pause habituelle, jusqu'au plafond global.
      # Au redémarrage, la gateway reprend la tâche et la conclut : le résultat final se lit alors normalement.
      coupures=$((coupures + 1))
      if [[ -z "$coupure_debut" ]]; then
        coupure_debut=$SECONDS
        info "🔌 gateway injoignable (HTTP $HTTP_CODE) : redéploiement en cours, nouvelle tentative toutes les ${DEP_POLL} s"
      elif (( coupures % 6 == 0 )); then
        info "🔌 toujours injoignable depuis $(chrono $((SECONDS - coupure_debut))) (HTTP $HTTP_CODE, $coupures tentatives)"
      fi
    fi
    if (( SECONDS - debut >= DEP_DELAI )); then
      FIN_STATUT=delai_depasse
      ERREUR_PROXY="délai de l'action dépassé (${DEP_DELAI} s) : le run $id n'est pas terminé"
      return 0
    fi
    sleep "$DEP_POLL"
  done
}

rollback() {
  local t0=$SECONDS id
  groupe "↩️ Rollback : restauration de l'ancienne valeur (${ANCIENNE:-inconnue})"
  if ! soumettre deploiement-retour-arriere "$(jq -nc --arg id "$DEP_ID" '{id: $id}')"; then
    ROLLBACK_RES="refusé: ${MESSAGE:-$(erreur_proxy "$HTTP_BODY")}"; MESSAGE=""
    MESSAGE="${MESSAGE:+$MESSAGE. }Rollback impossible (${ROLLBACK_RES}). Intervention manuelle requise."
    fin_groupe; etape "↩️" "Rollback" "❌ refusé" "$((SECONDS - t0))"; erreur_gha "↩️ $MESSAGE"
    return 1
  fi
  id="$TACHE_ID"
  info "📡 run de retour arrière $id lancé"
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
  if ! soumettre deploiement "$body"; then
    MESSAGE="${MESSAGE:-Gateway ($DEP_URL_PROXY/api/tasks): $(erreur_proxy "$HTTP_BODY")}"
    fin_groupe; etape "📡" "Demande à la gateway" "❌ refusée" "$((SECONDS - t0))"
    erreur_gha "❌ $MESSAGE"
    return 1
  fi
  local tache="$TACHE_ID"
  RUN_ID="$tache"; RUN_URL="$DEP_URL_UI/runs/$tache"
  info "🔐 jeton OIDC obtenu (masqué)"
  info "🆔 Run deployer : $tache ($RUN_URL)"
  info "✅ acceptée (HTTP $HTTP_CODE)"
  fin_groupe
  etape "📡" "Demande à la gateway" "✅ acceptée" "$((SECONDS - t0))"

  groupe "⏳ Déploiement Coolify en cours"
  t0=$SECONDS
  attendre "$tache"
  T_DEPLOIEMENT=$((SECONDS - t0))
  DEP_ID="$RES_DEP_ID"; ANCIENNE="$RES_ANCIENNE"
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
