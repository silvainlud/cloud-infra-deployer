#!/usr/bin/env bats
load helper
setup() { . "$RACINE/scripts/lib.sh"; }

@test "jsonpath: sous-ensemble traduit en jq" {
  [ "$(jsonpath_vers_jq '$.version')" = ".version" ]
  [ "$(jsonpath_vers_jq '$.a.b')" = ".a.b" ]
  [ "$(jsonpath_vers_jq '$.a[0].b')" = ".a[0].b" ]
  [ "$(jsonpath_vers_jq '$[2]')" = ".[2]" ]
}

@test "jsonpath: expressions hors sous-ensemble refusées" {
  for e in '$..a' '$.a[?(@.x)]' '$.a[*]' '$.a["b"]' '.a' '$' 'a.b' '$.a;rm' '$.a | env' '$.a-b' ''; do
    run jsonpath_vers_jq "$e"
    [ "$status" -ne 0 ] || { echo "accepté: $e"; return 1; }
  done
}

@test "code http: exact et classe" {
  code_http_ok 200 200
  code_http_ok 2xx 204
  ! code_http_ok 200 204
  ! code_http_ok 2xx 301
  ! code_http_ok 2xx 500
  ! code_http_ok 200 000
}

@test "url proxy: https seulement, http toléré pour localhost" {
  url_https_ou_local https://api.deploy.project.silvain.eu
  url_https_ou_local http://localhost:8080
  url_https_ou_local http://127.0.0.1:9
  ! url_https_ou_local http://api.deploy.project.silvain.eu
  ! url_https_ou_local http://localhost.evil.com
  ! url_https_ou_local ftp://x
}

@test "md: échappe les pipes et retours ligne" {
  [ "$(md $'a|b\nc')" = 'a\|b c' ]
}

@test "healthcheck: code seul, sans lire le corps" {
  demarrer_faux; echo 'pas du json' >"$SCEN/health.json"
  hc_une_tentative "$BASE/health" 200 "" egal x
  echo 500 >"$SCEN/health_code"
  ! hc_une_tentative "$BASE/health" 200 "" egal x
  hc_une_tentative "$BASE/health" 5xx "" egal x
  arreter_faux
}

@test "healthcheck: jsonpath egal / regex / existe" {
  demarrer_faux; echo '{"version":"1.4.2","build":{"n":[7]}}' >"$SCEN/health.json"
  hc_une_tentative "$BASE/health" 200 '$.version' egal 1.4.2
  [ "$HC_VALEUR" = "1.4.2" ]
  ! hc_une_tentative "$BASE/health" 200 '$.version' egal 1.4.3
  hc_une_tentative "$BASE/health" 200 '$.version' regex '^1\.4\.[0-9]+$'
  hc_une_tentative "$BASE/health" 200 '$.build.n[0]' egal 7
  hc_une_tentative "$BASE/health" 200 '$.build' existe && return 1
  ! hc_une_tentative "$BASE/health" 200 '$.absent' existe
  ! hc_une_tentative "$BASE/health" 200 '$..version' egal 1.4.2
  arreter_faux
}

@test "healthcheck: JSON invalide compte comme une tentative échouée" {
  demarrer_faux; echo '<html>' >"$SCEN/health.json"
  ! hc_une_tentative "$BASE/health" 200 '$.version' egal 1
  arreter_faux
}

@test "healthcheck: HTTP refusé hors localhost" {
  ! hc_une_tentative "http://example.invalid/health" 200 "" egal x
  [ "$HC_CODE" = 000 ]
}

@test "healthcheck: boucle, réussit à la 3e tentative" {
  demarrer_faux; echo 503 >"$SCEN/health_code"
  ( sleep 0.7; echo 200 >"$SCEN/health_code"; echo '{"version":"2"}' >"$SCEN/health.json" ) &
  hc_boucle "$BASE/health" 200 '$.version' egal 2 20 10 0.3
  [ "$HC_TENTATIVES" -ge 2 ]
  arreter_faux
}

@test "healthcheck: boucle, épuise les essais" {
  demarrer_faux; echo 500 >"$SCEN/health_code"
  ! hc_boucle "$BASE/health" 200 "" egal x 20 3 0
  [ "$HC_TENTATIVES" = 3 ]
  arreter_faux
}
