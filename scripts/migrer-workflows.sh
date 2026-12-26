#!/usr/bin/env bash
# Met à jour les références `uses:` vers cloud-infra-deployer dans les workflows d'un ou plusieurs dépôts locaux.
# Voir docs/rust/MIGRATION-WORKFLOWS.md. Simulation par défaut : affiche le diff, n'écrit rien.
#
# Usage : scripts/migrer-workflows.sh --vers v2|v3 [--appliquer] <dossier-dépôt>...
#   --vers v2      anciennes références (racine @v1, crons@v1, …) -> actions/<nom>@v2 ; contrat /v1/* du proxy Go (étape 1)
#   --vers v3      @v1 et @v2 -> actions/<nom>@v3 ; contrat /api/tasks du service Rust (étape 2)
#   --appliquer    écrit les fichiers (sinon : simulation)
# Ne touche qu'aux lignes `uses: silvainlud/cloud-infra-deployer…@v<N>` (tag de version, jamais un SHA). Ne commit rien, ne pousse rien.
# Signale, sans les modifier : url_proxy explicite, références épinglées par SHA, checkout du dépôt de l'action (ref: …).
# Code de sortie : 1 si une référence épinglée par SHA reste à traiter à la main, 0 sinon.
set -euo pipefail

vers=""; appliquer=false; depots=()
while (($#)); do
  case "$1" in
    --vers) vers="${2:-}"; shift 2 ;;
    --appliquer) appliquer=true; shift ;;
    -h|--help) sed -n '2,11p' "$0"; exit 0 ;;
    -*) echo "option inconnue : $1" >&2; exit 2 ;;
    *) depots+=("$1"); shift ;;
  esac
done
[[ "$vers" == v2 || "$vers" == v3 ]] || { echo "--vers v2|v3 est obligatoire" >&2; exit 2; }
((${#depots[@]})) || { echo "indiquer au moins un dossier de dépôt" >&2; exit 2; }

DEP='silvainlud/cloud-infra-deployer'
NOMS='crons|sauvegardes|traefik-proxy|traefik'
# Versions sources acceptées : v1 (racine), v1.x.y ; pour v3 aussi v2, v2.x.y. Un tag déjà égal ou supérieur à la cible n'est pas touché.
if [[ "$vers" == v2 ]]; then SRC='v1[.0-9]*'; else SRC='v[12][.0-9]*'; fi
reecrire() {
  sed -E \
    -e "s#(uses:[[:space:]]*['\"]?)${DEP}/(${NOMS})@${SRC}#\1${DEP}/actions/\2@${vers}#" \
    -e "s#(uses:[[:space:]]*['\"]?)${DEP}@${SRC}#\1${DEP}/actions/deployer@${vers}#" \
    -e "s#(uses:[[:space:]]*['\"]?)${DEP}/actions/(${NOMS}|deployer)@${SRC}#\1${DEP}/actions/\2@${vers}#" \
    "$1"
}

code=0
for d in "${depots[@]}"; do
  wf="$d/.github/workflows"
  [[ -d "$wf" ]] || { echo "⚠️  $d : pas de .github/workflows, ignoré" >&2; continue; }
  echo "== $d"
  for f in "$wf"/*.yml "$wf"/*.yaml; do
    [[ -f "$f" ]] || continue
    grep -q "$DEP" "$f" || continue
    tmp="$(mktemp)"; reecrire "$f" >"$tmp"
    if cmp -s "$f" "$tmp"; then
      echo "   (inchangé) $f"
    else
      diff -u --label "a/${f#"$d"/}" --label "b/${f#"$d"/}" "$f" "$tmp" || true
      $appliquer && cat "$tmp" >"$f"
    fi
    rm -f "$tmp"
    # Avertissements : ce que sed ne doit pas deviner.
    if grep -qE "${DEP}[^[:space:]]*@[0-9a-f]{40}" "$f"; then
      grep -nE "${DEP}[^[:space:]]*@[0-9a-f]{40}" "$f" | sed "s#^#   ⚠️  $f:#; s#\$#   <- épinglé par SHA : à traiter à la main#" || true
      code=1
    fi
    grep -nE '^\s*url_proxy:' "$f" | sed "s#^#   ℹ️  $f:#; s#\$#   <- url_proxy explicite : voir le guide (domaine)#" || true
    grep -nE "repository:[[:space:]]*${DEP}" "$f" | sed "s#^#   ⚠️  $f:#; s#\$#   <- checkout de l'action : vérifier ref: et chemins#" || true
  done
done
$appliquer || echo "Simulation : relancer avec --appliquer pour écrire (puis relire git diff, commit, PR)."
exit "$code"
