#!/usr/bin/env bash
# Propose, par une pull request, les fichiers de destination modifiés par « ecrire-crons » (URL ou UUID de ping Healthchecks).
# Jamais de push sur la branche de base : un seul commit, sur la branche dédiée cloud-infra/crons, puis une PR vers la branche du workflow.
#
# Variables : FICHIERS (fichier texte : un fichier de destination par ligne, relatif au dépôt), GH_TOKEN (github_token), BASE (branche cible,
# défaut GITHUB_REF_NAME), BRANCHE (défaut cloud-infra/crons), REMOTE_URL (défaut ${GITHUB_SERVER_URL}/${GITHUB_REPOSITORY}.git), GITHUB_API_URL,
# GITHUB_REPOSITORY, GITHUB_REF, GITHUB_REF_TYPE, GITHUB_EVENT_NAME, GITHUB_OUTPUT. Le dépôt courant est le workspace (HEAD = commit de base).
# Le workspace et HEAD restent intacts : le commit est fabriqué avec un index temporaire (le build qui suit embarque les fichiers modifiés).
# Idempotent : commit remplacé si la branche existe, branche non repoussée si identique, PR réutilisée, PR fermée s'il n'y a plus rien à proposer.
# Aucune valeur écrite n'est affichée (ni diff, ni contenu) ; seuls les noms de fichiers le sont.
set -euo pipefail

: "${FICHIERS:?}" "${GH_TOKEN:?}" "${GITHUB_REPOSITORY:?}" "${GITHUB_API_URL:=https://api.github.com}"
BRANCHE="${BRANCHE:-cloud-infra/crons}"
BASE="${BASE:-${GITHUB_REF_NAME:-}}"
REMOTE_URL="${REMOTE_URL:-${GITHUB_SERVER_URL:-https://github.com}/${GITHUB_REPOSITORY}.git}"
TITRE="chore(crons): URL de ping Healthchecks"
sortie() { echo "$1=$2" >>"${GITHUB_OUTPUT:-/dev/null}"; }
sortie pr ""

# Seulement depuis une branche : jamais depuis un tag, une pull request ni un autre événement.
case "${GITHUB_EVENT_NAME:-push}" in
  pull_request|pull_request_target) echo "ℹ️ PR des crons ignorée : exécution sur une pull request"; exit 0 ;;
esac
if [ "${GITHUB_REF_TYPE:-branch}" != branch ] || [[ "${GITHUB_REF:-refs/heads/$BASE}" != refs/heads/* ]]; then
  echo "ℹ️ PR des crons ignorée : la ref n'est pas une branche (${GITHUB_REF:-?})"; exit 0
fi
[ -n "$BASE" ] || { echo "::error::❌ branche de base inconnue"; exit 1; }
if [ "$BASE" = "$BRANCHE" ]; then
  echo "ℹ️ PR des crons ignorée : le workflow tourne déjà sur la branche $BRANCHE"; exit 0
fi
case "$BRANCHE" in cloud-infra/crons) ;; *) echo "::error::❌ branche $BRANCHE interdite (seule cloud-infra/crons est écrite)"; exit 1 ;; esac

mapfile -t fichiers <"$FICHIERS"
[ "${#fichiers[@]}" -gt 0 ] || { echo "ℹ️ aucune destination alimentée : rien à proposer"; exit 0; }
for f in "${fichiers[@]}"; do
  case "$f" in /*|..|../*|*/..|*/../*|"") echo "::error::❌ chemin de destination interdit : $f"; exit 1 ;; esac
done

api() { # méthode chemin [corps]
  local m=$1 p=$2
  if [ $# -ge 3 ]; then
    curl -sS -X "$m" -H "Authorization: Bearer $GH_TOKEN" -H 'Accept: application/vnd.github+json' -H 'Content-Type: application/json' --data-binary "$3" "$GITHUB_API_URL$p"
  else
    curl -sS -X "$m" -H "Authorization: Bearer $GH_TOKEN" -H 'Accept: application/vnd.github+json' "$GITHUB_API_URL$p"
  fi
}

proprietaire="${GITHUB_REPOSITORY%%/*}"
pr_ouverte() { api GET "/repos/$GITHUB_REPOSITORY/pulls?head=$proprietaire:$BRANCHE&base=$BASE&state=open" | jq -r '.[0].number // empty'; }

# Dépôt public : l'URL de ping est une capacité (connaître l'UUID suffit à pinguer ce check) et entre dans l'historique Git.
if [ "$(api GET "/repos/$GITHUB_REPOSITORY" | jq -r '.private | tostring')" = false ]; then
  echo "::warning::⚠️ ce dépôt est public : les URL ou UUID de ping Healthchecks y seraient lisibles par tous. Réservez cette fonction à un dépôt privé (pr: false pour ne pas les committer)."
fi

# Y a-t-il quelque chose à proposer par rapport à la base (HEAD) ? Seuls les noms des fichiers sont lus.
modifies="$(git status --porcelain --untracked-files=no -- "${fichiers[@]}" | sed 's/^...//')"
if [ -z "$modifies" ]; then
  n="$(pr_ouverte)"
  if [ -n "$n" ]; then
    echo "🧹 base à jour : fermeture de la PR #$n"
    api POST "/repos/$GITHUB_REPOSITORY/issues/$n/comments" '{"body":"Les fichiers de destination des crons sont déjà à jour sur la branche de base : cette pull request n'"'"'est plus nécessaire. Fermée automatiquement."}' >/dev/null
    api PATCH "/repos/$GITHUB_REPOSITORY/pulls/$n" '{"state":"closed"}' >/dev/null
  else
    echo "✅ rien à proposer : les destinations sont à jour sur $BASE"
  fi
  exit 0
fi
echo "📝 fichiers modifiés :"
echo "$modifies" | sed 's/^/  • /'

# Commit fabriqué hors du workspace : index temporaire, uniquement les fichiers de destination, HEAD inchangé.
tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT
export GIT_INDEX_FILE="$tmp/index"
git read-tree HEAD
git add -- "${fichiers[@]}"
arbre="$(git write-tree)"
unset GIT_INDEX_FILE
parent="$(git rev-parse HEAD)"
nom_auteur="${GIT_AUTHOR_NAME:-github-actions[bot]}"
courriel_auteur="${GIT_AUTHOR_EMAIL:-41898282+github-actions[bot]@users.noreply.github.com}"
commit="$(GIT_AUTHOR_NAME="$nom_auteur" GIT_AUTHOR_EMAIL="$courriel_auteur" GIT_COMMITTER_NAME="$nom_auteur" GIT_COMMITTER_EMAIL="$courriel_auteur" \
  git commit-tree "$arbre" -p "$parent" -m "$TITRE")"

# Authentification du push par en-tête (jamais dans l'URL ni dans les journaux).
git_distant() {
  if [[ "$REMOTE_URL" == http* ]]; then
    local h
    h="$(printf 'x-access-token:%s' "$GH_TOKEN" | base64 -w0)"
    echo "::add-mask::$h"
    git -c "http.extraheader=Authorization: Basic $h" "$@"
  else
    git "$@"
  fi
}

# Branche inchangée (même base, même contenu) : pas de nouveau push, la PR existante reste telle quelle.
pousser=true
if git_distant fetch --quiet --no-tags --depth=2 "$REMOTE_URL" "+refs/heads/$BRANCHE:refs/remotes/cloud-infra-crons/tete" 2>/dev/null; then
  distant="refs/remotes/cloud-infra-crons/tete"
  if [ "$(git rev-parse "$distant^{tree}")" = "$arbre" ] && [ "$(git rev-parse "$distant^" 2>/dev/null || true)" = "$parent" ]; then
    pousser=false
    echo "⏭️ la branche $BRANCHE est déjà à jour"
  fi
fi
if [ "$pousser" = true ]; then
  # Branche dédiée aux crons, remplacée à chaque exécution (un seul commit) : push forcé, uniquement vers cloud-infra/crons.
  git_distant push --quiet --force "$REMOTE_URL" "$commit:refs/heads/$BRANCHE"
  echo "⬆️ branche $BRANCHE mise à jour"
fi

n="$(pr_ouverte)"
corps_pr="Fichiers de destination des crons Healthchecks mis à jour par l'action \`crons\` (valeurs masquées dans les journaux) :

$(echo "$modifies" | sed 's/^/- `/; s/$/`/')

Pull request ouverte et mise à jour automatiquement ; elle n'est jamais fusionnée automatiquement : relecture humaine. Les valeurs sont stables tant que les checks existent."
if [ -n "$n" ]; then
  echo "🔁 PR #$n réutilisée"
  api PATCH "/repos/$GITHUB_REPOSITORY/pulls/$n" "$(jq -nc --arg b "$corps_pr" '{body: $b}')" >/dev/null
  sortie pr "${GITHUB_SERVER_URL:-https://github.com}/$GITHUB_REPOSITORY/pull/$n"
else
  rep="$(api POST "/repos/$GITHUB_REPOSITORY/pulls" "$(jq -nc --arg t "$TITRE" --arg h "$BRANCHE" --arg b "$BASE" --arg c "$corps_pr" '{title: $t, head: $h, base: $b, body: $c}')")"
  url="$(jq -r '.html_url // empty' <<<"$rep")"
  [ -n "$url" ] || { echo "::error::❌ ouverture de la pull request impossible ($(jq -r '.message // "réponse inattendue"' <<<"$rep")) : le réglage « Allow GitHub Actions to create and approve pull requests » est-il activé, et permissions: pull-requests: write accordé ?"; exit 1; }
  echo "🆕 PR ouverte : $url"
  sortie pr "$url"
fi
