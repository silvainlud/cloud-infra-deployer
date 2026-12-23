#!/usr/bin/env bash
# Usage : sauvegardes-resume.sh <resume.json> <plan.json> <sortie.json> <sortie.md>
# Ajoute au résumé JSON la vue groupée (clé « vue ») et écrit le résumé Markdown correspondant. Nécessite jq.
set -euo pipefail
d="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
jq --slurpfile plan "$2" -f "$d/sauvegardes-vue.jq" "$1" >"$3.tmp"
mv "$3.tmp" "$3"
jq -r -f "$d/sauvegardes-resume.jq" "$3" >"$4"
