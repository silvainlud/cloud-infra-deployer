#!/usr/bin/env bash
# Redémarre un cluster complet par la gateway du deployer (tâche cluster-redemarrage-github) et suit l'opération jusqu'à sa fin.
# Authentification : jeton OIDC GitHub (audience de la gateway), comme les autres actions ; la gateway le compare à la liste blanche `github`
# de la définition du cluster (dépôt, ref, environnement, workflow exact). Aucun secret : ni clé Coolify, ni mot de passe.
#
# Variables : CLUSTER (nom), GROUPES (groupes optionnels à inclure, séparés par des virgules, espaces ou retours à la ligne ; vide = aucun),
# CONFIRMER (true requis sauf aperçu : redémarrer un cluster complet est volontaire), APERCU (true = plan et contrôles, aucune écriture),
# URL_PROXY, AUDIENCE, DELAI (s, défaut 7200), DEP_URL_UI (lien vers la page du run), SUMMARY_DIR.
# Résumé : cluster-resume.md et .json dans SUMMARY_DIR (écrits à toute sortie, y compris en cas d'échec ou de refus), sans secret. Sorties : id,
# summary-dir, issue. L'issue est l'un de : reussi, apercu, echec, refuse, mode_lecture, indetermine (délai dépassé : l'opération peut encore
# tourner), non_lance (entrées invalides, jeton). « reussi » n'est écrit que si la tâche du deployer est terminée avec succès.
# Code 1 pour toute issue autre que reussi et apercu.
set -euo pipefail
umask 077

: "${CLUSTER:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=7200}" "${GROUPES:=}" "${CONFIRMER:=false}" "${APERCU:=false}"
SUMMARY_DIR="${SUMMARY_DIR:-${RUNNER_TEMP:-/tmp}/cluster-resume}"
mkdir -p "$SUMMARY_DIR"
echo "summary-dir=$SUMMARY_DIR" >>"${GITHUB_OUTPUT:-/dev/null}"
RUN_URL="${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-inconnu}/actions/runs/${GITHUB_RUN_ID:-0}"
DEP_URL_UI="${DEP_URL_UI:-https://deploy.project.silvain.eu}"; DEP_URL_UI="${DEP_URL_UI%/}"

id=""
etape="préparation"
message=""
final=""
issue="non_lance"

# echec <message> [issue] : l'issue par défaut est celle déjà posée (non_lance avant l'envoi, echec ensuite).
echec() { message="$1"; [ -z "${2:-}" ] || issue="$2"; echo "::error::❌ $1"; exit 1; }

ecrire_resume() {
  local code=$1 base='{}' run_dep=""
  [ -z "$id" ] || run_dep="$DEP_URL_UI/runs/$id"
  # Garde-fou : un code de sortie non nul n'est jamais présenté comme un succès.
  if [ "$code" != 0 ] && { [ "$issue" = reussi ] || [ "$issue" = apercu ]; }; then issue=echec; fi
  if [ -n "$final" ] && [ -s "$final" ]; then base="$(cat "$final")"; fi
  jq -n --argjson r "$base" --arg id "$id" --arg c "$CLUSTER" --arg w "${GITHUB_WORKFLOW:-}" --arg u "$RUN_URL" --arg ru "$run_dep" \
    --arg e "$etape" --arg m "$message" --arg i "$issue" --argjson d "$SECONDS" --argjson g "$groupes_json" --argjson a "$apercu" \
    --arg ev "${GITHUB_EVENT_NAME:-}" --arg sha "${GITHUB_SHA:-}" --arg act "${GITHUB_ACTOR:-}" \
    '{operation: (if $id == "" then null else $id end), cluster: $c, groupes_optionnels: $g, apercu: $a, workflow: $w, declencheur: $ev, acteur: $act,
      commit: $sha, run_url: $u, run_deployer_url: (if $ru == "" then null else $ru end), duree_s: $d, issue: $i, etape: $e, message: $m} + $r' >"$SUMMARY_DIR/cluster-resume.json"
  jq -r '
    def titre: {reussi: "✅ réussi", apercu: "🔎 aperçu réussi (rien redémarré)", echec: "❌ échec", refuse: "⛔ refusé par le deployer (rien redémarré)",
      mode_lecture: "🔒 mode lecture du deployer : rien n'"'"'a été redémarré", indetermine: "⚠️ indéterminé : délai dépassé, l'"'"'opération peut encore tourner",
      non_lance: "⛔ non lancé (rien redémarré)"}[.issue] // .issue;
    "## Cluster " + .cluster + " · " + titre,
    "",
    (if .operation then "- run deployer `\(.operation)`" + (if .run_deployer_url then " · [ouvrir la page du run](\(.run_deployer_url))" else "" end) else "- aucun run deployer créé" end) + " · [exécution GitHub](\(.run_url))",
    "- déclencheur : `\(.declencheur)` par \(.acteur) · commit `\((.commit // "")[0:7])` · durée \(.duree_s) s",
    "- groupes optionnels : " + (if (.groupes_optionnels | length) == 0 then "aucun (ressources de base seulement)" else "inclus : " + (.groupes_optionnels | join(", ")) end),
    (if (.message // "") != "" then "- \(.message)" else empty end),
    (if (.resume // "") != "" then "- résultat du deployer : \(.resume)" else empty end),
    (if .echec then "- ❌ étape en échec : \(.echec.etape) — \(.echec.cause)" else empty end),
    (if ((.membres // []) | length) > 0 then "", "Membres, dans l'"'"'ordre :", (.membres | to_entries[] | "\(.key + 1). `\(.value.id)` : \(.value.statut // "?")" + (if (.value.avant // "") != "" or (.value.apres // "") != "" then " (\(.value.avant // "?") → \(.value.apres // "?"))" else "" end) + (if .value.duree_s then " · \(.value.duree_s) s" else "" end)) else empty end)' \
    "$SUMMARY_DIR/cluster-resume.json" >"$SUMMARY_DIR/cluster-resume.md"
  cat "$SUMMARY_DIR/cluster-resume.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
  echo "issue=$issue" >>"${GITHUB_OUTPUT:-/dev/null}"
}
a_la_sortie() {
  local code=$?
  trap - EXIT
  ecrire_resume "$code" || echo "::warning::⚠️ résumé non écrit"
  [ -z "$final" ] || rm -f "$final"
  exit "$code"
}
groupes_json='[]'
apercu=false
trap a_la_sortie EXIT

command -v curl >/dev/null || echec "curl absent"
command -v jq >/dev/null || echec "jq absent"
: "${ACTIONS_ID_TOKEN_REQUEST_URL:?permissions: id-token: write requis}" "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:?}"
[[ "$CLUSTER" =~ ^[a-z0-9-]{1,40}$ ]] || echec "nom de cluster non admis : $CLUSTER"
[ "$APERCU" = true ] && apercu=true
groupes_json="$(printf '%s' "$GROUPES" | tr ',[:space:]' '\n\n' | sed '/^$/d' | jq -R . | jq -sc 'unique')"
jq -e 'all(.[]; test("^[a-z0-9-]{1,40}$"))' <<<"$groupes_json" >/dev/null || echec "groupes_optionnels : noms non admis ($GROUPES)"
if [ "$apercu" = false ] && [ "$CONFIRMER" != true ]; then
  echec "confirmer: true est requis pour redémarrer un cluster complet (ou apercu: true pour un simple plan)"
fi

echo "::group::🔎 Demande"
echo "cluster $CLUSTER · $([ "$apercu" = true ] && echo aperçu || echo redémarrage) · groupes optionnels : $(jq -r 'if length == 0 then "aucun" else join(", ") end' <<<"$groupes_json")"
echo "::endgroup::"
corps="$(jq -nc --arg c "$CLUSTER" --argjson g "$groupes_json" --argjson a "$apercu" \
  '{pipeline: "cluster-redemarrage-github", params: ({cluster: $c, groupes_optionnels: $g, apercu: $a} + (if $a then {} else {confirmation_forte: true} end))}')"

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
      [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé avant de pouvoir lancer l'opération (HTTP $code) — voir les logs de la gateway" non_lance; }
      sleep "${ATTENTE_REESSAI:-15}" ;;
    *) m="$(jq -r '.message // empty' "$tmp" 2>/dev/null || true)"; rm -f "$tmp"; echo "::endgroup::"
       # Mode d'écriture du deployer (lecture ou off) : refus attendu, rien n'a été redémarré.
       if [[ "$m" == *DEPLOYER_CLUSTER_MODE* ]]; then
         echec "mode lecture du deployer : rien n'a été redémarré (DEPLOYER_CLUSTER_MODE=ecriture requis) — $m" mode_lecture
       fi
       echec "refus de la gateway (HTTP $code) : $m — rien n'a été redémarré ; voir les logs de la gateway" refuse ;;
  esac
done
echo "id=$id" >>"${GITHUB_OUTPUT:-/dev/null}"
issue=echec   # tant que la tâche n'est pas terminée avec succès, jamais « réussi »
echo "🆔 run deployer $id lancé : $DEP_URL_UI/runs/$id"
echo "::endgroup::"

etape="attente du résultat"
echo "::group::⏳ Attente du résultat (run deployer $id)"
dernier=""
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' "$URL_PROXY/api/tasks/$id/result" -H "Authorization: Bearer $(jeton)" || echo 000)"
  if [ "$code" = 200 ] && [ "$(jq -r '.termine // false' "$tmp")" = true ]; then
    echo "::endgroup::"
    statut="$(jq -r '.statut' "$tmp")"
    final="$(mktemp)"
    jq '{statut, resume, membres: [(.resultat.membres // [])[] | {id, statut, avant, apres, duree_s}], echec: (.resultat.echec // null)}' "$tmp" >"$final"
    rm -f "$tmp"
    etape="résultat"
    jq -r '.resume // ""' "$final"
    jq -r '.membres[]? | "  • \(.id) : \(.statut // "?") (\(.avant // "?") → \(.apres // "?"))"' "$final"
    if [ "$statut" = succeeded ]; then
      issue=reussi; [ "$apercu" = true ] && issue=apercu
      echo "✅ cluster $CLUSTER : opération terminée avec succès ($issue)"; exit 0
    fi
    echec "opération terminée en $statut : $(jq -r '.resume // ""' "$final") — détail dans la page du run : $DEP_URL_UI/runs/$id"
  fi
  if [ "$code" = 200 ] || [ "$code" = 202 ]; then
    resume="$(jq -r '.resume // empty' "$tmp" 2>/dev/null || true)"
    if [ -n "$resume" ] && [ "$resume" != "$dernier" ]; then echo "… $resume"; dernier="$resume"; fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé : état final inconnu, le run deployer $id peut encore être en cours — $DEP_URL_UI/runs/$id" indetermine; }
  sleep "${ATTENTE_SONDAGE:-10}"
done
