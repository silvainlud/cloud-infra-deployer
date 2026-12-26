#!/usr/bin/env bash
# Ouvre le dernier rapport e2e (web/tests/rapport/index.html).
#  - poste avec écran et xdg-open (sans $BROWSER) : ouvre le fichier ;
#  - sinon (devcontainer, SSH…) et terminal interactif : sert le dossier sur http://localhost:$E2E_RAPPORT_PORT (8099) au premier plan, Ctrl+C pour arrêter ;
#    si $BROWSER est défini (VS Code l'ouvre sur l'hôte), il reçoit l'URL ; sinon VS Code propose le port redirigé ;
#  - sans terminal (CI) : affiche seulement le chemin.
dir="${1:-$(dirname "$0")/rapport}"; index="$dir/index.html"; port="${E2E_RAPPORT_PORT:-8099}"
[ -f "$index" ] || { echo "Aucun rapport ($index absent) : lancez d'abord make test-e2e" >&2; exit 1; }
echo "Rapport : $(cd "$dir" && pwd)/index.html"
if [ -z "${BROWSER:-}" ] && command -v xdg-open >/dev/null 2>&1 && { [ -n "${DISPLAY:-}" ] || [ -n "${WAYLAND_DISPLAY:-}" ]; }; then
  xdg-open "$index" >/dev/null 2>&1 || true; exit 0
fi
[ -t 0 ] || { echo "(terminal non interactif : rapport non servi ; make e2e-rapport pour le servir)"; exit 0; }
command -v python3 >/dev/null 2>&1 || { echo "python3 requis pour servir le rapport" >&2; exit 1; }
url="http://localhost:$port/index.html"
echo "Rapport servi sur $url (Ctrl+C pour arrêter ; dans un devcontainer, le port $port est redirigé par VS Code)"
if [ -n "${BROWSER:-}" ]; then ( sleep 1; "$BROWSER" "$url" >/dev/null 2>&1 || true ) & fi
cd "$dir" && python3 -m http.server "$port" --bind 127.0.0.1
