# Premiers pas avec le deployer

## Avant de commencer

Vous avez besoin de :

- l'URL de l'interface du deployer ;
- un compte autorisé dans Keycloak ;
- l'autorisation correspondant à votre périmètre ;
- l'identifiant exact de la ressource ou du cluster à utiliser.

Demandez à l'administrateur les noms des ressources déclarées plutôt que de les deviner.

## Se connecter

1. Ouvrez l'URL de l'interface.
2. Cliquez sur la connexion Keycloak.
3. Vérifiez que votre compte affiche les bonnes équipes ou groupes.
4. Revenez au tableau de bord.

Les lecteurs peuvent consulter les informations. Les opérateurs peuvent effectuer les opérations autorisées. Certaines opérations demandent une ré-authentification ou une confirmation supplémentaire.

## Lire le tableau de bord

Le tableau de bord présente généralement :

- les ressources et leur état ;
- les exécutions récentes ;
- les opérations à confirmer ;
- les problèmes de configuration ou de synchronisation ;
- les liens vers Coolify, les dépôts ou les pages concernées.

Une ressource non saine ne signifie pas toujours qu'une nouvelle opération est nécessaire. Consultez d'abord la dernière exécution et les indications de santé.

## Utiliser une action GitHub

Si le workflow appartient à un dépôt applicatif :

1. ouvrez [la mise en place des actions](actions/installation.md) ;
2. ajoutez `id-token: write` aux permissions ;
3. déclarez l'environnement GitHub ;
4. épinglez une version comme `@v2` ;
5. utilisez l'entrée correspondante à votre opération ;
6. vérifiez le résumé et les sorties du run.

Exemple minimal de déploiement :

```yaml
permissions:
  id-token: write
  deployments: write
  contents: read

jobs:
  deploy:
    runs-on: ubuntu-latest
    environment: production
    steps:
      - uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
        with:
          ressource: mon-application
          valeur: ${{ github.sha }}
          environnement: production
```

## Vérifier une opération

Pour une opération démarrée depuis l'interface ou depuis GitHub :

1. retrouvez son identifiant dans le résumé ou la page *Exécutions* ;
2. vérifiez sa progression ;
3. contrôlez l'état final ;
4. en cas d'échec, récupérez le code stable affiché dans l'action ;
5. recherchez l'identifiant dans les journaux de la gateway si davantage de détails sont nécessaires.

Ne partagez jamais un jeton, un secret ou le contenu complet d'une variable sensible dans une issue ou un ticket.
