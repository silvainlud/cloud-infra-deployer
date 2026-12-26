#!/usr/bin/env bash
# Envoie à la gateway le plan des crons (crons.yaml résolu, sans secret ni destination) et attend le résultat.
# La gateway synchronise les checks Healthchecks avec SES secrets ; elle rend, à l'appelant authentifié seulement, l'URL de ping de chaque cron.
#
# Variables : PLAN (fichier JSON produit par « deploy-gateway valider-crons --plan »), URL_PROXY, AUDIENCE, DELAI (s), COMMIT,
# APPLIQUER (true = écrire ; défaut false = simulation), SUPPRIMER_ORPHELINS (défaut true : le fichier poussé est la source de vérité),
# REPONSE (fichier où garder la réponse complète, URL de ping comprises, droits 600 ; défaut ${RUNNER_TEMP}/crons-reponse.json).
# Résumé : crons-sync-summary.md et .json dans SUMMARY_DIR (défaut ${RUNNER_TEMP}/crons-sync-summary), écrits aussi en cas d'échec, SANS URL de ping.
# Sorties : id, summary-dir, urls (JSON clé du cron → URL, masqué). Nécessite curl et jq. Code 1 si la synchronisation échoue.
# Les journaux n'affichent jamais de jeton, d'URL de ping ni d'UUID : chaque URL est masquée (::add-mask::) dès la réception.
set -euo pipefail
umask 077

: "${PLAN:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=900}" "${COMMIT:=inconnu}" "${APPLIQUER:=false}" "${SUPPRIMER_ORPHELINS:=true}"
SUMMARY_DIR="${SUMMARY_DIR:-${RUNNER_TEMP:-/tmp}/crons-sync-summary}"
REPONSE="${REPONSE:-${RUNNER_TEMP:-/tmp}/crons-reponse.json}"
mkdir -p "$SUMMARY_DIR"
echo "summary-dir=$SUMMARY_DIR" >>"${GITHUB_OUTPUT:-/dev/null}"
RUN_URL="${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-inconnu}/actions/runs/${GITHUB_RUN_ID:-0}"
DEP_URL_UI="${DEP_URL_UI:-https://deploy.project.silvain.eu}"; DEP_URL_UI="${DEP_URL_UI%/}"   # interface du deployer : lien vers la page du run

id=""
etape="préparation"
message=""
final=""

echec() { message="$1"; echo "::error::❌ $1"; exit 1; }

# Masque une valeur dans les journaux de l'exécution.
masquer() { printf '::add-mask::%s\n' "$1"; }

ecrire_resume() {
  local code=$1 etat base='{}' brut
  [ "$code" = 0 ] && etat=reussi || etat=echec
  local run_dep=""
  [ -z "$id" ] || run_dep="$DEP_URL_UI/runs/$id"
  # Jamais d'URL de ping dans le résumé (ni dans l'artefact) : url_ping est retiré, comme tout ce qui ressemble à un uuid de ping.
  if [ -n "$final" ] && [ -s "$final" ]; then base="$(jq -c 'del(.. | .url_ping?)' "$final")"; fi
  brut="$SUMMARY_DIR/.resume-brut.json"
  jq -n --argjson r "$base" --arg id "$id" --arg c "$COMMIT" --arg w "${GITHUB_WORKFLOW:-}" --arg u "$RUN_URL" --arg ru "$run_dep" \
    --arg e "$etape" --arg m "$message" --arg s "$etat" --argjson d "$SECONDS" \
    '$r + {operation: (if $id == "" then null else $id end), commit: $c, workflow: $w, run_url: $u, run_deployer_url: (if $ru == "" then null else $ru end), duree_s: $d}
     + (if ($r.etat // "") == "" then {etat: $s, etape: $e, message: $m} else {} end)' >"$SUMMARY_DIR/crons-sync-summary.json"
  rm -f "$brut"
  jq -r '
    def emoji: if . == "cree" or . == "mis_a_jour" or . == "adopte" then "✅" elif . == "inchange" then "⏭️" elif . == "pause" then "⏸️"
      elif . == "echec" then "❌" elif . == "orphelin" then "👻" elif . == "supprime" then "🗑️" else "📝" end;
    "## Crons Healthchecks · " + (if .etat == "reussi" then "✅ réussi" else "❌ échec" end),
    "",
    "- ressource : `\(.rapport.ressource // "?")` · mode : \(if (.rapport.dry_run // true) then "simulation (appliquer: false)" else "application" end)",
    "- commit `\((.commit // "")[0:7])` · opération `\(.operation // "-")` · [exécution](\(.run_url))" + (if .run_deployer_url then " · [run deployer \(.operation)](\(.run_deployer_url))" else "" end),
    (if (.erreur // "") != "" then "- erreur : \(.erreur)" elif (.message // "") != "" then "- \(.message)" else empty end),
    "",
    (if ((.rapport.elements // []) | length) > 0 then
      "| cron | check | état | détail |", "|---|---|---|---|",
      (.rapport.elements[] | "| \(.cle) | `\(.slug)` | \(.etat | emoji) \(.etat) | \(.detail // "") |")
     else empty end),
    (.rapport.avertissements[]? | "", "⚠️ \(.)")' "$SUMMARY_DIR/crons-sync-summary.json" >"$SUMMARY_DIR/crons-sync-summary.md"
  jq -r '.rapport.elements[]? | "\(.etat | if . == "echec" then "❌" else "•" end) \(.cle) : \(.etat)" + (if (.detail // "") != "" then " (\(.detail))" else "" end)' "$SUMMARY_DIR/crons-sync-summary.json" || true
  cat "$SUMMARY_DIR/crons-sync-summary.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
}
a_la_sortie() {
  local code=$?
  trap - EXIT
  ecrire_resume "$code" || echo "::warning::⚠️ résumé non écrit"
  [ -z "$final" ] || rm -f "$final"
  exit "$code"
}
trap a_la_sortie EXIT

command -v curl >/dev/null || echec "curl absent"
command -v jq >/dev/null || echec "jq absent"
: "${ACTIONS_ID_TOKEN_REQUEST_URL:?permissions: id-token: write requis}" "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:?}"
[ -s "$PLAN" ] || echec "plan introuvable ou vide : $PLAN"
jq -e '.ressource != null and (.crons | type == "array")' "$PLAN" >/dev/null || echec "plan illisible : $PLAN"

dry=true
[ "$APPLIQUER" = true ] && dry=false
orph=true
[ "$SUPPRIMER_ORPHELINS" = false ] && orph=false
echo "::group::🔎 Plan"
echo "Commit ${COMMIT:0:7} · ressource $(jq -r .ressource "$PLAN") · $(jq '.crons | length' "$PLAN") cron(s) · mode : $([ "$dry" = true ] && echo simulation || echo application) · suppression des orphelins : $orph"
jq -r '.crons[] | "  • \(.cle) → \(.slug) (\(if .cron then .cron + " " + .fuseau else "période " + (.periode_s | tostring) + " s" end))\(if .actif then "" else " [pause]" end)"' "$PLAN"
echo "::endgroup::"
corps="$(jq -c --arg c "$COMMIT" --argjson d "$dry" --argjson o "$orph" '{commit: $c, dry_run: $d, supprimer_orphelins: $o, plan: .}' "$PLAN")"
# Tout est une tâche : crons-synchronisation (POST /api/tasks), résultat lu sur /api/tasks/<id>/result.
corps="$(jq -c --arg p crons-synchronisation '{pipeline: $p, params: .}' <<<"$corps")"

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
      # Masquage AVANT toute autre sortie : chaque URL de ping et chaque uuid (dernier segment) est une capacité.
      while IFS= read -r u; do
        [ -n "$u" ] || continue
        masquer "$u"
        masquer "${u##*/}"
      done < <(jq -r '.rapport.elements[]?.url_ping // empty' "$tmp")
      # Réponse complète (avec URL) gardée pour l'étape d'écriture des destinations, droits 600, supprimée à la fin du job par l'action.
      cp "$tmp" "$REPONSE"
      chmod 600 "$REPONSE"
      echo "urls=$(jq -c '[.rapport.elements[]? | select((.url_ping // "") != "") | {key: .cle, value: .url_ping}] | from_entries' "$tmp")" >>"${GITHUB_OUTPUT:-/dev/null}"
      final="$(mktemp)"
      jq '{etat, erreur, dry_run, rapport}' "$tmp" >"$final"
      rm -f "$tmp"
      etape="résultat"
      jq -r '.rapport.elements[]? | "\(.etat) \(.cle) : \(.slug)" + (if (.detail // "") != "" then " (\(.detail))" else "" end)' "$final"
      jq -r '.rapport.avertissements[]? | "::warning::⚠️ \(.)"' "$final"
      jq -r '.rapport.elements // [] | group_by(.etat) | map("\(.[0].etat) : \(length)") | "📊 bilan : " + (join(" · ") | if . == "" then "aucun élément" else . end)' "$final"
      echo "📎 résumé complet (sans URL de ping) : artefact et résumé du job"
      if [ "$etat" = reussi ]; then echo "✅ synchronisation des crons réussie"; exit 0; fi
      # Cause technique (délai, réseau, API) : seulement dans les journaux de la gateway (code et opération).
      echec "synchronisation des crons en échec : $(jq -r '.erreur // ""' "$final") — détail dans les logs de la gateway (run deployer $id)"
    fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé (le run deployer $id peut encore être en cours) — voir les logs de la gateway (run deployer $id)"; }
  sleep "${ATTENTE_SONDAGE:-5}"
done
