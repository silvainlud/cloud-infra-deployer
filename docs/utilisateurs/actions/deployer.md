# Action `deployer`

La [GitHub Action `deployer`](../../../actions/deployer/action.yml) met à jour une variable autorisée d'une ressource Coolify, déclenche son déploiement et peut vérifier son état ou le contenu publié.

## Exemple minimal

```yaml
permissions:
  id-token: write
  deployments: write
  contents: read

jobs:
  build:
    runs-on: ubuntu-latest
    outputs:
      tag: ${{ steps.meta.outputs.tag }}
    steps:
      - id: meta
        run: echo "tag=sha-${GITHUB_SHA::7}" >> "$GITHUB_OUTPUT"

  deploy:
    needs: build
    runs-on: ubuntu-latest
    environment: production
    steps:
      - uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
        with:
          ressource: mon-application
          valeur: ${{ needs.build.outputs.tag }}
          environnement: production
```

## Healthcheck

```yaml
- uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
  with:
    ressource: mon-api
    valeur: ${{ needs.build.outputs.tag }}
    environnement: production
    healthcheck: true
    healthcheck_url: https://api.example.org/version
    healthcheck_jsonpath: $.version
    healthcheck_attendu: ${{ needs.build.outputs.tag }}
    healthcheck_operateur: egal
```

Les opérateurs disponibles sont `egal`, `regex` et `existe`. Sans JSONPath, seule la réponse HTTP est contrôlée.

## Retour arrière

```yaml
rollback: true
```

Lorsque le déploiement ou le healthcheck échoue, l'action peut restaurer l'ancienne valeur si elle est connue. Les migrations de données ne sont pas annulées.

## Commentaire de pull request

```yaml
commenter: true
```

L'action publie un commentaire unique et le met à jour. Nécessite `pull-requests: write`.

## Paramètres principaux

| Paramètre | Défaut | Description |
|---|---|---|
| `ressource` | obligatoire | Alias déclaré dans la configuration du deployer. |
| `valeur` | obligatoire | Nouvelle valeur de la variable autorisée. |
| `environnement` | obligatoire | Doit correspondre au `environment` du job GitHub. |
| `rollback` | `false` | Restaure l'ancienne valeur en cas d'échec. |
| `commenter` | `false` | Publie ou met à jour un commentaire de PR. |
| `healthcheck` | `false` | Active le contrôle après déploiement. |
| `healthcheck_url` | vide | URL interrogée par le healthcheck. |
| `healthcheck_code` | `200` | Code attendu. |
| `delai` | `1800` | Durée maximale de l'action en secondes. |
| `url_proxy` | URL publique | Adresse de la gateway. |

Les autres paramètres sont documentés dans [`action.yml`](../../../actions/deployer/action.yml).

## Sorties

- `run_id` : identifiant du run dans l'interface du deployer ;
- `run_url` : lien vers l'exécution ;
- `statut` : `reussi`, `echec` ou `restaure` ;
- `ancienne_valeur`, `duree`, `url_coolify`, `sante` et `healthcheck_valeur`.

Ne stockez pas `ancienne_valeur` dans un fichier : elle peut être sensible selon la ressource.
