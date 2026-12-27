# Action `crons`

La [GitHub Action `crons`](../../../actions/crons/action.yml) synchronise les checks Healthchecks.io déclarés par un dépôt applicatif, écrit les URL de ping dans les fichiers prévus puis ouvre une pull request si demandé.

> **Avertissement** : réservez cette action à un dépôt privé. Une URL de ping est une capacité permettant de signaler un check et peut être conservée dans Git.

## Fichier de configuration des crons

Dans le dépôt de l'application, créez `.cloud-infra/crons.yaml` :

```yaml
version: 1
ressource: mon-application
defauts:
  fuseau: Europe/Paris
  grace: 30m
destinations:
  application:
    fichier: config/healthchecks.env
    format: dotenv
    valeur: url
crons:
  nettoyage:
    nom: Nettoyage quotidien
    cron: "0 6 * * *"
    chemins:
      application: HEALTHCHECK_NETTOYAGE
  synchronisation:
    nom: Synchronisation périodique
    periode: 6h
    grace: 1h
    chemins:
      application: HEALTHCHECK_SYNCHRONISATION
```

Le fichier de destination `config/healthchecks.env` doit déjà exister dans le dépôt. Après une application réussie, il contiendra les clés `HEALTHCHECK_NETTOYAGE` et `HEALTHCHECK_SYNCHRONISATION` avec leurs URL de ping. L'application doit utiliser ces valeurs pour signaler ses exécutions : la synchronisation ne crée pas les tâches planifiées dans l'application.

| Champ | Rôle |
|---|---|
| `version` | Version du format : `1`. |
| `ressource` | Alias de la ressource déclarée dans `ressources.yaml` côté deployer. |
| `defauts.fuseau` | Fuseau IANA réel de l'application pour les expressions cron ; `UTC` par défaut. |
| `defauts.grace` | Délai de grâce avant alerte, `1h` par défaut ; chaque cron peut le remplacer. |
| `destinations` | Fichiers à modifier, facultatifs, cinq au maximum. Chaque fichier doit exister et rester dans le dépôt. Formats : `properties`, `dotenv` ou `yaml`. |
| `destinations.<nom>.valeur` | `url` par défaut, ou `uuid` si l'application construit elle-même l'URL de ping. |
| `crons.<cle>.nom` | Nom du check affiché dans Healthchecks.io. La clé doit être stable : elle contribue au slug `<ressource>-<cle>`. |
| `cron` ou `periode` | Horaire cron à cinq champs, sans secondes, **ou** intervalle comme `6h` ; ne pas déclarer les deux pour le même check. |
| `chemins` | Pour chaque destination nommée, clé ou chemin dans le fichier où écrire la valeur. |
| `actif` | `false` met le check en pause sans le supprimer. |
| `adopter` | UUID d'un check existant à reprendre pour conserver son historique et son URL. |
| `canaux` | Liste facultative de noms de canaux du projet Healthchecks ; par défaut, tous les canaux du projet. |

Un [exemple plus détaillé](../../exemples/crons.yaml) présente notamment une destination Spring et l'adoption d'un check existant. Ne mettez ni clé API Healthchecks ni URL de ping dans `crons.yaml`.

## Fournir l'identifiant de ping à l'application

L'action récupère l'URL de ping de chaque check auprès du deployer. Elle peut écrire cette URL ou seulement l'identifiant du check dans un ou plusieurs fichiers du dépôt, selon les `destinations` et les `chemins` déclarés. C'est l'application qui doit ensuite lire la valeur et envoyer le ping : l'action ne modifie pas son code.

### Choisir entre l'URL complète et l'UUID

Le champ `valeur` est défini **par destination** :

| Valeur | Exemple écrit | Quand l'utiliser |
|---|---|---|
| `url` (défaut) | `https://ping.example.org/ping/05712bf6-23b8-4713-ac4d-ff3aec11f734` | L'application attend l'adresse de ping complète. |
| `uuid` | `05712bf6-23b8-4713-ac4d-ff3aec11f734` | L'application attend uniquement l'identifiant et construit elle-même l'URL. |

Ces valeurs sont fictives. Pour `uuid`, l'application doit connaître la base de ping de **votre** instance Healthchecks et joindre l'UUID à cette base. La base utilisée par le deployer vient de `sauvegardes.healthchecks_ping_url` ; elle peut inclure un chemin comme `/ping/`. Ne confondez pas cette adresse de ping avec l'adresse de l'interface Healthchecks.

L'UUID comme l'URL permettent de reconstituer l'adresse de ping : protégez-les tous deux et ne les publiez pas dans un dépôt public, un journal ou un artefact.

### Écrire dans plusieurs formats

Un même cron peut alimenter plusieurs destinations. Chaque nom sous `chemins` correspond à une destination, et chaque destination choisit son format et la valeur écrite :

```yaml
version: 1
ressource: mon-application
destinations:
  variables:
    fichier: config/healthchecks.env
    format: dotenv
    valeur: url
  spring:
    fichier: src/main/resources/application.properties
    format: properties
    valeur: uuid
  configuration:
    fichier: config/application.yaml
    format: yaml
    valeur: uuid
crons:
  nettoyage:
    nom: Nettoyage quotidien
    cron: "0 6 * * *"
    chemins:
      variables: HEALTHCHECK_NETTOYAGE
      spring: app.jobs.nettoyage.healthcheck-uuid
      configuration: app.jobs.nettoyage.healthcheck-uuid
```

Les trois fichiers doivent déjà exister. Après synchronisation avec `appliquer: true`, voici les valeurs attendues pour l'UUID fictif ci-dessus :

**Fichier dotenv** `config/healthchecks.env` :

```dotenv
HEALTHCHECK_NETTOYAGE=https://ping.example.org/ping/05712bf6-23b8-4713-ac4d-ff3aec11f734
```

Le chemin est le nom de la variable : lettres, chiffres et `_`, sans chiffre initial. L'application ou son environnement d'exécution doit charger ce fichier : sa simple présence dans le dépôt ne définit pas automatiquement une variable d'environnement.

**Fichier properties** `src/main/resources/application.properties` :

```properties
app.jobs.nettoyage.healthcheck-uuid=05712bf6-23b8-4713-ac4d-ff3aec11f734
```

Le chemin désigne la clé complète. Avec une valeur Spring existante comme `${HEALTHCHECK_NETTOYAGE_UUID:}`, l'action remplace seulement la valeur par défaut après `:` : une variable d'environnement peut toujours la surcharger.

**Fichier YAML** `config/application.yaml` :

```yaml
app:
  jobs:
    nettoyage:
      healthcheck-uuid: 05712bf6-23b8-4713-ac4d-ff3aec11f734
```

Le chemin utilise des points pour les clés imbriquées ; les indices de liste sont également possibles, par exemple `app.jobs[0].healthcheck-uuid`. Les segments de clé doivent rester simples : lettres, chiffres, `_` ou `-`.

Pour `dotenv` et `properties`, la dernière occurrence d'une clé existante est remplacée ; si elle manque, elle est ajoutée. Pour YAML, l'action met à jour la valeur au chemin indiqué et peut créer les éléments intermédiaires. Le fichier YAML peut être réécrit si une modification en place n'est pas possible : vérifiez la pull request.

Les chemins de fichiers sont relatifs à la racine du dépôt, sans `..` ni chemin absolu ; chaque fichier doit rester dans le dépôt, y compris après résolution des liens symboliques, et ne pas dépasser 1 Mo. Une destination peut servir à plusieurs crons, à condition d'utiliser une clé ou un chemin distinct pour chacun.

### Récupérer l'URL dans le workflow

Si l'application n'utilise aucun des formats ci-dessus, la sortie `urls` de l'action contient un objet JSON associant chaque clé de cron à son URL de ping. Elle est vide en simulation. Une étape ultérieure peut exploiter cette sortie pour son propre mécanisme de configuration ; c'est alors à vous de gérer son stockage et sa transmission de manière sécurisée. Ne l'affichez pas dans les journaux et ne l'ajoutez pas à un artefact public. Il n'est pas nécessaire de déclarer une destination si aucun fichier ne doit être modifié.

### Autoriser la ressource côté deployer

Un administrateur doit également ajouter le bloc `crons` à la ressource correspondante dans `src/project/deployer/config/ressources.yaml` :

```yaml
ressources:
  mon-application:
    # Autres champs obligatoires de la ressource déjà configurée
    crons:
      namespace: mon-namespace
      maximum: 20
      workflows:
        - .github/workflows/deploy.yml@refs/heads/main
```

Le namespace doit exister dans `sauvegardes.namespaces`, avec sa clé Healthchecks configurée côté deployer. `maximum` limite le nombre de checks ; `workflows` est facultatif et restreint les workflows autorisés. Ce bloc complète une ressource existante : il ne remplace pas ses autres champs obligatoires. L'alias doit être identique à celui du fichier applicatif.

Commencez par une simulation et contrôlez le résumé. Par défaut, `supprimer_orphelins: true` peut supprimer les checks appartenant à cette ressource qui ne figurent plus dans le fichier ; utilisez `false` pour les signaler sans les supprimer. Un plan vide est refusé pour la purge sauf déclaration explicite de `purge_complete: true`. Une erreur sur un cron empêche les suppressions.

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

La synchronisation modifie les fichiers de destination existants dans le workspace ; le build suivant peut donc les intégrer.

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
