# Configurer un client Keycloak pour une application

Cette procédure explique comment déclarer un client OpenID Connect pour une application, le vérifier et appliquer sa configuration avec le deployer. Elle décrit aussi la liaison d'un client existant sans en prendre la gestion.

**Parcours rapide :** choisissez le profil, déclarez le client, choisissez les informations à injecter dans Coolify, puis relisez et appliquez le plan depuis l'interface.

## 1. Prérequis

- Une application enregistrée dans le catalogue et, pour l'injection de variables, liée à une ressource Coolify par un fichier `.coolify.yaml`.
- Un realm autorisé dans le fichier central `src/project/deployer/config/keycloak.yaml` du dépôt d'infrastructure.
- Un accès à l'interface du deployer depuis le réseau privé et les droits Keycloak nécessaires : opérateur pour le plan et son application, administrateur Keycloak pour l'adoption d'un client existant.
- Un client d'accès du deployer configuré pour ce realm. La lecture nécessite `view-clients` ; l'écriture nécessite aussi `manage-clients`. Ces droits sont attribués au compte de service dans Keycloak, pas dans le fichier de l'application.
- Le mode `DEPLOYER_KEYCLOAK_MODE=ecriture` pour appliquer des changements. En mode `lecture`, le plan reste consultable mais aucune écriture n'est possible.

Les clients système, notamment le client de connexion du deployer et ses clients d'accès à Keycloak, sont protégés : ils ne peuvent pas être gérés par ce parcours. La configuration des clients d'accès relève d'un administrateur.

## 2. Choisir le profil adapté

| Profil | Utilisation | Secret |
|---|---|---|
| `web-confidentiel` | Application web avec serveur et flux de connexion standard avec PKCE S256. | Oui |
| `spa-public-pkce` | Application exécutée dans le navigateur, avec flux standard et PKCE S256. | Non : ne jamais embarquer de secret dans le navigateur. |
| `service` | Communication entre services, sans redirection de navigateur. | Oui |
| `bearer` | Ressource protégée par des jetons. | Selon la configuration du client. |

Pour le profil `service`, l'activation du compte de service et l'attribution de ses rôles restent **manuelles dans Keycloak**. Le deployer ne les configure pas. Pour les autres profils, choisissez les réglages réellement pris en charge par l'application.

## 3. Déclarer le client

Dans le dépôt d'infrastructure, créez ou complétez le fichier de la stack, par exemple `src/project/mon-application/keycloak.yaml` :

```yaml
version: 1
clients:
  - id: mon-application
    realm: mon-realm
    client_id: mon-application
    nom: Mon application
    profil: web-confidentiel
    urls:
      racine: https://app.example.org
      redirection: /auth/callback
      deconnexion:
        - https://app.example.org/
    injection:
      - ressource: project/mon-application
        variables:
          OIDC_CLIENT_ID: client_id
          OIDC_ISSUER: issuer
          OIDC_CLIENT_SECRET: secret
```

Adaptez toutes les valeurs à votre application :

- `id` est l'identifiant logique stable, unique dans le dépôt ; `client_id` est le nom du client dans Keycloak et doit être unique dans son realm.
- `realm` doit correspondre exactement à un realm autorisé par le fichier central.
- `racine` est l'adresse publique de l'application. `redirection` doit être le chemin de rappel OIDC exact fourni par l'application ; un chemin relatif est résolu à partir de `racine`.
- `deconnexion` doit correspondre à l'adresse de retour attendue après déconnexion. Les redirections en production doivent utiliser HTTPS ; évitez les jokers.
- `ressource` désigne la ressource du catalogue. Sa liaison `.coolify.yaml` permet de retrouver la ressource Coolify.
- Les noms `OIDC_CLIENT_ID`, `OIDC_ISSUER` et `OIDC_CLIENT_SECRET` sont des **exemples** : utilisez les noms réellement consommés par votre application. Toute variable listée peut être écrite dans Coolify ; retirez celles que vous ne souhaitez pas injecter.

Une application peut nécessiter d'autres URL, des rôles de client ou des mappers pour exposer des groupes et des rôles dans les jetons. Ne les ajoutez qu'en fonction de ses besoins et vérifiez le plan avant application. Pour les options disponibles, consultez le schéma `docs/schemas/keycloak-stack.schema.json` du dépôt du deployer. Les rôles de realm et les affectations aux comptes de service se gèrent manuellement.

Le fichier ne doit contenir **aucun secret**. Pour un client public, ne déclarez pas d'injection `secret`. Pour un client confidentiel, le secret est lu depuis Keycloak au moment de l'injection ; limitez les accès aux variables Coolify, où il peut être consultable par les personnes autorisées.

## 4. Choisir les informations à injecter

L'injection associe des **noms de variables choisis par l'application** aux **informations fournies par le deployer**. Elle écrit dans les variables runtime de chaque ressource Coolify ciblée, pas dans les variables partagées ni dans le fichier `keycloak.yaml`. Seules les variables sélectionnées sont écrites ; ne déclarez que celles nécessaires à l'application.

### Informations disponibles

Exemple : Keycloak à `https://auth.example.org`, realm `mon-realm`, client `mon-application`. Les adresses sont données à titre illustratif.

| Information à déclarer | Valeur injectée | Usage typique |
|---|---|---|
| `secret` | Secret du client lu depuis Keycloak. | Authentification d'une application confidentielle. |
| `client_id` | `mon-application` | Identifiant du client OIDC. |
| `realm` | `mon-realm` | Nom du realm lorsqu'il est demandé séparément. |
| `issuer` | `https://auth.example.org/realms/mon-realm` | Émetteur OIDC ; suffit souvent si l'application utilise la découverte. |
| `url_discovery` | `<issuer>/.well-known/openid-configuration` | Document de découverte OIDC. |
| `url_jwks` | `<issuer>/protocol/openid-connect/certs` | Clés publiques utilisées pour vérifier les jetons. |
| `url_token` | `<issuer>/protocol/openid-connect/token` | Obtention des jetons. |
| `url_userinfo` | `<issuer>/protocol/openid-connect/userinfo` | Informations OIDC sur l'utilisateur. |
| `url_auth` | `<issuer>/protocol/openid-connect/auth` | Démarrage de l'authentification. |
| `redirection` | Première URL de redirection déclarée, après résolution ; par exemple `https://app.example.org/auth/callback`. | Application demandant explicitement son URL de retour. |
| `jwt_audience` | `mon-application` : le `client_id`. | Application configurée pour attendre cette audience. |

Dans le tableau, remplacez `<issuer>` par l'URL de la ligne `issuer`. Les URL OIDC sont construites à partir de la base Keycloak du fichier central et du realm, pas à partir de l'URL de l'application. `redirection` nécessite une redirection déclarée ; sans elle, aucune valeur ne peut être calculée. `jwt_audience` fournit actuellement le `client_id`, même si un mapper d'audience différent existe : vérifiez qu'il correspond à l'audience effectivement attendue par votre application.

> **Secret :** ne l'écrivez jamais dans Git. Son injection exige un client confidentiel géré, le mode écriture et les droits Keycloak nécessaires. Les clients publics et les clients `bearer` sans secret ne doivent pas recevoir cette injection. L'interface n'affiche pas la valeur, mais des personnes autorisées peuvent la consulter dans Coolify.

### Une ressource, avec les noms de variables de l'application

Ajoutez ce bloc sous la déclaration du client ; les noms à gauche sont des exemples à adapter :

```yaml
    injection:
      - ressource: project/mon-application
        variables:
          APP_OIDC_CLIENT: client_id
          APP_OIDC_SECRET: secret
          APP_OIDC_DISCOVERY_URL: url_discovery
          APP_OIDC_CALLBACK: redirection
```

Ici, `APP_OIDC_SECRET` reçoit le secret et `APP_OIDC_DISCOVERY_URL` l'adresse de découverte. Pour une application qui utilise `issuer` au lieu de `url_discovery`, remplacez la ligne concernée par le nom et l'information attendus, sans nécessairement injecter les deux.

### Plusieurs ressources et noms différents

Utilisez `ressources` pour appliquer la même association à plusieurs ressources, ou plusieurs entrées `ressource` si leurs noms de variables diffèrent :

```yaml
    injection:
      - ressources:
          - project/mon-application
          - project/mon-agent
        variables:
          OIDC_CLIENT_ID: client_id
          OIDC_ISSUER: issuer
      - ressource: data2/mon-service
        variables:
          SERVICE_OIDC_CLIENT: client_id
          SERVICE_OIDC_TOKEN_URL: url_token
```

Les deux premières ressources reçoivent chacune `OIDC_CLIENT_ID` et `OIDC_ISSUER` ; la troisième reçoit ses propres noms. Le même mécanisme peut distribuer un secret à plusieurs ressources confidentielles : ne le faites que si chacune en a réellement besoin. Un même nom de variable ne doit pas être déclaré plusieurs fois pour une même ressource, même depuis des clients différents. Chaque ressource doit exister au catalogue et être reliée à la bonne ressource Coolify.

### Contrôler le résultat

Dans l'interface, le deployer affiche l'état de chaque variable sans afficher sa valeur : `ok` si elle correspond, `divergent` si elle diffère, `absent` si elle manque et `non vérifiable` si la comparaison est impossible. En mode lecture, le secret n'est pas lu ; il peut donc être non vérifiable même si la variable existe. Consultez le motif affiché avant d'agir.

L'écriture d'une variable peut échouer après celle d'autres variables : il n'y a pas de retour arrière automatique. Corrigez la cause et relancez les écritures nécessaires. L'injection ne redéploie pas l'application.

## 5. Préparer l'application dans Coolify

1. Vérifiez la liaison de la stack à la bonne ressource Coolify et les droits du jeton Coolify utilisé par le deployer.
2. Vérifiez dans la configuration de l'application ou du compose les noms des variables attendues et leur utilisation au runtime.
3. Configurez les autres paramètres OIDC nécessaires à l'application, comme les scopes ou l'URL de rappel. L'issuer doit correspondre au realm choisi.
4. Protégez l'accès aux variables et ne placez pas de secret dans le dépôt, les journaux ou une capture d'écran.

L'injection ne redéploie pas l'application. Un redéploiement peut être nécessaire pour qu'elle lise les nouvelles variables. Vérifiez les effets sur un environnement de test avant toute intervention en production.

## 6. Vérifier et appliquer le plan

1. Soumettez le fichier à la revue habituelle du dépôt et assurez-vous que la version retenue est disponible dans le clone utilisé par le deployer.
2. Dans l'interface, ouvrez **Keycloak**, puis actualisez l'inventaire avec **Lire Keycloak**.
3. Ouvrez le plan, recherchez le client et examinez l'action proposée, les URL résolues, les rôles et les variables concernées. Le calcul du plan ne modifie pas Keycloak.
4. Sélectionnez uniquement les changements souhaités. Une suppression de rôle peut retirer ses affectations : examinez-la séparément.
5. Si le mode et vos droits l'autorisent, suivez les vérifications et confirmez avec l'empreinte demandée, puis cliquez sur **Appliquer la sélection**. Une confirmation supplémentaire peut être exigée.
6. Contrôlez le résultat et l'état des variables, puis redéployez l'application si nécessaire. Testez la connexion, la redirection, la déconnexion et les droits attendus avec un compte autorisé.

Si le plan a expiré ou si la configuration a changé, recalculez-le et relisez-le avant de confirmer. Une erreur pendant une application ou une injection peut laisser des changements déjà effectués : consultez le résultat, corrigez la cause et recalculez le plan au lieu de supposer un retour arrière.

## 7. Lier un client existant sans le modifier

Dans **Keycloak**, actualisez l'inventaire, puis choisissez **Lier un client**. Sélectionnez le client non lié et la ressource, vérifiez le récapitulatif et ajoutez la proposition au brouillon. Validez ensuite le brouillon et sa pull request selon le parcours de l'interface.

Cette liaison utilise `mode: observe` : elle référence le client et la ressource sans gérer ni écrire la configuration du client dans Keycloak. Une liaison n'est pas une adoption. Pour gérer ensuite un client existant, une déclaration gérée et une adoption explicite par un administrateur Keycloak sont nécessaires ; les clients système restent exclus.

## 8. Diagnostiquer

| Symptôme | Vérifications |
|---|---|
| Realm indisponible ou accès refusé | Realm déclaré, URL et secret du client d'accès, rôle `view-clients`. Avec Keycloak 26.8.2, vérifiez aussi le scope `kc-admin-api` et l'audience de l'API d'administration. |
| Plan refusé ou application désactivée | Mode du deployer, groupes de l'utilisateur, droits `manage-clients`, protection système et message du plan. |
| Redirection refusée | URL de rappel réellement envoyée par l'application, protocole HTTPS, hôte, chemin et éventuel port déclarés dans Keycloak. |
| Variables absentes ou divergentes | Ressource et liaison Coolify, noms de variables, droits du jeton et résultat de l'injection ; relancez uniquement après correction. |
| Connexion réussie mais accès refusé dans l'application | Groupes, rôles, scopes et claims attendus par l'application ; leur affectation aux utilisateurs se vérifie dans Keycloak. |

Pour les autres problèmes, consultez le [guide de diagnostic](../diagnostic.md).
