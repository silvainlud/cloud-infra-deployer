#!/usr/bin/env bash
# Envoie à la gateway la configuration dynamique de Traefik, UN JEU DE FICHIERS PAR SERVEUR, et attend le résultat.
#
# Organisation du dossier (DOSSIER) :
#   commun/    fichiers posés sur toutes les cibles (ex. private-app.yaml)
#   <cible>/   fichiers propres à une cible (ex. data2/auth.silvain.eu.yml) ; un fichier de même nom l'emporte sur celui de commun/
# Dans les .yml/.yaml, {{instance}} est remplacé par le nom de la cible (ex. traefik.{{instance}}.silvain.eu).
#
# Variables : DOSSIER, URL_PROXY, CIBLES (liste séparée par des virgules, défaut « project,data2 »), AUDIENCE, DELAI (s), COMMIT.
# Nécessite curl et jq. Sortie : id=<opération> dans $GITHUB_OUTPUT ; code 1 si une cible échoue.
set -euo pipefail

: "${DOSSIER:?}" "${URL_PROXY:?}" "${AUDIENCE:=deploy-gateway}" "${DELAI:=600}" "${COMMIT:=inconnu}" "${CIBLES:=project,data2}"
: "${ACTIONS_ID_TOKEN_REQUEST_URL:?permissions: id-token: write requis}" "${ACTIONS_ID_TOKEN_REQUEST_TOKEN:?}"
for o in curl jq; do command -v "$o" >/dev/null || { echo "::error::$o absent"; exit 1; }; done
[ -d "$DOSSIER" ] || { echo "::error::dossier introuvable : $DOSSIER"; exit 1; }

shopt -s nullglob
cibles_json='{}'
total=0
for cible in $(tr ',' ' ' <<<"$CIBLES"); do
  [[ "$cible" =~ ^[a-z0-9-]{2,32}$ ]] || { echo "::error::nom de cible invalide : $cible"; exit 1; }
  fichiers='{}'
  n=0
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
  [ "$n" -gt 0 ] || { echo "::error::aucun fichier pour la cible $cible"; exit 1; }
  total=$((total + n))
  echo "Cible $cible : $n fichier(s) : $(jq -r 'keys | join(", ")' <<<"$fichiers")"
  cibles_json="$(jq -c --arg c "$cible" --argjson f "$fichiers" '. + {($c): {fichiers: $f}}' <<<"$cibles_json")"
done
corps="$(jq -cn --arg c "$COMMIT" --argjson ci "$cibles_json" '{commit: $c, cibles: $ci}')"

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
echo "Opération $id lancée ($total fichier(s))"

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
