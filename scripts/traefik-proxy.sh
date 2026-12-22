#!/usr/bin/env bash
# Envoie les compose du proxy Coolify à la gateway et attend le résultat (par cible, data2 d'abord).
# Variables : DOSSIER (<cible>.compose.yaml), URL_PROXY, CIBLES (facultatif), AUDIENCE, DELAI (s), COMMIT. Nécessite curl et jq.
# Pendant le redémarrage du proxy de project, la gateway peut être injoignable quelques secondes : les lectures sont réessayées.
set -euo pipefail

: "${DOSSIER:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=1800}" "${COMMIT:=inconnu}"
: "${ACTIONS_ID_TOKEN_REQUEST_URL:?permissions: id-token: write requis}" "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:?}"
for o in curl jq; do command -v "$o" >/dev/null || { echo "::error::$o absent"; exit 1; }; done
[ -d "$DOSSIER" ] || { echo "::error::dossier introuvable : $DOSSIER"; exit 1; }

configs='{}'
n=0
shopt -s nullglob
for f in "$DOSSIER"/*.compose.yaml; do
  cible="$(basename "$f" .compose.yaml)"
  if [ -n "${CIBLES:-}" ] && ! grep -qxF "$cible" < <(tr ',' '\n' <<<"$CIBLES" | tr -d ' '); then continue; fi
  configs="$(jq -c --arg k "$cible" --rawfile v "$f" '. + {($k): $v}' <<<"$configs")"
  n=$((n + 1))
done
[ "$n" -gt 0 ] || { echo "::error::aucun compose de proxy à envoyer dans $DOSSIER"; exit 1; }
corps="$(jq -cn --arg c "$COMMIT" --argjson cfg "$configs" '{commit: $c, configurations: $cfg}')"

jeton() {
  curl -fsS -H "Authorization: Bearer $ACTIONS_ID_TOKEN_REQUEST_TOKEN" "$ACTIONS_ID_TOKEN_REQUEST_URL&audience=$AUDIENCE" | jq -r .value
}

limite=$((SECONDS + DELAI))
while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' -X POST "$URL_PROXY/v1/traefik/proxy" \
    -H "Authorization: Bearer $(jeton)" -H 'Content-Type: application/json' --data-binary "$corps" || echo 000)"
  case "$code" in
    202) id="$(jq -r .id "$tmp")"; rm -f "$tmp"; break ;;
    409|429|502|503|000)
      echo "Gateway occupée ou indisponible (HTTP $code), nouvel essai dans 15 s"
      rm -f "$tmp"
      [ "$SECONDS" -lt "$limite" ] || { echo "::error::délai dépassé avant de pouvoir lancer la mise à jour"; exit 1; }
      sleep 15 ;;
    *) echo "::error::refus de la gateway (HTTP $code) : $(jq -r '.message // empty' "$tmp" 2>/dev/null)"; rm -f "$tmp"; exit 1 ;;
  esac
done
echo "id=$id" >>"${GITHUB_OUTPUT:-/dev/null}"
echo "Opération $id lancée ($n compose)"

while :; do
  tmp="$(mktemp)"
  code="$(curl -sS -o "$tmp" -w '%{http_code}' "$URL_PROXY/v1/traefik/proxy/$id" -H "Authorization: Bearer $(jeton)" || echo 000)"
  if [ "$code" = 200 ]; then
    etat="$(jq -r .etat "$tmp")"
    if [ "$etat" != en_cours ]; then
      {
        echo "### Mise à jour du proxy \`$id\` : $etat"
        echo
        echo "| Cible | Résultat | Sauvegarde | Détail |"
        echo "|---|---|---|---|"
        jq -r '.cibles | to_entries[] | "| \(.key) | \(.value.proxy.etat // "-") | \(.value.proxy.sauvegarde // "-") | \(.value.erreur // .value.proxy.detail // "") |"' "$tmp"
      } | tee -a "${GITHUB_STEP_SUMMARY:-/dev/null}"
      critique="$(jq -r '[.cibles[] | select(.proxy.etat == "critique")] | length' "$tmp")"
      rm -f "$tmp"
      [ "$critique" = 0 ] || echo "::error::ÉTAT CRITIQUE : restauration impossible, intervention manuelle (sauvegarde indiquée ci-dessus)"
      [ "$etat" = reussi ] || { echo "::error::mise à jour du proxy en échec"; exit 1; }
      exit 0
    fi
  fi
  rm -f "$tmp"
  [ "$SECONDS" -lt "$limite" ] || { echo "::error::délai dépassé (l'opération $id peut encore être en cours)"; exit 1; }
  sleep 10
done
