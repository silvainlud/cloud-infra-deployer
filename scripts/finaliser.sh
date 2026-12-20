#!/usr/bin/env bash
# Étape finale (if: always()) : statut du Deployment GitHub, commentaire de PR facultatif.
# Variables : DEP_GH_ID STATUT MESSAGE ANNULE DEP_URL_ENV COMMENTER RAPPORT DEP_RESSOURCE DEP_ENVIRONNEMENT
set -uo pipefail
here="$(dirname "$0")"
# shellcheck source=lib.sh
. "$here/lib.sh"
rc=0
groupe "📌 Statut du Deployment GitHub et rapport"
if [[ -n "${DEP_GH_ID:-}" ]]; then
  if [[ "${ANNULE:-false}" == true ]]; then
    "$here/github-deployment.sh" statut "$DEP_GH_ID" inactive "Job annulé ; le déploiement Coolify en cours n'est pas interrompu" || rc=1
  else
    case "${STATUT:-}" in
      reussi) "$here/github-deployment.sh" statut "$DEP_GH_ID" success "Déploiement réussi" "${DEP_URL_ENV:-}" || rc=1 ;;
      restaure) "$here/github-deployment.sh" statut "$DEP_GH_ID" failure "Échec, ancienne valeur restaurée (rollback)" || rc=1 ;;
      *) "$here/github-deployment.sh" statut "$DEP_GH_ID" failure "Échec : ${MESSAGE:-voir le rapport}" || rc=1 ;;
    esac
  fi
fi
if [[ "${COMMENTER:-false}" == true && -f "${RAPPORT:-}" ]]; then
  "$here/github-deployment.sh" commenter "$RAPPORT" || rc=1
fi
fin_groupe
exit "$rc"
