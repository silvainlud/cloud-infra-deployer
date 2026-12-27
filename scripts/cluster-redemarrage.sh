#!/usr/bin/env bash
# Redémarre un cluster complet par la gateway du deployer (tâche cluster-redemarrage-github) et suit l'opération jusqu'à sa fin.
# Authentification : jeton OIDC GitHub (audience de la gateway), comme les autres actions ; la gateway le compare à la liste blanche `github`
# de la définition du cluster (dépôt, ref, environnement, workflow exact). Aucun secret : ni clé Coolify, ni mot de passe.
#
# Variables : CLUSTER (nom), GROUPES (groupes optionnels à inclure, séparés par des virgules, espaces ou retours à la ligne ; vide = aucun),
# CONFIRMER (true requis sauf aperçu : redémarrer un cluster complet est volontaire), APERCU (true = plan et contrôles, aucune écriture),
# URL_PROXY, AUDIENCE, DELAI (s, défaut 7200), DEP_URL_UI (lien vers la page du run), SUMMARY_DIR.
# Résumé : cluster-resume.md et .json dans SUMMARY_DIR (écrits aussi en cas d'échec). Sorties : id, summary-dir. Code 1 si l'opération échoue.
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

echec() { message="$1"; echo "::error::❌ $1"; exit 1; }

ecrire_resume() {
  local code=$1 etat base='{}' run_dep=""
  [ "$code" = 0 ] && etat=reussi || etat=echec
  [ -z "$id" ] || run_dep="$DEP_URL_UI/runs/$id"
  if [ -n "$final" ] && [ -s "$final" ]; then base="$(cat "$final")"; fi
  jq -n --argjson r "$base" --arg id "$id" --arg c "$CLUSTER" --arg w "${GITHUB_WORKFLOW:-}" --arg u "$RUN_URL" --arg ru "$run_dep" \
    --arg e "$etape" --arg m "$message" --arg s "$etat" --argjson d "$SECONDS" --argjson g "$groupes_json" --argjson a "$apercu" \
    '{operation: (if $id == "" then null else $id end), cluster: $c, groupes_optionnels: $g, apercu: $a, workflow: $w, run_url: $u,
      run_deployer_url: (if $ru == "" then null else $ru end), duree_s: $d, etat: $s, etape: $e, message: $m} + $r' >"$SUMMARY_DIR/cluster-resume.json"
  jq -r '
    "## Cluster " + .cluster + " · " + (if .apercu then "aperçu" else "redémarrage" end) + " · " + (if .etat == "reussi" then "✅ réussi" else "❌ échec" end),
    "",
    (if .operation then "- run deployer `\(.operation)`" + (if .run_deployer_url then " · [ouvrir la page du run](\(.run_deployer_url))" else "" end) + " · [exécution GitHub](\(.run_url))" else "- [exécution GitHub](\(.run_url))" end),
    "- groupes optionnels : " + (if (.groupes_optionnels | length) == 0 then "aucun (ressources de base seulement)" else (.groupes_optionnels | join(", ")) end),
    (if (.message // "") != "" then "- \(.message)" else empty end),
    (if (.resume // "") != "" then "- \(.resume)" else empty end),
    "",
    (.membres[]? | "- \(.id) : \(.etat // "?")")' "$SUMMARY_DIR/cluster-resume.json" >"$SUMMARY_DIR/cluster-resume.md"
  cat "$SUMMARY_DIR/cluster-resume.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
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
      [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé avant de pouvoir lancer l'opération (HTTP $code) — voir les logs de la gateway"; }
      sleep "${ATTENTE_REESSAI:-15}" ;;
    *) m="$(jq -r '.message // empty' "$tmp" 2>/dev/null || true)"; rm -f "$tmp"; echo "::endgroup::"; echec "refus de la gateway (HTTP $code) : $m — voir les logs de la gateway" ;;
  esac
done
echo "id=$id" >>"${GITHUB_OUTPUT:-/dev/null}"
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
    jq '{statut, resume, groupes_resultat: (.resultat.groupes_optionnels // []), membres: [(.resultat.membres // [])[] | {id, etat: (.etat // .resultat // null)}], echec: (.resultat.echec // null)}' "$tmp" >"$final"
    rm -f "$tmp"
    etape="résultat"
    jq -r '.resume // ""' "$final"
    jq -r '.membres[]? | "  • \(.id) : \(.etat // "?")"' "$final"
    if [ "$statut" = succeeded ]; then echo "✅ cluster $CLUSTER : opération réussie"; exit 0; fi
    echec "opération en échec ($statut) : $(jq -r '.resume // ""' "$final") — détail dans la page du run : $DEP_URL_UI/runs/$id"
  fi
  if [ "$code" = 200 ] || [ "$code" = 202 ]; then
    resume="$(jq -r '.resume // empty' "$tmp" 2>/dev/null || true)"
    if [ -n "$resume" ] && [ "$resume" != "$dernier" ]; then echo "… $resume"; dernier="$resume"; fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé (le run deployer $id peut encore être en cours) — $DEP_URL_UI/runs/$id"; }
  sleep "${ATTENTE_SONDAGE:-10}"
done
