# Action `crons`

La [GitHub Action `crons`](../../../actions/crons/action.yml) synchronise les checks Healthchecks.io déclarés par un dépôt applicatif, écrit les URL de ping dans les fichiers prévus puis ouvre une pull request si demandé.

> **Avertissement** : réservez cette action à un dépôt privé. Une URL de ping est une capacité permettant de signaler un check et peut être conservée dans Git.

## Workflow recommandé

Les opérations doivent être effectuées avant la construction de l'image qui embarque les fichiers modifiés :

```yaml
permissions:
  id-token: write
  contents: write
  pull-requests: write

steps:
  - uses: actions/checkout@v4

  - uses: silvainlud/cloud-infra-deployer/actions/crons@v2
    with:
      fichier: .cloud-infra/crons.yaml
      appliquer: true
      supprimer_orphelins: true
      pr: true

  - run: ./build-image.sh

  - uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
    with:
      ressource: mon-application
      valeur: ${{ github.sha }}
      environnement: production
```

La synchronisation crée les fichiers de destination dans le workspace ; le build suivant peut donc les intégrer.

## Simulation

```yaml
appliquer: false
```

Cette valeur empêche toute écriture dans Healthchecks.io et dans les fichiers du dépôt.

## Pull request

Avec `pr: true`, les modifications sont proposées sur une branche `cloud-infra/crons`, sans pousser directement sur la branche de base.

Pour permettre le fonctionnement normal des workflows après la création de la PR :

- autorisez les GitHub Actions à créer et approuver des pull requests dans les paramètres du dépôt ;
- utilisez un jeton d'App GitHub ou un PAT fin avec `github_token` si vous voulez que la PR déclenche la CI.

Un workflow utilisant uniquement `GITHUB_TOKEN` peut créer une PR qui ne déclenchera pas les workflows à cause des limites de GitHub.

## Paramètres

| Paramètre | Défaut | Description |
|---|---|---|
| `fichier` | `.cloud-infra/crons.yaml` | Chemin du fichier de crons. |
| `ressource` | vide | Alias attendu dans `ressources.yaml`, utilisé comme garde-fou. |
| `appliquer` | `false` | Active les écritures. |
| `supprimer_orphelins` | `true` | Supprime les checks sans correspondance dans le fichier. |
| `pr` | `true` | Ouvre ou met à jour une pull request. |
| `github_token` | `github.token` | Jeton utilisé pour la branche et la PR. |

## Sorties

- `id` : identifiant du run ;
- `summary-dir` : dossier des résumés ;
- `urls` : JSON des URL de ping, masqué dans les journaux ;
- `modifie` : indique si les fichiers ont changé ;
- `pr` : URL de la pull request créée ou réutilisée.

Sur une pull request, n'utilisez que la validation. Les jetons OIDC de référence de pull request ne disposent pas de l'autorisation nécessaire pour cette opération.
