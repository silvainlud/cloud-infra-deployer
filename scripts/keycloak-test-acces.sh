#!/usr/bin/env bash
# Teste l'accès du deployer à l'API Admin de Keycloak, realm par realm, sans jamais afficher de valeur secrète.
# Usage : scripts/keycloak-test-acces.sh [realm ...]   (par défaut : Silvain.Eu headScale.silvain.eu riftbound)
# Lit .env.local (à la racine du dépôt) sans l'exécuter ; une variable déjà dans l'environnement prime, comme pour le deployer.
# N'affiche que les lignes de statut HTTP et les en-têtes server, www-authenticate, content-type, location :
# ni jeton, ni secret ; noms des revendications du jeton (iss, azp, typ, aud, exp-iat, resource_access) et rôles realm-management ; du corps d'un refus 401/403, seuls les champs error et error_description. Le secret et le jeton passent par l'entrée standard de curl (jamais en argument, jamais dans un fichier).
set -u
cd "$(dirname "$0")/.." || exit 2
fichier=.env.local

charge_env() {
  [ -f "$fichier" ] || return 0
  local l k v
  while IFS= read -r l || [ -n "$l" ]; do
    l="${l#"${l%%[![:space:]]*}"}"
    case "$l" in ''|'#'*) continue ;; esac
    l="${l#export }"
    case "$l" in *=*) ;; *) continue ;; esac
    k="${l%%=*}"; v="${l#*=}"
    k="${k%"${k##*[![:space:]]}"}"
    [[ "$k" =~ ^[A-Za-z_][A-Za-z0-9_]*$ ]] || continue
    v="${v#"${v%%[![:space:]]*}"}"; v="${v%"${v##*[![:space:]]}"}"
    case "$v" in
      \"*\") v="${v:1:${#v}-2}" ;;
      \'*\') v="${v:1:${#v}-2}" ;;
      *' #'*) v="${v%% #*}"; v="${v%"${v##*[![:space:]]}"}" ;;
    esac
    [ -n "${!k+x}" ] && continue
    export "$k=$v"
  done < "$fichier"
}

# Échappe \ et " pour une valeur de fichier de configuration curl.
esc() { local s="${1//\\/\\\\}"; printf '%s' "${s//\"/\\\"}"; }

# Ne garde des en-têtes de réponse que ceux utiles au diagnostic.
filtre() { grep -iE '^(HTTP/|server:|www-authenticate:|content-type:|location:)' | tr -d '\r'; }

test_realm() {
  local realm="$1" cle id secret base admin jeton
  cle="$(printf '%s' "$realm" | tr '[:lower:]' '[:upper:]' | sed 's/[^A-Z0-9]/_/g')"
  local vid="KEYCLOAK_ACCES_${cle}_CLIENT_ID" vsec="KEYCLOAK_ACCES_${cle}_SECRET"
  id="${!vid:-deployer-acces}"; secret="${!vsec:-}"
  base="${KEYCLOAK_BASE_URL:-}"; admin="${KEYCLOAK_ADMIN_BASE_URL:-$base}"
  echo "== realm $realm (client $id, variable $vsec : $([ -n "$secret" ] && echo renseignée || echo ABSENTE ou vide))"
  [ -n "$base" ] || { echo "KEYCLOAK_BASE_URL absent ou vide"; return 1; }
  [ -n "$secret" ] || return 1
  base="${base%/}"; admin="${admin%/}"
  echo "-- jeton : POST $base/realms/$realm/protocol/openid-connect/token"
  local rep
  rep="$(printf 'data-urlencode = "client_secret=%s"\n' "$(esc "$secret")" |
    curl -sS -m 20 -D - -o /dev/null -K - \
      -d grant_type=client_credentials --data-urlencode "client_id=$id" \
      "$base/realms/$realm/protocol/openid-connect/token" 2>&1)" || true
  printf '%s\n' "$rep" | filtre
  # Second appel pour récupérer le jeton sans l'afficher (corps lu en mémoire seulement).
  jeton="$(printf 'data-urlencode = "client_secret=%s"\n' "$(esc "$secret")" |
    curl -sS -m 20 -K - -d grant_type=client_credentials --data-urlencode "client_id=$id" \
      "$base/realms/$realm/protocol/openid-connect/token" 2>/dev/null |
    sed -n 's/.*"access_token" *: *"\([^"]*\)".*/\1/p')"
  [ -n "$jeton" ] || { echo "jeton non obtenu"; return 1; }
  echo "-- revendications du jeton (noms et rôles seulement)"
  printf '%s' "$jeton" | python3 -c '
import sys, json, base64
t = sys.stdin.read().strip().split(".")
try:
    c = json.loads(base64.urlsafe_b64decode(t[1] + "=" * (-len(t[1]) % 4)))
except Exception:
    print("jeton illisible"); sys.exit()
ra = c.get("resource_access") or {}
aud = c.get("aud")
print("iss:", c.get("iss")); print("azp:", c.get("azp")); print("typ:", c.get("typ"))
print("aud:", ",".join(aud) if isinstance(aud, list) else aud)
lst = aud if isinstance(aud, list) else ([aud] if aud else [])
sc = (c.get("scope") or "").split()
print("scope:", " ".join(sc) or "(aucun)")
print("kc-admin-api (scope):", "oui" if "kc-admin-api" in sc else "NON : à ajouter en Default au client (Keycloak >= 26.8.2)")
adm = [x for x in lst if "/admin/realms/" in str(x)]
print("aud API Admin:", ",".join(adm) if adm else "ABSENTE : attendue https://<keycloak>/admin/realms/<realm>")
print("exp-iat:", (c["exp"] - c["iat"]) if "exp" in c and "iat" in c else "?", "s")
print("sid:", "oui" if "sid" in c else "non")
print("resource_access:", ",".join(sorted(ra)) or "(aucune)")
print("realm-management.roles:", ",".join(sorted((ra.get("realm-management") or {}).get("roles", []))) or "(aucun)")
' 2>&1 || echo "python3 requis pour décoder le jeton"
  echo "-- API Admin : GET $admin/admin/realms/$realm/clients?max=1"
  local tout code corps
  tout="$(printf 'header = "Authorization: Bearer %s"\n' "$jeton" |
    curl -sS -m 20 -i -K - "$admin/admin/realms/$realm/clients?max=1" 2>&1 | tr -d '\r')"
  printf '%s\n' "$tout" | sed '/^$/q' | filtre
  code="$(printf '%s\n' "$tout" | sed -n '1s/^HTTP\/[0-9.]* \([0-9]*\).*/\1/p')"
  # Corps lu seulement pour un refus 401/403, et réduit à error / error_description ; jamais celui d'un 2xx.
  case "$code" in
    401|403)
      corps="$(printf '%s\n' "$tout" | sed '1,/^$/d')"
      for champ in error error_description; do
        v="$(printf '%s' "$corps" | sed -n "s/.*\"$champ\" *: *\"\([^\"]*\)\".*/\1/p" | head -n 1 | cut -c1-200)"
        [ -n "$v" ] && echo "$champ: $v"
      done ;;
  esac
  jeton=""
}

(
  charge_env
  if [ "$#" -eq 0 ]; then set -- Silvain.Eu headScale.silvain.eu riftbound; fi
  for r in "$@"; do test_realm "$r"; echo; done
)
