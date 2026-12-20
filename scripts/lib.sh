#!/usr/bin/env bash
# Fonctions partagées de l'action. Dépendances : bash, curl, jq.
# shellcheck disable=SC2034  # variables partagées entre les scripts qui sourcent ce fichier
# shellcheck shell=bash

journal() { printf '%s\n' "$*" >&2; }
erreur_gha() { printf '::error::%s\n' "$*"; }

# Valide l'URL du proxy : HTTPS uniquement (HTTP toléré pour localhost, en test).
url_https_ou_local() {
  case "$1" in
    https://*) return 0 ;;
    http://localhost|http://localhost[:/]*|http://127.0.0.1|http://127.0.0.1[:/]*) return 0 ;;
    *) return 1 ;;
  esac
}

# Traduit un sous-ensemble de JSONPath ($.a.b, $.a[0].b, $[0]) en filtre jq ; échoue sinon.
jsonpath_vers_jq() {
  local e="$1"
  [[ "$e" =~ ^\$(\.[A-Za-z_][A-Za-z0-9_]*|\[[0-9]+\])+$ ]] || return 1
  e="${e#\$}"
  [[ "$e" == \[* ]] && e=".$e"
  printf '%s' "$e"
}

# Code HTTP attendu : exact (200) ou classe (2xx).
code_http_ok() { # attendu reel
  local a="$1" r="$2"
  if [[ "$a" =~ ^[1-5]xx$ ]]; then [[ "${r:0:1}" == "${a:0:1}" ]]; else [[ "$r" == "$a" ]]; fi
}

# Une tentative de healthcheck. Écrit HC_CODE, HC_VALEUR ; retourne 0 si la condition est remplie.
hc_une_tentative() { # url code_attendu jsonpath operateur attendu
  local url="$1" code_att="$2" jp="$3" op="$4" att="$5" corps filtre val
  corps="$(mktemp)"
  local proto=(--proto '=https' --proto-redir '=https')
  [[ "$url" == http://* ]] && proto=(--proto '=http')
  HC_CODE="$(curl -sS -L --max-redirs 3 --max-time 10 --max-filesize 1048576 "${proto[@]}" \
    -o "$corps" -w '%{http_code}' "$url" 2>/dev/null)" || HC_CODE=000
  HC_VALEUR=""
  if ! code_http_ok "$code_att" "$HC_CODE"; then rm -f "$corps"; return 1; fi
  if [[ -z "$jp" ]]; then rm -f "$corps"; return 0; fi
  filtre="$(jsonpath_vers_jq "$jp")" || { rm -f "$corps"; return 1; }
  val="$(jq -er "$filtre | if type==\"string\" or type==\"number\" or type==\"boolean\" then tostring else empty end" "$corps" 2>/dev/null)" || val=""
  rm -f "$corps"
  HC_VALEUR="${val:0:200}"
  case "$op" in
    existe) [[ -n "$val" ]] ;;
    regex) [[ -n "$val" && "$val" =~ $att ]] ;;
    egal) [[ -n "$val" && "$val" == "$att" ]] ;;
    *) return 1 ;;
  esac
}

# Boucle de healthcheck : essais, intervalle, durée totale. Écrit HC_TENTATIVES, HC_CODE, HC_VALEUR.
hc_boucle() { # url code jsonpath operateur attendu delai essais intervalle
  local debut=$SECONDS n=0
  while :; do
    n=$((n + 1))
    HC_TENTATIVES=$n
    if hc_une_tentative "$1" "$2" "$3" "$4" "$5"; then
      info "🩺 tentative $n/$7 : HTTP $HC_CODE${HC_VALEUR:+, valeur lue « $HC_VALEUR »} ✅"
      return 0
    fi
    info "🩺 tentative $n/$7 : HTTP $HC_CODE (attendu $2)${HC_VALEUR:+, valeur lue « $HC_VALEUR » (attendu : $5)} ❌"
    ((n >= $7)) && return 1
    (( SECONDS - debut + $8 > $6 )) && return 1
    sleep "$8"
  done
}

# Extrait d'un corps de réponse, sur une ligne, borné (jamais d'en-tête ni de jeton).
extrait() { local t; t="$(printf '%s' "${1:-}" | tr '\r\n\t' '   ' | cut -c1-300)"; printf '%s' "${t:-(vide)}"; }

# Description d'une réponse d'erreur du proxy : « HTTP 403 non_autorise: texte » ou, hors JSON, un extrait du corps.
# Utilise HTTP_CODE (positionné par proxy) et le corps passé en argument.
erreur_proxy() {
  local d
  if d="$(jq -er 'select(type=="object") | "\(.code // "?"): \(.message // "")"' <<<"${1:-}" 2>/dev/null)"; then
    printf 'HTTP %s %s' "${HTTP_CODE:-?}" "$d"
  else
    printf 'HTTP %s, réponse non JSON: %s' "${HTTP_CODE:-?}" "$(extrait "${1:-}")"
  fi
}

# Valeur d'échappement pour un tableau Markdown.
md() { local s="${1//|/\\|}"; printf '%s' "${s//$'\n'/ }"; }

duree_txt() { printf '%ss' "${1:-0}"; }

# --- présentation des journaux (groupes repliables, émojis) ---
groupe() { printf '::group::%s\n' "$*"; }
fin_groupe() { printf '::endgroup::\n'; }
info() { printf '   %s\n' "$*"; }
# mm:ss à partir d'un nombre de secondes
chrono() { printf '%02d:%02d' $(($1 / 60)) $(($1 % 60)); }
