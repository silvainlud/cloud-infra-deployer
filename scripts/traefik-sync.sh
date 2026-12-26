#!/usr/bin/env bash
# Envoie à la gateway la configuration dynamique de Traefik, UN JEU DE FICHIERS PAR SERVEUR, et attend le résultat.
#
# Organisation du dossier (DOSSIER) :
#   commun/    fichiers posés sur toutes les cibles (ex. private-app.yaml)
#   <cible>/   fichiers propres à une cible (ex. data2/auth.silvain.eu.yml) ; un fichier de même nom l'emporte sur celui de commun/
# Dans les .yml/.yaml, {{instance}} est remplacé par le nom de la cible (ex. traefik.{{instance}}.silvain.eu).
#
# Variables : DOSSIER, URL_PROXY, CIBLES (liste séparée par des virgules, défaut « project,data2 »), AUDIENCE, DELAI (s), COMMIT.
# Résumé : traefik-sync-summary.md et traefik-sync-summary.json dans SUMMARY_DIR (défaut ${RUNNER_TEMP}/traefik-sync-summary),
# écrits aussi en cas d'échec ; le dossier est exposé en sortie (summary-dir) et le markdown ajouté à $GITHUB_STEP_SUMMARY.
# Nécessite curl et jq. Sortie : id=<opération> et summary-dir dans $GITHUB_OUTPUT ; code 1 si une cible échoue.
# Les journaux n'affichent ni jeton ni contenu de fichier (noms de fichiers seulement).
set -euo pipefail

: "${DOSSIER:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=600}" "${COMMIT:=inconnu}" "${CIBLES:=project,data2}"
SUMMARY_DIR="${SUMMARY_DIR:-${RUNNER_TEMP:-/tmp}/traefik-sync-summary}"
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
     + (if ($r.etat // "") == "" then {etat: $s, etape: $e, message: $m} else {} end)' >"$SUMMARY_DIR/traefik-sync-summary.json"
  {
    jq -r "$EMOJI"'
      (if .etat == "reussi" then "✅" else "❌" end) as $i
      | "### \($i) Synchronisation Traefik" + (if .operation then " `\(.operation)`" else "" end) + " : \(.etat)",
        "",
        "Commit `\(.commit[0:7])` · [exécution](\(.run_url))" + (if .run_deployer_url then " · [run deployer \(.operation)](\(.run_deployer_url))" else "" end) + (if .workflow != "" then " · \(.workflow)" else "" end),
        (if .cibles then
          "", "| Cible | État | ✏️ Écrits | 🗑️ Supprimés | ⏸️ Inchangés | 💾 Sauvegarde |", "|---|---|---|---|---|---|",
          (.cibles | to_entries[] | "| \(.key) | \(.value.etat | emoji) \(.value.etat) | \((.value.resultat.ecrits // []) | join(", ")) | \((.value.resultat.supprimes // []) | join(", ")) | \((.value.resultat.inchanges // []) | length) | \(.value.resultat.sauvegarde // "-") |"),
          (.cibles | to_entries[] | select((.value.erreur // "") != "") | "", "- ❌ **\(.key)** : \(.value.erreur)")
        else "", "Interrompue (étape \(.etape // "?")) : \(.message // "")" end)' "$SUMMARY_DIR/traefik-sync-summary.json"
  } >"$SUMMARY_DIR/traefik-sync-summary.md"
  cat "$SUMMARY_DIR/traefik-sync-summary.md" >>"${GITHUB_STEP_SUMMARY:-/dev/null}"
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

echo "::group::🔎 Préparation des lots par cible"
echo "Commit ${COMMIT:0:7} · cibles demandées : $CIBLES · dossier : $DOSSIER"
echo "::endgroup::"

shopt -s nullglob
cibles_json='{}'
total=0
for cible in $(tr ',' ' ' <<<"$CIBLES"); do
  [[ "$cible" =~ ^[a-z0-9-]{2,32}$ ]] || echec "nom de cible invalide : $cible"
  fichiers='{}'
  # commun/ d'abord, puis <cible>/ (le propre à la cible remplace le commun de même nom)
  for src in "$DOSSIER/commun" "$DOSSIER/$cible"; do
    [ -d "$src" ] || continue
    for f in "$src"/*.yml "$src"/*.yaml "$src"/*.crt; do
      [ -f "$f" ] || continue
      nom="$(basename "$f")"
      case "$nom" in
        *.crt) contenu="$(base64 -w0 <"$f")" ;;
        *) contenu="$(sed "s/{{instance}}/$cible/g" "$f" | base64 -w0)" ;;
      esac
      fichiers="$(jq -c --arg k "$nom" --arg v "$contenu" '. + {($k): $v}' <<<"$fichiers")"
    done
  done
  n="$(jq 'length' <<<"$fichiers")"
  echo "::group::📦 Cible $cible : $n fichier(s)"
  jq -r 'keys[] | "  • " + .' <<<"$fichiers"
  echo "::endgroup::"
  [ "$n" -gt 0 ] || echec "aucun fichier pour la cible $cible"
  total=$((total + n))
  cibles_json="$(jq -c --arg c "$cible" --argjson f "$fichiers" '. + {($c): {fichiers: $f}}' <<<"$cibles_json")"
done
corps="$(jq -cn --arg c "$COMMIT" --argjson ci "$cibles_json" '{commit: $c, cibles: $ci}')"
# Tout est une tâche : traefik-synchronisation (POST /api/tasks), résultat lu sur /api/tasks/<id>/result.
corps="$(jq -c --arg p traefik-synchronisation '{pipeline: $p, params: .}' <<<"$corps")"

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
echo "::group::🚀 Envoi à la gateway ($total fichier(s), $(jq 'length' <<<"$cibles_json") cible(s))"
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' -X POST "$URL_PROXY/api/tasks" \
    -H "Authorization: Bearer $(jeton)" -H 'Content-Type: application/json' --data-binary "$corps" || echo 000)"
  case "$code" in
    202) id="$(jq -r .id "$tmp")"; rm -f "$tmp"; break ;;
    409|429|502|503|000)
      echo "⚠️ gateway occupée ou indisponible (HTTP $code), nouvel essai dans 15 s"
      rm -f "$tmp"
      [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé avant de pouvoir lancer la synchronisation"; }
      sleep "${ATTENTE_REESSAI:-15}" ;;
    *) m="$(jq -r '.message // empty' "$tmp" 2>/dev/null || true)"; rm -f "$tmp"; echo "::endgroup::"; echec "refus de la gateway (HTTP $code) : $m" ;;
  esac
done
echo "id=$id" >>"${GITHUB_OUTPUT:-/dev/null}"
echo "🆔 run deployer $id lancé"
echo "::endgroup::"

etape="attente du résultat"
echo "::group::⏳ Attente du résultat (run deployer $id)"
dernier=""
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' "$URL_PROXY/api/tasks/$id/result" -H "Authorization: Bearer $(jeton)" || echo 000)"
  if [ "$code" = 200 ]; then
    # Résultat de la tâche : l'opération est sous .resultat ; un refus constaté à l'exécution devient un échec lisible.
    jq -c 'if (.resultat.etat // "") != "" then .resultat else {etat: "echec", erreur: (.resultat.erreur.message // .resume // "échec de la tâche")} end' "$tmp" >"$tmp.r" && mv "$tmp.r" "$tmp"
    etat="$(jq -r .etat "$tmp")"
    # Affiche l'état seulement quand il change.
    vue="$(jq -r '[.etat] + [.cibles // {} | to_entries[] | "\(.key)=\(.value.etat)"] | join(" ")' "$tmp")"
    [ "$vue" = "$dernier" ] || { echo "⏳ $vue"; dernier="$vue"; }
    if [ "$etat" != en_cours ]; then
      echo "::endgroup::"
      reponse="$tmp"
      etape="résultat"
      jq -r "$EMOJI"'.cibles | to_entries[] | "\(.value.etat | emoji) cible \(.key) : \(.value.etat)" + (if (.value.erreur // "") != "" then " (\(.value.erreur))" else "" end)' "$tmp"
      if [ "$etat" = reussi ]; then echo "✅ synchronisation Traefik réussie"; exit 0; fi
      echec "synchronisation Traefik en échec"
    fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::endgroup::"; echec "délai dépassé (le run deployer $id peut encore être en cours)"; }
  sleep "${ATTENTE_SONDAGE:-5}"
done
