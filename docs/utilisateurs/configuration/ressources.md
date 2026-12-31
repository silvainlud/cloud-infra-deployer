# Comprendre la configuration des ressources

Les workflows GitHub ne fournissent pas directement les identifiants Coolify ni les noms de variables sensibles. Ils utilisent un alias de ressource déclaré dans la configuration du deployer.

## Principe

```yaml
ressources:
  mon-application:
    # informations techniques configurées par l'administrateur
```

Dans un workflow :

```yaml
- uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
  with:
    ressource: mon-application
    valeur: 1.2.3
    environnement: production
```

Le deployer vérifie que :

- la ressource existe ;
- le dépôt est autorisé à l'utiliser ;
- la branche ou la référence est autorisée ;
- l'environnement correspond à celui du claim OIDC ;
- la valeur respecte la règle définie pour la variable.

## Informations utiles

Pour ajouter une application depuis GitHub et la configurer dans Coolify, suivez [Ajouter le déploiement d'une application](deploiement-application.md).

Pour ajouter une sauvegarde de base ou de fichiers, consultez [Ajouter une sauvegarde](sauvegarde.md).

Pour configurer un client d'authentification, consultez [Configurer un client Keycloak](client-keycloak.md).

Une ressource autorise généralement :

- un serveur Coolify ;
- une application ou un service ;
- une variable à mettre à jour ;
- les dépôts autorisés ;
- les références autorisées ;
- les environnements autorisés ;
- les workflows autorisés pour certaines opérations.

L'appelant ne doit jamais fournir directement :

- l'UUID Coolify ;
- le nom de variable sensible ;
- le jeton Coolify ;
- une URL interne d'administration ;
- un secret Databasus, Zerobyte ou Healthchecks.

## Vérifier une erreur de ressource

Les erreurs fréquentes sont :

- alias inexistant ;
- environnement différent de celui déclaré dans le workflow ;
- branche ou pull request non autorisée ;
- workflow non autorisé ;
- valeur qui ne correspond pas à la règle prévue ;
- ressource hors du périmètre du dépôt appelant.

La liste exacte des alias est administrée dans `ressources.yaml`. Les utiliser dans un workflow après validation évite les erreurs silencieuses.

## Icône d'une stack

L'interface affiche une icône par stack (diagramme, images Docker, sauvegardes). Elle est choisie dans cet ordre :

1. un fichier `icon.<extension>` (`svg`, `png`, `webp`, `jpg`, `jpeg`, `gif` ou `ico`, 2 Mo au plus) à la racine du dossier de la stack ou de la sous-stack dans cloud-infra, par exemple `data2/immich/icon.svg` ;
2. l'icône du même nom sur [selfh.st/icons](https://selfh.st/icons/), chargée par le navigateur depuis le CDN jsDelivr (`cdn.jsdelivr.net`) ;
3. pour une sous-stack, l'icône (`icon.<extension>`) de son parent le plus proche qui en a une (jamais celle du dossier serveur) ;
4. une icône générique, sans erreur visible si le CDN est injoignable.

Le fichier est lu dans le clone du dépôt (git-sync) : l'icône apparaît après la prochaine synchronisation. Si un proxy pose une politique de sécurité (CSP), `img-src` doit autoriser `cdn.jsdelivr.net`.
