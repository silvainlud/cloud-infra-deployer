#!/usr/bin/env bash
# Soumet à la gateway (tâche sauvegardes-synchronisation) le plan des sauvegardes (jobs.yaml résolu, sans secret) et attend le résultat.
# La gateway synchronise Databasus et Healthchecks.io avec SES secrets et SES URL : le plan n'en porte aucun.
#
# Variables : PLAN (fichier JSON produit par « deploy-gateway valider-sauvegardes --plan »), URL_PROXY, AUDIENCE, DELAI (s), COMMIT,
# APPLIQUER (true = écrire ; défaut false = simulation), SUPPRIMER_ORPHELINS (true : supprime les checks marqués absents de jobs.yaml).
# Résumé : sauvegardes-sync-summary.md et .json dans SUMMARY_DIR (défaut ${RUNNER_TEMP}/sauvegardes-sync-summary), écrits aussi en cas d'échec.
# Nécessite curl et jq. Code 1 si la synchronisation échoue. Les journaux n'affichent ni jeton ni contenu du plan.
set -euo pipefail

: "${PLAN:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=900}" "${COMMIT:=inconnu}" "${APPLIQUER:=false}" "${SUPPRIMER_ORPHELINS:=false}"
SUMMARY_DIR="${SUMMARY_DIR:-${RUNNER_TEMP:-/tmp}/sauvegardes-sync-summary}"
mkdir -p "$SUMMARY_DIR"
echo "summary-dir=$SUMMARY_DIR" >>"${GITHUB_OUTPUT:-/dev/null}"
RUN_URL="${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-inconnu}/actions/runs/${GITHUB_RUN_ID:-0}"
DEP_URL_UI="${DEP_URL_UI:-https://deploy.project.silvain.eu}"; DEP_URL_UI="${DEP_URL_UI%/}"   # interface du deployer : lien vers la page du run

id=""
etape="préparation"
message=""
reponse=""

echec() { message="$1"; echo "::error::❌ $1"; exit 1; }

EMOJI='def emoji: if . == "simulation" then "📝" elif . == "cree" or . == "mis_a_jour" then "✅" elif . == "inchange" then "⏭️" elif . == "echec" then "❌" elif . == "orphelin" then "👻" elif . == "supprime" then "🗑️" else "📝" end;'

ecrire_resume() {
  local code=$1 etat
  [ "$code" = 0 ] && etat=reussi || etat=echec
  local run_dep=""
  [ -z "$id" ] || run_dep="$DEP_URL_UI/runs/$id"
  local base='{}'
  if [ -n "$reponse" ] && [ -s "$reponse" ]; then base="$(cat "$reponse")"; fi
  local brut="$SUMMARY_DIR/.resume-brut.json" plan="${PLAN:-}"
  [ -s "${plan:-}" ] || { plan="$SUMMARY_DIR/.plan-vide.json"; echo '{}' >"$plan"; }
  jq -n --argjson r "$base" --arg id "$id" --arg c "$COMMIT" --arg w "${GITHUB_WORKFLOW:-}" --arg u "$RUN_URL" --arg ru "$run_dep" \
    --arg e "$etape" --arg m "$message" --arg s "$etat" --argjson d "$SECONDS" \
    '$r + {operation: (if $id == "" then null else $id end), commit: $c, workflow: $w, run_url: $u, run_deployer_url: (if $ru == "" then null else $ru end), duree_s: $d}
     + (if ($r.etat // "") == "" then {etat: $s, etape: $e, message: $m} else {} end)' >"$brut"
  # Vue groupée (par namespace, par type d'avertissement, par action) et Markdown : scripts/sauvegardes-resume.sh
  "$(dirname "${BASH_SOURCE[0]}")/sauvegardes-resume.sh" "$brut" "$plan" "$SUMMARY_DIR/sauvegardes-sync-summary.json" "$SUMMARY_DIR/sauvegardes-sync-summary.md"
  rm -f "$brut" "$SUMMARY_DIR/.plan-vide.json"
  # Récapitulatif groupé dans les journaux de l'action
  jq -r '.vue | "📊 \(.entete.verdict) · \(.entete.jobs_ok)/\(.entete.jobs_total) job(s) OK",
         (.par_namespace[]? | "   \(.statut) \(.nom) : \((.jobs + .fichiers) | map("\(.cle) \(.resultat)") | join(", "))"),
         (.a_traiter[]? | "   ❌ \(.titre) : \(.elements | join(", ")) → \(.conseil)"),
         (.avertissements[]? | "   ⚠️ \(.titre) : \(.resume)")' "$SUMMARY_DIR/sauvegardes-sync-summary.json" 2>/dev/null || true
  cat "$SUMMARY_DIR/sauvegardes-sync-summary.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
}
a_la_sortie() {
  local code=$?
  trap - EXIT
  ecrire_resume "$code" || echo "::warning::⚠️ résumé non écrit"
  [ -z "$reponse" ] || rm -f "$reponse"
  exit "$code"
}
trap a_la_sortie EXIT

command -v curl >/dev/null || echec "curl absent"
command -v jq >/dev/null || echec "jq absent"
: "${ACTIONS_ID_TOKEN_REQUEST_URL:?permissions: id-token: write requis}" "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:?}"
[ -s "$PLAN" ] || echec "plan introuvable ou vide : $PLAN"
jq -e '((.jobs // []) | length) + ((.fichiers // []) | length) > 0' "$PLAN" >/dev/null || echec "plan sans job (ni database ni files)"

dry=true
[ "$APPLIQUER" = true ] && dry=false
orph=false
[ "$SUPPRIMER_ORPHELINS" = true ] && orph=true
echo "::group::🔎 Plan"
echo "Commit ${COMMIT:0:7} · $(jq '(.jobs // []) | length' "$PLAN") job(s) database · $(jq '(.fichiers // []) | length' "$PLAN") job(s) files · $(jq '.namespaces | length' "$PLAN") namespace(s) · mode : $([ "$dry" = true ] && echo simulation || echo application)"
jq -r '(.jobs // [])[] | "  • \(.cle) → \(.namespace) (\(.chemin))"' "$PLAN"
jq -r '(.fichiers // [])[] | "  • \(.cle) (fichiers) → \(.namespace) (\(.machine // "data2") : \(.sources | length) source(s))"' "$PLAN"
echo "::endgroup::"
corps="$(jq -c --arg c "$COMMIT" --argjson d "$dry" --argjson o "$orph" '{commit: $c, dry_run: $d, supprimer_orphelins: $o, plan: .}' "$PLAN")"
# Tout est une tâche : sauvegardes-synchronisation (POST /api/tasks), résultat lu sur /api/tasks/<id>/result.
corps="$(jq -c --arg p sauvegardes-synchronisation '{pipeline: $p, params: .}' <<<"$corps")"

jeton() {
  local v
  v="$(curl -fsS -H "Authorization: Bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$AUDIENCE" | jq -r .value)"
  [ -n "$v" ] && [ "$v" != null ] || return 1
  echo "::add-mask::$v" >&2
  printf '%s' "$v"
}
etape="jeton OIDC"
echo "::group::🔐 Jeton OIDC (audience $AUDIENCE)"
jeton >/dev/null || { echo "::endgroup::"; echec "jeton OIDC refusé (permissions: id-token: write ?)"; }
echo "✅ jeton obtenu"
echo "::endgroup::"

limite=$((SECONDS + DELAI))
etape="envoi à la gateway"
echo "::group::🚀 Envoi à la gateway"
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' -X POST "$URL_PROXY/api/tasks" \
    -H "Authorization: Bearer $(jeton)" -H 'Content-Type: application/json' --data-binary "$corps" || echo 000)"
  case "$code" in
    202) id="$(jq -r .id "$tmp")"; rm -f "$tmp"; break ;;
    409|429|502|503|000)
      echo "⚠️ gateway occupée ou indisponible (HTTP $code), nouvel essai dans 15 s"
      rm -f "$tmp"
      [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé avant de pouvoir lancer la synchronisation (HTTP $code) — voir les logs de la gateway"; }
      sleep "${ATTENTE_REESSAI:-15}" ;;
    413) m="$(jq -r '.message // empty' "$tmp" 2>/dev/null || true)"; rm -f "$tmp"; echo "::endgroup::"; echec "refus de la gateway (HTTP 413) : $m ; plan envoyé : ${#corps} octets — voir les logs de la gateway" ;;
    *) m="$(jq -r '.message // empty' "$tmp" 2>/dev/null || true)"; rm -f "$tmp"; echo "::endgroup::"; echec "refus de la gateway (HTTP $code) : $m — voir les logs de la gateway" ;;
  esac
done
echo "id=$id" >>"${GITHUB_OUTPUT:-/dev/null}"
echo "🆔 run deployer $id lancé"
echo "::endgroup::"

etape="attente du résultat"
echo "::group::⏳ Attente du résultat (run deployer $id)"
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' "$URL_PROXY/api/tasks/$id/result" -H "Authorization: Bearer $(jeton)" || echo 000)"
  if [ "$code" = 200 ]; then
    # Résultat de la tâche : l'opération est sous .resultat ; un refus constaté à l'exécution devient un échec lisible.
    jq -c 'if (.resultat.etat // "") != "" then .resultat else {etat: "echec", erreur: (.resultat.erreur.message // .resume // "échec de la tâche")} end' "$tmp" >"$tmp.r" && mv "$tmp.r" "$tmp"
    etat="$(jq -r .etat "$tmp")"
    if [ "$etat" != en_cours ]; then
      echo "::endgroup::"
      # Le résumé attend le rapport sous .rapport
      reponse="$(mktemp)"
      jq '{etat, erreur, rapport}' "$tmp" >"$reponse"
      rm -f "$tmp"
      etape="résultat"
      jq -r "$EMOJI"'.rapport.elements[]? | "\(if (.action | contains("simulation")) then "simulation" else (.action | split(" ")[0]) end | emoji) \(.type) \(.cle) : \(.action)" + (if (.detail // "") != "" then " (\(.detail))" else "" end)' "$reponse"
      jq -r '.rapport.avertissements[]? | "::warning::⚠️ \(.)"' "$reponse"
      jq -r '.rapport.elements // [] | group_by(.action) | map("\(.[0].action) : \(length)") | "📊 bilan : " + (join(" · ") | if . == "" then "aucun élément" else . end)' "$reponse"
      echo "📎 résumé complet : artefact « ${NOM_ARTEFACT:-sauvegardes-sync-resume} » et résumé du job"
      if [ "$etat" = reussi ]; then echo "✅ synchronisation des sauvegardes réussie"; exit 0; fi
      # Les causes techniques (délai, réseau, réponse des API) ne sont que dans les journaux de la gateway : on ne reçoit ici qu'un code et l'opération.
      echec "synchronisation des sauvegardes en échec : $(jq -r '.erreur // ""' "$reponse") — détail dans les logs de la gateway (run deployer $id)"
    fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé (le run deployer $id peut encore être en cours) — voir les logs de la gateway (run deployer $id)"; }
  sleep "${ATTENTE_SONDAGE:-5}"
done
