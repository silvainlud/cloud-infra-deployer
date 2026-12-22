#!/usr/bin/env bash
# Envoie un dossier de configuration Traefik à la gateway et attend le résultat (par cible).
# Variables : DOSSIER, URL_PROXY, CIBLES (facultatif), AUDIENCE, DELAI (s), COMMIT. Nécessite curl et jq.
# Sortie : id=<opération> dans $GITHUB_OUTPUT ; code 1 si une cible échoue.
set -euo pipefail

: "${DOSSIER:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=600}" "${COMMIT:=inconnu}"
: "${ACTIONS_ID_TOKEN_REQUEST_URL:?permissions: id-token: write requis}" "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:?}"
for o in curl jq; do command -v "$o" >/dev/null || { echo "::error::$o absent"; exit 1; }; done
[ -d "$DOSSIER" ] || { echo "::error::dossier introuvable : $DOSSIER"; exit 1; }

# lot JSON : {commit, cibles, fichiers:{nom: base64}}
fichiers='{}'
n=0
shopt -s nullglob
for f in "$DOSSIER"/*.yml "$DOSSIER"/*.yaml "$DOSSIER"/*.crt; do
  [ -f "$f" ] || continue
  fichiers="$(jq -c --arg k "$(basename "$f")" --rawfile v "$f" '. + {($k): ($v | @base64)}' <<<"$fichiers")"
  n=$((n + 1))
done
[ "$n" -gt 0 ] || { echo "::error::aucun fichier à synchroniser dans $DOSSIER"; exit 1; }
cibles='[]'
if [ -n "${CIBLES:-}" ]; then cibles="$(jq -cn --arg c "$CIBLES" '$c | split(",") | map(gsub("^ +| +$"; ""))')"; fi
corps="$(jq -cn --arg c "$COMMIT" --argjson ci "$cibles" --argjson f "$fichiers" '{commit: $c, cibles: $ci, fichiers: $f}')"

jeton() {
  curl -fsS -H "Authorization: Bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$AUDIENCE" | jq -r .value
}

limite=$((SECONDS + DELAI))
id=""
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' -X POST "$URL_PROXY/v1/traefik/syncs" \
    -H "Authorization: Bearer $(jeton)" -H 'Content-Type: application/json' --data-binary "$corps" || echo 000)"
  case "$code" in
    200|202) id="$(jq -r .id "$tmp")"; rm -f "$tmp"; break ;;
    409|429|502|503|000)
      echo "Gateway occupée ou indisponible (HTTP $code), nouvel essai dans 15 s"
      rm -f "$tmp"
      [ "$SECONDS" -lt "$limite" ] || { echo "::error::délai dépassé avant de pouvoir lancer la synchronisation"; exit 1; }
      sleep 15 ;;
    *) echo "::error::refus de la gateway (HTTP $code) : $(jq -r '.message // empty' "$tmp" 2>/dev/null)"; rm -f "$tmp"; exit 1 ;;
  esac
done
echo "id=$id" >>"${GITHUB_OUTPUT:-/dev/null}"
echo "Opération $id lancée ($n fichier(s))"

while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' "$URL_PROXY/v1/traefik/syncs/$id" -H "Authorization: Bearer $(jeton)" || echo 000)"
  if [ "$code" = 200 ]; then
    etat="$(jq -r .etat "$tmp")"
    if [ "$etat" != en_cours ]; then
      {
        echo "### Synchronisation Traefik \`$id\` : $etat"
        echo
        echo "| Cible | État | Écrits | Supprimés | Inchangés | Sauvegarde |"
        echo "|---|---|---|---|---|---|"
        jq -r '.cibles | to_entries[] | "| \(.key) | \(.value.etat) | \((.value.resultat.ecrits // []) | join(", ")) | \((.value.resultat.supprimes // []) | join(", ")) | \((.value.resultat.inchanges // []) | length) | \(.value.resultat.sauvegarde // "-") |"' "$tmp"
        jq -r '.cibles | to_entries[] | select(.value.erreur != null and .value.erreur != "") | "- **\(.key)** : \(.value.erreur)"' "$tmp"
      } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
      rm -f "$tmp"
      [ "$etat" = reussi ] || { echo "::error::synchronisation Traefik en échec"; exit 1; }
      exit 0
    fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::error::délai dépassé (l'opération $id peut encore être en cours)"; exit 1; }
  sleep 5
done
