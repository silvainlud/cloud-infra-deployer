# cloud-infra-deployer

Déploiement de projets GitHub vers Coolify **sans exposer l'API Coolify** :

- un **proxy Go** (`deploy-gateway`) qui n'expose que `POST/GET /v1/deployments` et `POST /v1/deployments/{id}/rollback`,
  valide le jeton **OIDC GitHub Actions**, et ne travaille que sur les ressources listées dans `deploy/ressources.yaml`
  (dépôt `cloud-infra`) ;
- une **composite action** réutilisable qui met à jour une variable (un tag d'image), déclenche le déploiement, déclare un
  **GitHub Deployment**, publie un **rapport** et exécute un **healthcheck** facultatif.

La spécification de référence est `docs/specs/deploiement-github.md` du dépôt `cloud-infra`.

## Utiliser l'action

```yaml
jobs:
  deployer:
    runs-on: ubuntu-latest
    environment: production
    permissions: { id-token: write, deployments: write, contents: read }
    steps:
      - uses: silvainlud/cloud-infra-deployer@v1   # épingler un tag ou un SHA, jamais main
        with:
          ressource: riftbound-api
          valeur: ${{ needs.build.outputs.tag }}
          environnement: production
          healthcheck: true
          healthcheck_url: https://api.example.org/version
          healthcheck_jsonpath: $.version      # facultatif : sans lui, seul le code HTTP est validé
```

Entrées, sorties et défauts : voir [`action.yml`](action.yml). Points à connaître :

- `url_proxy` vaut `https://deploy.project.silvain.eu` par défaut (HTTPS obligatoire, sauf `localhost` en test).
- le **nom de la variable n'est jamais fourni par l'appelant** : il est déclaré dans `ressources.yaml`.
- `rollback: true` restaure l'ancienne valeur en cas d'échec (déploiement ou healthcheck) ; les migrations de données ne sont pas annulées.
- `commenter: true` publie un commentaire de PR unique et mis à jour (permission `pull-requests: write`).
- `environnement` doit correspondre au claim OIDC `environment` : le job appelant déclare `environment:`.
- JSONPath accepté : `$.a.b`, `$.a[0].b` (sous-ensemble, traduit en `jq`). Opérateurs : `egal`, `regex`, `existe`.
- Dépendances sur le runner : `bash`, `curl`, `jq`. Aucune action tierce.

Le jeton OIDC (durée de vie courte) est redemandé à chaque appel au proxy et masqué dans les journaux.

## Proxy

Sous-commandes de l'image `ghcr.io/silvainlud/cloud-infra-deployer:<tag>` (privée, tag exact) :

| Commande | Rôle |
|---|---|
| `serve` | démarre le proxy (refuse de démarrer si `ressources.yaml` est absent ou invalide) |
| `valider <fichier>` | valide `ressources.yaml` ; utilisée par la CI de cloud-infra |
| `sante` | sonde `/healthz` en local (HEALTHCHECK du conteneur) |

### Configuration (variables d'environnement)

| Variable | Défaut | Rôle |
|---|---|---|
| `DEPLOY_LISTEN` | `:8080` | adresse d'écoute |
| `DEPLOY_RESSOURCES_FILE` | `/config/ressources.yaml` | fichier d'autorisation |
| `DEPLOY_STATE_DIR` | (vide : mémoire seule) | volume d'état (idempotence, déploiements, 24 h) |
| `DEPLOY_OIDC_ISSUER` | `https://token.actions.githubusercontent.com` | émetteur attendu |
| `DEPLOY_OIDC_JWKS_URL` | `<émetteur>/.well-known/jwks` | clés publiques |
| `DEPLOY_OIDC_AUDIENCE` | `deploy-gateway` | audience attendue |
| `DEPLOY_OWNER_ID` | **obligatoire** | `repository_owner_id` attendu (id GitHub du propriétaire) |
| `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN` | **obligatoires** | un couple par serveur du fichier (`serveurs.<x>.coolify: NOM`) |
| `DEPLOY_COOLIFY_ENVS_PATH` | `/api/v1/applications/{uuid}/envs` | route des variables (à confirmer selon la version de Coolify) |
| `DEPLOY_RATE_REPO` / `DEPLOY_RATE_RESSOURCE` | `20` / `10` | requêtes par minute et par dépôt / par ressource |

### Sécurité (résumé)

Signature RS256 vérifiée sur le JWKS GitHub (cache, rechargement limité), `iss`, `aud`, `exp`/`nbf` (tolérance 60 s),
`repository_owner_id`, puis liste blanche **dépôt × ref × environnement** par ressource (refs par défaut `main`/`master`).
Refus uniforme `403` (alias inconnu ou non autorisé), valeur validée par la regex ancrée de la variable, corps limité à 8 Ko,
champs inconnus refusés, un déploiement actif par ressource, limitation de débit, clé d'idempotence, journal d'audit JSON sans
jeton. Les jetons Coolify ne sont jamais journalisés ni renvoyés.

## Développement

```bash
make check          # go vet, go test, bats, shellcheck
tests/lancer.sh     # bats seul (Docker si bats n'est pas installé)
```

Un dev container est fourni (`.devcontainer/`). Le faux Coolify (`internal/fakecoolify`) et le faux proxy/GitHub
(`tests/fake_server.py`) rejouent succès, échec, délai et 5xx.

Publication : tag `vX.Y.Z` → le workflow `image.yml` pousse l'image **privée** sur ghcr.io ; le tag glissant `v1` de l'action
se déplace à la main après chaque version compatible. Le workflow `ci.yml` exécute l'action contre un faux proxy.

## Points à confirmer (non inventés)

1. **Version de Coolify** (project) et route exacte de mise à jour des variables d'une application Docker Compose :
   configurable par `DEPLOY_COOLIFY_ENVS_PATH` ; le client fait `GET`, puis `PATCH` (variable existante) ou `POST` (absente).
   `url_coolify` reste vide tant que le format du lien n'est pas confirmé.
2. **Pilote Riftbound API** : dépôt GitHub exact, nom de la variable, environnements, regex de valeur (dans `ressources.yaml`).
3. **Jeton de lecture ghcr.io** (`read:packages`) pour que Coolify tire l'image privée ; le paquet doit rester privé.
4. Le **tag `v1`** de l'action et l'environnement GitHub `ci-test` (job `action` de la CI) sont à créer à la publication.
