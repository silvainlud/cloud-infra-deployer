# Mettre en place les GitHub Actions

## 1. Configurer le job

Les workflows qui appellent le deployer doivent tourner sur `ubuntu-latest` ou sur un runner compatible Bash, `curl` et `jq`.

```yaml
permissions:
  id-token: write
  contents: read

jobs:
  operation:
    runs-on: ubuntu-latest
    environment: production
    steps:
      - uses: actions/checkout@v4
      - uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
        with:
          ressource: mon-application
          valeur: ${{ needs.build.outputs.tag }}
          environnement: production
```

Le paramètre `environment` du job doit correspondre à l'environnement déclaré dans l'appel de l'action.

## 2. Autoriser les permissions

| Permission | Usage |
|---|---|
| `id-token: write` | Obtenir le jeton OIDC requis pour authentifier le workflow. |
| `contents: read` | Lire les fichiers du dépôt applicatif. |
| `contents: write` | Écrire ou créer une branche pour les crons ou une autre opération documentaire. |
| `deployments: write` | Créer le GitHub Deployment. |
| `pull-requests: write` | Ajouter un commentaire ou ouvrir une pull request. |

Accordez uniquement les permissions réellement utilisées.

## 3. Choisir une URL

L'URL publique par défaut est `https://api.deploy.project.silvain.eu`. La valeur doit être personnalisée uniquement si votre instance du deployer utilise une autre adresse :

```yaml
with:
  url_proxy: https://deployer.example.org
```

Utilisez HTTPS en dehors des tests locaux.

## 4. Épingler une version

Préférez :

- une version majeure validée : `@v2` ;
- un tag de version précis : `@v2.3.1` ;
- un SHA immutable pour une exigence de reproduction forte.

Évitez `@main` en production.

## 5. Lire le résultat

Chaque action ajoute un résumé au journal GitHub. Les actions de synchronisation créent également un artefact et une sortie `summary-dir`.

En cas d'échec, récupérez l'identifiant de l'opération affiché dans le résumé, puis utilisez-le pour rechercher les logs de la gateway.

## 6. Les secrets ne sont pas des entrées

Ne transmettez pas de jeton Coolify, secret Keycloak, clé Healthchecks ou secret Databasus à une action. Ces informations sont lues uniquement par la gateway depuis sa configuration sécurisée.
