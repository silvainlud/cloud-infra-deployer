# Ajouter le déploiement d'une application

Cette procédure décrit l'ajout d'une application à la liste des ressources déployables depuis GitHub Actions ou depuis l'interface du deployer.

## 1. Préparer l'application dans Coolify

Dans Coolify :

1. créez ou retrouvez l'application à déployer ;
2. placez-la dans le projet et l'environnement attendus ;
3. vérifiez que son déploiement peut être déclenché via l'API autorisée du deployer ;
4. configurez son image Docker ou son build Git ;
5. créez une variable d'environnement contenant le tag de l'image ou la valeur de version déployée ;
6. vérifiez que Coolify peut tirer cette image, notamment si elle est privée.

Exemple de variable pour une application Docker :

```env
TAG_VERSION_MON_APPLICATION=sha-a1b2c3d
```

Dans le compose ou le Dockerfile, cette variable doit piloter l'image réellement déployée :

```yaml
services:
  application:
    image: ghcr.example.org/organisation/mon-application:${TAG_VERSION_MON_APPLICATION}
```

Le deployer ne choisit pas automatiquement le nom de cette variable. Il faut le déclarer ensuite dans `ressources.yaml`.

## 2. Récupérer les informations Coolify

Vous avez besoin de :

- l'UUID de l'application ;
- le nom logique du serveur utilisé dans le deployer ;
- le nom du projet et de l'environnement dans Coolify ;
- le nom exact de la variable de tag ou de version.

Ne déduisez pas l'UUID d'une URL présentant un autre format. Copiez-le depuis la ressource ou depuis l'export de liaison utilisé par votre infrastructure.

## 3. Ajouter le couple serveur/Coolify

Dans `src/project/deployer/config/ressources.yaml`, déclarez le serveur Coolify si celui-ci n'est pas déjà présent :

```yaml
version: 1

serveurs:
  project:
    coolify: PROJECT
  data2:
    coolify: DATA2

ressources:
  mon-application:
    serveur: project
    uuid: "VOTRE_UUID_COOLIFY"
    depots:
      - exemple/mon-application
    environnements:
      - production
    refs:
      - refs/heads/main
    variable:
      nom: TAG_VERSION_MON_APPLICATION
      valeur: "^[A-Za-z0-9._-]{1,128}$"
      rollback: true
    delai_deploiement: 1200
    delai_sante: 600
    url_sante: https://mon-application.example.org
```

La clé `coolify: PROJECT` signifie que le deployer utilise les variables d'environnement :

```env
COOLIFY_PROJECT_URL=https://coolify.example.org
COOLIFY_PROJECT_TOKEN=<jeton_à_lecture_et_ecriture_limited>
```

Ces variables restent dans la configuration du service Coolify du deployer, jamais dans `ressources.yaml` ni dans Git.

## 4. Comprendre les champs

| Champ | Obligatoire | Rôle |
|---|---|---|
| `serveur` | oui | Nom logique correspondant à une entrée de `serveurs`. |
| `uuid` | oui | UUID de l'application dans Coolify. |
| `depots` | oui | Dépôts GitHub autorisés à déployer cette ressource. |
| `environnements` | oui | Valeurs exactes acceptées par le claim GitHub `environment`. |
| `refs` | non | Références GitHub autorisées. Défaut : `refs/heads/main` et `refs/heads/master`. |
| `variable.nom` | oui | Nom de la variable Coolify mise à jour. |
| `variable.valeur` | oui | Regex ancrée `^...$` contrôlant la valeur envoyée. |
| `variable.rollback` | non | Autorise ou non le retour à l'ancienne valeur. |
| `delai_deploiement` | non | Temps maximal d'attente du déploiement Coolify, 1200 secondes par défaut. |
| `delai_sante` | non | Temps maximal d'attente de santé, 600 secondes par défaut. |
| `url_sante` | non | URL HTTPS utilisée pour contrôler la ressource après déploiement. |

## 5. Restreindre les valeurs

Une valeur comme `1.2.3` peut être limitée ainsi :

```yaml
valeur: "^v?[0-9]+\\.[0-9]+\\.[0-9]+([+-][A-Za-z0-9.-]+)?$"
```

Pour un SHA court :

```yaml
valeur: "^sha-[A-Fa-f0-9]{7,64}$"
```

Les regex doivent toujours être ancrées avec `^` et `$`. Les valeurs trop larges ou les séquences dynamiques de shell ne sont pas autorisées.

## 6. Autoriser un dépôt et un environnement

Exemple pour autoriser deux dépôts :

```yaml
depots:
  - exemple/api
  - exemple/plateforme

environnements:
  - production
  - staging

refs:
  - refs/heads/main
  - refs/tags/v*
```

Les dépôts doivent être au format exact `proprietaire/depot`, sans joker. Les références peuvent utiliser `*` avec parcimonie.

Le job GitHub doit déclarer exactement un environnement autorisé :

```yaml
permissions:
  id-token: write
  deployments: write
  contents: read

jobs:
  deploy:
    runs-on: ubuntu-latest
    environment: production
```

## 7. Configurer le workflow GitHub

```yaml
jobs:
  build:
    runs-on: ubuntu-latest
    outputs:
      tag: ${{ steps.metadata.outputs.tag }}
    steps:
      - id: metadata
        run: echo "tag=1.4.2" >> "$GITHUB_OUTPUT"

  deploy:
    needs: build
    runs-on: ubuntu-latest
    environment: production
    permissions:
      id-token: write
      deployments: write
      contents: read
    steps:
      - uses: silvainlud/cloud-infra-deployer/actions/deployer@v2
        with:
          ressource: mon-application
          valeur: ${{ needs.build.outputs.tag }}
          environnement: production
          rollback: true
          healthcheck: true
          healthcheck_url: https://mon-application.example.org/version
          healthcheck_jsonpath: $.version
          healthcheck_attendu: ${{ needs.build.outputs.tag }}
```

La valeur doit respecter la regex `variable.valeur`. `valeur` ne doit jamais contenir un secret.

## 8. Valider la configuration

Depuis le dépôt contenant `ressources.yaml` :

```bash
cd rust
cargo run -p deployer-web -- valider ../src/project/deployer/config/ressources.yaml
```

Pour vérifier l'accès à Coolify et la présence de la variable :

```bash
cd rust
cargo run -p deployer-web -- diagnostic mon-application ../src/project/deployer/config/ressources.yaml
```

Le diagnostic ne doit pas afficher le jeton Coolify ni les valeurs sensibles.

## 9. Vérifications avant la mise en production

- le service est démarré avec l'UUID exact ;
- la variable existe dans Coolify ou peut être créée à l'application ;
- l'image privée peut être tirée par Coolify ;
- le compose utilise bien la variable déclarée ;
- le dépôt, la branche ou le tag sont autorisés ;
- l'environnement GitHub est autorisé ;
- la valeur respecte la regex ;
- les délais correspondent au temps réel de démarrage ;
- le rollback est autorisé seulement si le retour à l'ancien tag est sûr ;
- les migrations de données ne sont pas couvertes par le rollback automatique.

## 10. Exemple complet

Un exemple autonome est disponible dans [ressources-deploiement.yaml](../../exemples/ressources-deploiement.yaml).
