#!/usr/bin/env bash
# Envoie les compose du proxy Coolify à la gateway et attend le résultat (par cible, data2 d'abord).
# Variables : DOSSIER (<cible>.compose.yaml), URL_PROXY, CIBLES (facultatif), AUDIENCE, DELAI (s), COMMIT.
# Résumé : traefik-proxy-summary.md et traefik-proxy-summary.json dans SUMMARY_DIR (défaut ${RUNNER_TEMP}/traefik-proxy-summary),
# écrits aussi en cas d'échec ; le dossier est exposé en sortie (summary-dir) et le markdown ajouté à $GITHUB_STEP_SUMMARY.
# Pendant le redémarrage du proxy de project, la gateway peut être injoignable quelques secondes : les lectures sont réessayées.
# Nécessite curl et jq. Les journaux n'affichent ni jeton ni contenu de compose (noms de fichiers seulement).
set -euo pipefail

: "${DOSSIER:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=1800}" "${COMMIT:=inconnu}"
SUMMARY_DIR="${SUMMARY_DIR:-${RUNNER_TEMP:-/tmp}/traefik-proxy-summary}"
mkdir -p "$SUMMARY_DIR"
echo "summary-dir=$SUMMARY_DIR" >>"${GITHUB_OUTPUT:-/dev/null}"
RUN_URL="${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY:-inconnu}/actions/runs/${GITHUB_RUN_ID:-0}"
DEP_URL_UI="${DEP_URL_UI:-https://deploy.project.silvain.eu}"; DEP_URL_UI="${DEP_URL_UI%/}"   # interface du deployer : lien vers la page du run

id=""
etape="préparation"
message=""
reponse=""   # dernière réponse finale de la gateway (fichier), vide tant qu'il n'y en a pas

echec() { message="$1"; echo "::error::❌ $1"; exit 1; }

# Emoji d'état d'une cible (réussi, échec, inchangé, annulé/restauré).
EMOJI='def emoji: if . == "reussi" then "✅" elif . == "echec" or . == "erreur" or . == "critique" then "❌" elif . == "inchange" then "⏭️" elif test("annul|restaur|rollback") then "↩️" else "•" end;'

ecrire_resume() {
  local code=$1 etat
  [ "$code" = 0 ] && etat=reussi || etat=echec
  local run_dep=""
  [ -z "$id" ] || run_dep="$DEP_URL_UI/runs/$id"
  local base
  if [ -n "$reponse" ] && [ -s "$reponse" ]; then base="$(cat "$reponse")"; else base='{}'; fi
  jq -n --argjson r "$base" --arg id "$id" --arg c "$COMMIT" --arg w "${GITHUB_WORKFLOW:-}" --arg u "$RUN_URL" --arg ru "$run_dep" \
    --arg e "$etape" --arg m "$message" --arg s "$etat" \
    '$r + {operation: (if $id == "" then null else $id end), commit: $c, workflow: $w, run_url: $u, run_deployer_url: (if $ru == "" then null else $ru end)}
     + (if ($r.etat // "") == "" then {etat: $s, etape: $e, message: $m} else {} end)' >"$SUMMARY_DIR/traefik-proxy-summary.json"
  {
    jq -r "$EMOJI"'
      (if .etat == "reussi" then "✅" else "❌" end) as $i
      | "### \($i) Mise à jour du proxy" + (if .operation then " `\(.operation)`" else "" end) + " : \(.etat)",
        "",
        "Commit `\(.commit[0:7])` · [exécution](\(.run_url))" + (if .run_deployer_url then " · [run deployer \(.operation)](\(.run_deployer_url))" else "" end) + (if .workflow != "" then " · \(.workflow)" else "" end),
        (if .cibles then
          "", "| Cible | Résultat | 💾 Sauvegarde | Détail |", "|---|---|---|---|",
          (.cibles | to_entries[] | "| \(.key) | \((.value.proxy.etat // "-") | emoji) \(.value.proxy.etat // "-") | \(.value.proxy.sauvegarde // "-") | \(.value.erreur // .value.proxy.detail // "") |"),
          (if ([.cibles[] | select(.proxy.etat == "critique")] | length) > 0 then "", "🚨 **État critique** : restauration impossible, intervention manuelle (sauvegarde indiquée ci-dessus)." else empty end)
        else "", "Interrompue (étape \(.etape // "?")) : \(.message // "")" end)' "$SUMMARY_DIR/traefik-proxy-summary.json"
  } >"$SUMMARY_DIR/traefik-proxy-summary.md"
  cat "$SUMMARY_DIR/traefik-proxy-summary.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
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
[ -d "$DOSSIER" ] || echec "dossier introuvable : $DOSSIER"

echo "::group::🔎 Préparation des compose par cible"
echo "Commit ${COMMIT:0:7} · cibles demandées : ${CIBLES:-toutes} · dossier : $DOSSIER"
configs='{}'
n=0
shopt -s nullglob
for f in "$DOSSIER"/*.compose.yaml; do
  cible="$(basename "$f" .compose.yaml)"
  if [ -n "${CIBLES:-}" ] && ! grep -qxF "$cible" < <(tr ',' '\n' <<<"$CIBLES" | tr -d ' '); then continue; fi
  configs="$(jq -c --arg k "$cible" --rawfile v "$f" '. + {($k): $v}' <<<"$configs")"
  n=$((n + 1))
  echo "📦 cible $cible : $(basename "$f")"
done
echo "::endgroup::"
[ "$n" -gt 0 ] || echec "aucun compose de proxy à envoyer dans $DOSSIER"
corps="$(jq -cn --arg c "$COMMIT" --argjson cfg "$configs" '{commit: $c, configurations: $cfg}')"
# Tout est une tâche : traefik-proxy (POST /api/tasks), résultat lu sur /api/tasks/<id>/result.
corps="$(jq -c --arg p traefik-proxy '{pipeline: $p, params: .}' <<<"$corps")"

# Jeton OIDC court : redemandé à chaque appel, masqué dans les journaux.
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
echo "::group::🚀 Envoi à la gateway ($n compose)"
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' -X POST "$URL_PROXY/api/tasks" \
    -H "Authorization: Bearer $(jeton)" -H 'Content-Type: application/json' --data-binary "$corps" || echo 000)"
  case "$code" in
    202) id="$(jq -r .id "$tmp")"; rm -f "$tmp"; break ;;
    409|429|502|503|000)
      echo "⚠️ gateway occupée ou indisponible (HTTP $code), nouvel essai dans 15 s"
      rm -f "$tmp"
      [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé avant de pouvoir lancer la mise à jour"; }
      sleep "${ATTENTE_REESSAI:-15}" ;;
    *) m="$(jq -r '.message // empty' "$tmp" 2>/dev/null || true)"; rm -f "$tmp"; echo "::endgroup::"; echec "refus de la gateway (HTTP $code) : $m" ;;
  esac
done
echo "id=$id" >>"${GITHUB_OUTPUT:-/dev/null}"
echo "🆔 opération $id lancée"
echo "::endgroup::"

etape="sauvegarde, redémarrage et contrôle de santé"
echo "::group::⏳ Sauvegarde, redémarrage du proxy et contrôle de santé (opération $id)"
dernier=""
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' "$URL_PROXY/api/tasks/$id/result" -H "Authorization: Bearer $(jeton)" || echo 000)"
  if [ "$code" = 200 ]; then
    # Résultat de la tâche : l'opération est sous .resultat ; un refus constaté à l'exécution devient un échec lisible.
    jq -c 'if (.resultat.etat // "") != "" then .resultat else {etat: "echec", erreur: (.resultat.erreur.message // .resume // "échec de la tâche")} end' "$tmp" >"$tmp.r" && mv "$tmp.r" "$tmp"
    etat="$(jq -r .etat "$tmp")"
    # Affiche l'état seulement quand il change.
    vue="$(jq -r '[.etat] + [.cibles // {} | to_entries[] | "\(.key)=\(.value.proxy.etat // "-")"] | join(" ")' "$tmp")"
    [ "$vue" = "$dernier" ] || { echo "⏳ $vue"; dernier="$vue"; }
    if [ "$etat" != en_cours ]; then
      echo "::endgroup::"
      reponse="$tmp"
      etape="résultat"
      jq -r "$EMOJI"'.cibles | to_entries[] | "\((.value.proxy.etat // "-") | emoji) cible \(.key) : \(.value.proxy.etat // "-")" + (if (.value.erreur // "") != "" then " (\(.value.erreur))" else "" end)' "$tmp"
      if [ "$(jq -r '[.cibles[] | select(.proxy.etat == "critique")] | length' "$tmp")" != 0 ]; then
        echo "::error::🚨 ÉTAT CRITIQUE : restauration impossible, intervention manuelle (sauvegarde indiquée dans le résumé)"
      fi
      if [ "$etat" = reussi ]; then echo "✅ proxy mis à jour"; exit 0; fi
      echec "mise à jour du proxy en échec"
    fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé (l'opération $id peut encore être en cours)"; }
  sleep "${ATTENTE_SONDAGE:-10}"
done
