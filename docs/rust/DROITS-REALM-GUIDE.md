# Guide : configurer le realm Keycloak dédié aux droits par périmètre

> **Statut : guide rédigé à partir du code et des documents du dépôt, jamais exécuté sur un Keycloak réel.** Les libellés de la
> console d'administration (Keycloak 26.8.2) sont donnés de mémoire : les points non vérifiés sont marqués **⚠ non vérifié**.
> Rien ici ne bascule le deployer : tant que `DEPLOYER_DROITS_MODELE` n'est pas positionné, le comportement actuel est inchangé.
> Contexte : `DROITS-PERIMETRES.md` (§6, §8), `DROITS-BASCULE.md`, `keycloak-extension/README.md`.

Convention : `<realm>` = le nom du nouveau realm (à choisir ; ce guide ne le présume pas), `<keycloak>` = `https://auth.silvain.eu`,
`<deployer>` = l'URL publique du deployer. Ne jamais utiliser le realm `master`.

## 0. Ce qui est automatique et ce qui est manuel

| Élément | Qui |
|---|---|
| Realm, client de connexion `deployer`, mapper, durées de jeton | **à la main** (ce guide) |
| Rôles du client `deployer` (23 permissions + marqueur `deployer.catalogue.v1`) | **automatique** : synchronisés par le deployer (`access_sync`). Ne pas les créer à la main : un rôle absent du catalogue est **supprimé** (avec ses affectations) à la synchronisation |
| Groupes Lecteur/Opérateur périmétrés, groupes personnalisés (définition) | page de gestion des accès du deployer (ou **à la main**, §6) |
| **Membres des groupes** (affecter une personne) | **toujours dans Keycloak**, jamais depuis le deployer (*Groups → groupe → Members*) |
| Groupe de droits globaux (attribut `deployer_global`) | **toujours à la main** (non délégué à l'interface, décision de sécurité) |
| Provider Java sur chaque nœud Keycloak | **à la main** (§8) |

État du code : la synchronisation est branchée au démarrage en modèle `perimetres` **si** `KEYCLOAK_DROITS_SECRET` est défini (§3) ; elle est testée sur un
faux Keycloak, jamais sur un vrai. Verrou local au processus : une seule instance du deployer est supportée. Sans secret, les rôles ne sont pas créés : voir §5.

## 1. Créer le realm

1. Console d'administration → liste des realms → *Create realm*.
2. *Realm name* : `<realm>` ; *Enabled* : On → *Create*.
3. *Realm settings → General* : *User profile enabled* reste On (défaut Keycloak 26) ; *Unmanaged attributes* : **Disabled**
   (les attributs `perimetre` sont portés par les **groupes**, pas par les utilisateurs : le mapper ne lit jamais d'attribut utilisateur).
4. *Realm settings → Login* : désactiver *User registration*, *Forgot password* selon votre politique ; ne pas activer l'e-mail comme identifiant
   si les comptes viennent d'une fédération (le `sub` change entre realms : voir `DROITS-BASCULE.md`, jamais de fusion par e-mail).
5. *Realm settings → Sessions* : *SSO Session Idle/Max* au choix. Le renouvellement des droits par le deployer utilise le jeton de
   renouvellement : tant que la session SSO vit, le deployer obtient un nouveau jeton à chaque échéance et en lit le claim (le jeton fait foi, jamais de lecture des groupes) ; à son expiration, le deployer coupe la session (401).
6. *Realm settings → Tokens* : **Access Token Lifespan** et surtout la durée du **jeton d'identité**. Le client `deployer` lit les droits
   dans le jeton d'identité et les considère valides **jusqu'à son `exp`** (retrait de droit pris en compte au plus tard à l'échéance).
   Valeur de départ proposée : **5 minutes** (décision à valider par l'utilisateur, `DROITS-PERIMETRES.md` §10 q.3). Le jeton d'identité
   suit en pratique la durée du jeton d'accès du client : ⚠ non vérifié, relever l'`exp` d'un jeton réel (§9).

## 2. Client OIDC de connexion (`deployer`)

*Clients → Create client*.

- *Client type* : OpenID Connect ; *Client ID* : **`deployer`** (valeur de `OIDC_CLIENT_ID` ; le mapper et le catalogue visent ce client).
- *Capability config* : *Client authentication* **On** ; *Authorization* Off ; *Standard flow* **On** ; *Direct access grants*, *Implicit flow*,
  *Service accounts roles*, *Device grant* **Off**.
- *Login settings* : *Valid redirect URIs* : exactement `<deployer>/auth/callback` (c'est `OIDC_REDIRECT_URL`) ; pas de joker.
  *Valid post logout redirect URIs* : `<deployer>/` ; *Web origins* : vide ; *Root/Home URL* : `<deployer>`.
- *Advanced → Advanced settings* : **Proof Key for Code Exchange Code Challenge Method = `S256`** (le deployer envoie toujours
  `code_challenge_method=S256`). Access Token Lifespan du client : surcharge possible ici plutôt qu'au niveau du realm.
- *Credentials* : *Client Id and Secret*. Copier le secret **directement** dans la variable Coolify `OIDC_CLIENT_SECRET`, sans le conserver ailleurs.
- *Client scopes* : scopes par défaut `openid`, `profile`, `email` suffisent (le deployer demande `openid profile email`).
  **Audience** : le jeton d'identité porte `aud = deployer` par défaut (le deployer vérifie `aud` contenant `OIDC_CLIENT_ID` ; si `azp` est
  présent il doit valoir le client, et un `aud` multiple exige `azp = deployer`). Ne pas ajouter d'audience supplémentaire sans raison.
- *Client scopes → `deployer-dedicated` → Add mapper → By configuration → « Deployer – droits par périmètre »* (une fois le provider installé,
  §8) : *Name* `deployer_acces` ; *Deployer client id* (`deployer.client.id`) = **`deployer`** ; **Add to ID token : On** (obligatoire : le deployer ne
  lit pas le jeton d'accès) ; *Add to access token* / *userinfo* : Off (inutile, évite de grossir les jetons). Le claim produit s'appelle `deployer_acces`.
- Retirer l'ancien mapper *Group Membership* `groups` de ce client : il n'est utile qu'au modèle historique (`DEPLOYER_VIEWER_GROUPS`,
  `DEPLOYER_OPERATOR_GROUPS`). ⚠ Le garder tant que `DEPLOYER_DROITS_MODELE` n'est pas `perimetres`, et le retirer au retrait de l'ancien modèle.
- Ré-authentification (actions sensibles Keycloak/clusters) : le deployer envoie `prompt=login`, `max_age=0` et demande l'`acr` ; le realm doit
  gérer le niveau de ré-authentification utilisé aujourd'hui (voir `KEYCLOAK-CLIENTS.md`). ⚠ À reproduire à l'identique dans le nouveau realm avant d'ouvrir.

## 3. Client de service pour l'administration des groupes

Ce client est utilisé par deux fonctions, toutes deux actives uniquement en modèle `perimetres` et seulement si `KEYCLOAK_DROITS_SECRET` est défini : la **synchronisation du
catalogue de rôles** au démarrage (`rust/adapters/src/keycloak_roles_http.rs`, `rust/web/src/access_boot.rs`) et la **gestion des groupes** de la page Accès (définition seulement : le deployer lit les membres, il n'en ajoute ni n'en retire)
(`keycloak_groups_http.rs`, API `/api/acces/*`). Les deux sont testées sur un faux Keycloak seulement. Les rôles `manage-users` ci-dessous servent à la seconde ; pour la seule
synchronisation, `view-clients` + `manage-clients` suffisent. Le nom `deployer-droits` est le défaut (`KEYCLOAK_DROITS_CLIENT_ID`).

*Clients → Create client* : *Client ID* **`deployer-droits`** (provisoire) ; *Client authentication* On ; *Service accounts roles* On ; tous les flux
(standard, implicit, direct access, device) **Off** ; aucune redirect URI. Pas de lien avec `deployer-acces` (qui sert à lire les clients dans les realms existants :
`KEYCLOAK-ACCES.md`).

- *Client scopes → Add client scope* → **`kc-admin-api`** → **Default** (obligatoire depuis Keycloak 26.8.2, sinon l'API Admin répond 401 : même
  piège que `KEYCLOAK-ACCES.md`).
- *Service accounts roles → Assign role → Filter by clients → `realm-management`*, **au minimum** (⚠ non vérifié : à confirmer en exécutant l'adaptateur,
  puis réduire si possible) :

| Rôle `realm-management` | Pourquoi |
|---|---|
| `query-groups` | rechercher les groupes |
| `view-users` | lire groupes, **membres (lecture seule : nombre et auto-modification)**, attributs de groupe |
| `manage-users` | créer/modifier/supprimer les groupes, leurs attributs (`perimetre`) et affecter des rôles de client aux groupes (Keycloak n'a pas de droit plus fin pour les écritures de groupes ; le deployer n'appelle jamais l'ajout/retrait de membres) |
| `view-clients` | lire le client `deployer` et ses rôles |
| `manage-clients` | créer/mettre à jour/supprimer les **rôles du client `deployer`** (synchronisation du catalogue) |

  Ne pas donner `realm-admin`. `manage-clients` et `manage-users` sont puissants (voir les limites décrites en `KEYCLOAK-CLIENTS.md` §9) : un secret compromis
  permet de se donner tous les droits ; le secret va directement dans Coolify, jamais dans le dépôt. ⚠ Un jeton de service valide 60 s, sans jeton de renouvellement
  (*Advanced* → durée du jeton d'accès 60 s).
- Le **mapper `deployer_acces` ne va pas sur ce client** : il sert à la connexion des personnes (§2). Ce client n'a besoin d'aucun mapper.
- Variables Coolify (lues au démarrage en modèle `perimetres`) : `KEYCLOAK_DROITS_SECRET` (obligatoire pour activer la synchronisation ; sans lui le deployer démarre
  et journalise « catalogue non synchronisé »), `KEYCLOAK_DROITS_CLIENT_ID` (défaut `deployer-droits`). L'adresse de Keycloak et le realm sont déduits de `OIDC_ISSUER`
  (`<adresse>/realms/<realm>`), le client dont les rôles sont synchronisés est `OIDC_CLIENT_ID`. Pour la seule synchronisation, `view-clients` + `manage-clients` suffisent (⚠ non vérifié).

## 4. Rôles du client `deployer`

**Ne rien créer à la main.** Le catalogue (`deployer_domain::access::catalog`, `CATALOG_VERSION` = 1) définit : `applications.read|operate`,
`executions.read|operate`, `backups.read|operate`, `crons.read|operate`, `docker-images.read|operate`, `clusters.read|operate`, `keycloak.read|operate|admin`,
`diagram.read` (périmétrés) ; `admin.pipelines`, `admin.traefik`, `coolify-links.read|write`, `confirmations.read|write`, `access.manage` (globaux) ;
plus le rôle marqueur `deployer.catalogue.v1` (ne jamais l'affecter). Un rôle inconnu du catalogue qui apparaît dans le claim est ignoré côté deployer.

## 5. Attendre la synchronisation : solution d'attente (⚠ à valider avec vous)

Tant que la synchronisation au démarrage n'est pas branchée, deux options :

1. **Attendre** (recommandé) : le premier démarrage en mode `perimetres` créera les rôles.
2. Créer à la main, *une seule fois*, **exactement** les 23 noms de la liste du §4 + `deployer.catalogue.v1` dans *Clients → deployer → Roles* ; les
   descriptions seront corrigées par la synchronisation (sans recréer les rôles). Toute faute de frappe sera **supprimée** par la synchronisation.

## 6. Groupes, attributs et affectations

Les groupes de Keycloak portent des **attributs** natifs (*Groups → groupe → Attributes*) : ils ne dépendent pas du profil utilisateur
(*User profile* concerne les utilisateurs). ⚠ non vérifié sur 26.8.2 ; si les attributs de groupe étaient restreints, ils doivent être déclarés autorisés.

**Groupes périmétrés** (un groupe = un périmètre) :

| Groupe (`Deployer | <périmètre> - <type>`, unique) | Attribut | Rôles de client `deployer` affectés **au groupe** |
|---|---|---|
| `Deployer | losc - Viewer` | `perimetre` = `losc` | `applications.read`, `executions.read`, `backups.read`, `crons.read`, `docker-images.read`, `clusters.read`, `keycloak.read`, `diagram.read` |
| `Deployer | losc - Operator` | `perimetre` = `losc` | les rôles de Lecteur + `applications.operate`, `executions.operate`, `backups.operate`, `crons.operate`, `docker-images.operate`, `clusters.operate` (**pas** `keycloak.operate/admin`) |

- Le périmètre est le **nom exact de la stack principale** dans cloud-infra (2ᵉ segment du chemin `<serveur>/<stack>/…`) ; une seule valeur par groupe ;
  `tous` (minuscules) est réservé à l'accès à toutes les stacks, à n'accorder qu'à des personnes de confiance.
- Affecter les rôles **au groupe** (*Groups → groupe → Role mapping → Assign role → Filter by clients → deployer*), **jamais à l'utilisateur** : le mapper ne lit
  que les rôles directs du groupe. Pas de rôle composite, pas de sous-groupe porteur d'héritage (non pris en compte).
- Un utilisateur peut appartenir à plusieurs groupes de périmètres différents (Opérateur `losc`, Lecteur `rcl`) : aucun produit croisé.

**Groupes par défaut, créés par le deployer** (rien à faire à la main, voir `DROITS-PERIMETRES.md` §6.1 bis) : `Deployer | Viewer`, `Deployer | Operator`,
`Deployer | Administrator`. Créés **sans membre** au démarrage, après les rôles (modèle `perimetres` ou synchronisation seule, §10), avec les attributs
`deployer_universel=true` (couvre tous les périmètres, droits globaux compris) et `deployer_default=<viewer|operator|administrator>` (identifiant technique stable :
ne les renommez pas par erreur, mais un renommage ne crée pas de doublon). Leurs droits : Viewer = toutes les lectures ; Operator = Viewer + actions
courantes (hors écriture Keycloak) ; Administrator = tout le catalogue. Ils ne sont **jamais modifiés** par le deployer ; ajoutez-y les personnes dans Keycloak
(*Groups → groupe → Members*), jamais de droit à l'utilisateur. Un groupe de même nom sans `deployer_default` fait échouer la création : ajoutez l'attribut ou renommez-le.

Les groupes périmétrés personnalisés se créent depuis la page Accès et se nomment automatiquement `Deployer | <périmètre> - <type>` (exemples ci-dessous).

**Groupe de droits globaux** (à la main uniquement) :

| Groupe | Attribut | Rôles |
|---|---|---|
| `Global - Administration` (exemple) | `deployer_global` = `true`, **aucun** attribut `perimetre` | au choix parmi `admin.pipelines`, `admin.traefik`, `coolify-links.*`, `confirmations.*`, `access.manage` |

Un groupe qui porte à la fois `perimetre` et `deployer_global` est écarté par le mapper. Un groupe sans aucun de ces attributs est ignoré.
Les droits globaux ne passent pas par les groupes périmétrés (le deployer écarte un groupe dont les rôles ne correspondent pas à sa portée).

## 7. Premier administrateur et compte de secours

1. Créer **deux** utilisateurs dans le realm (ou fédérer/importer selon la décision de `DROITS-BASCULE.md`) : votre compte et un compte de secours.
   Le compte de secours : mot de passe long conservé hors ligne, MFA si possible, **non utilisé** au quotidien ; sa connexion doit déclencher une alerte.
2. **Amorçage sans œuf-et-poule** : au premier démarrage (modèle `perimetres` ou synchronisation seule), le deployer crée les rôles puis le groupe vide
   `Deployer | Administrator`. Ajoutez-y **à la main dans Keycloak** (*Groups → `Deployer | Administrator` → Members → Add member*) votre compte et le compte de
   secours : ils reçoivent tout le catalogue dont `access.manage`, sans passer par la page Accès. Reconnectez-vous (nouveau jeton) : la page Accès apparaît et
   vous créez les groupes périmétrés. Avant cet ajout, personne n'a de droit (403), ce qui est voulu. Pour les autres personnes : `Deployer | Viewer` / `Operator`.
3. Ne jamais mettre un compte de secours dans les groupes historiques (`deployer-admins`, `deployer-viewers`) : ils n'ont plus de rôle en mode `perimetres`.
4. Vérifier qu'aucun utilisateur n'est dans *Default groups* du realm (sinon tous les nouveaux comptes reçoivent des droits).

## 8. Installer le provider Java sur tous les membres du cluster Keycloak

Voir `keycloak-extension/README.md`. En résumé, **sur chaque nœud** (serveurs `data2` et `project`, version identique, **26.8.2**) :

```bash
cd keycloak-extension
mvn package                               # target/deployer-keycloak-extension.jar (dépendances Keycloak 26.8.2 en scope provided)
# copier le jar dans /opt/keycloak/providers/ (image personnalisée ou volume), puis :
/opt/keycloak/bin/kc.sh build             # en conteneur : reconstruire l'image, puis redémarrer le nœud
```

- Redémarrer les nœuds **un par un** (cluster) ; vérifier *Server info → Providers → `protocol-mapper`* : `deployer-access-mapper` doit être listé.
- Mapper introuvable : la liste des vérifications (redéploiement, jar visible dans le conteneur, logs de démarrage, bon écran *Add mapper → By configuration*) est dans `keycloak-extension/README.md`, « Le mapper n'apparaît pas ». Le jar a été contrôlé (service déclaré, classe chargée par `ServiceLoader`).
- Un nœud sans le provider ferait échouer l'émission du jeton pour les sessions qu'il traite : installer partout **avant** d'ajouter le mapper au client.
- ⚠ **Non vérifié** : la compilation contre 26.8.2 (seule 26.5.2 était disponible hors ligne), et tout comportement à l'exécution. Voir la liste de validation du README.

## 9. Vérifier un jeton

1. Se connecter (réalm de test, instance de test du deployer) puis récupérer le jeton d'identité (par exemple via *Clients → deployer → Client scopes →
   Evaluate → Generated ID token*, qui affiche le jeton **sans** connexion réelle, pour l'utilisateur choisi).
2. Le claim attendu (contrat version 1, cf. `rust/domain/testdata/acces/claim-mapper-v1.json`) :

```json
"deployer_acces": {"version": 1, "groupes": [
  {"id": "<uuid du groupe>", "groupe": "LOSC - Opérateurs", "perimetre": "losc", "roles": ["applications.operate", "applications.read"]},
  {"id": "<uuid>", "groupe": "Global - Administration", "perimetre": null, "roles": ["access.manage"]}
]}
```

   Contrôler : `perimetre` est une chaîne (stack ou `tous`) pour un groupe périmétré, `null` pour un groupe global ; rôles triés ; **aucun** rôle d'un autre client ;
   `aud` = `deployer` ; `iss` = `<keycloak>/realms/<realm>` ; `exp` cohérent avec la durée voulue.
3. Décoder localement sans envoyer le jeton à un service tiers :

```bash
printf '%s' "$ID_TOKEN" | cut -d. -f2 | tr '_-' '/+' | base64 -d 2>/dev/null | python3 -m json.tool
```

   (ajouter du remplissage `=` si `base64` se plaint). Ne jamais coller un jeton réel dans un outil en ligne.
4. Tests à faire avec le mapper (⚠ non vérifiés) : sous-groupe sans héritage du parent ; rôle composite ignoré ; deux groupes → deux entrées ;
   retrait d'un rôle → claim recalculé au renouvellement ; attribut utilisateur `perimetre` sans effet.

## 10. Variables d'environnement du deployer

Vérifié dans le code (`rust/web/src/config.rs`, `access.rs`, `access_boot.rs`, `main.rs`) : chaque variable ci-dessous est réellement lue. Dans le dépôt cloud-infra, `src/project/deployer/stack.env`
(valeurs non secrètes, `env_file`) et `compose.yaml` (`environment:` : seules les variables listées là sont transmises au conteneur ; les secrets viennent de Coolify) font foi.

**(a) À ajouter**

| Variable | Valeur | Secret | Où |
|---|---|---|---|
| `DEPLOYER_DROITS_MODELE` | `perimetres` (absent ou `historique` = modèle actuel ; autre valeur = refus de démarrer) | non | `stack.env` au moment de la bascule (jamais avant) |
| `KEYCLOAK_DROITS_SECRET` | secret du client `deployer-droits` (§3) | **oui** | variable Coolify **et** ligne `KEYCLOAK_DROITS_SECRET: ${KEYCLOAK_DROITS_SECRET:-}` à ajouter dans `environment:` de `compose.yaml` (sinon le conteneur ne la reçoit pas), + `.env.example` |
| `KEYCLOAK_DROITS_CLIENT_ID` | `deployer-droits` (défaut ; à poser seulement si le client porte un autre nom) | non | `stack.env` |
| `DEPLOYER_DROITS_SYNC_SEULE` | `true` : exécute la synchronisation (rôles puis groupes par défaut) **sans** activer le modèle `perimetres`, pour que rôles et groupes existent avant la bascule | non | `stack.env`, seulement avec les deux suivantes |
| `KEYCLOAK_DROITS_ISSUER` | `<adresse>/realms/<realm dédié>` : **obligatoire en synchronisation seule** (jamais déduit de `OIDC_ISSUER`, qui désigne encore l'ancien realm : la synchronisation écrit et supprime des rôles dans la cible). Refusé s'il diffère de `OIDC_ISSUER` en modèle `perimetres` : le retirer à la bascule. | non | `stack.env` |
| `KEYCLOAK_ADMIN_PUBLIC_URL` | adresse publique de la **console d'administration** Keycloak, ex. `https://auth-admin.silvain.eu` (sans chemin) ; sert aux liens « Ouvrir dans Keycloak » de la page Accès (`<adresse>/admin/master/console/#/<realm de connexion>/groups/<id>`). Absente ou invalide : déduite de `OIDC_ISSUER` (l'URL publique d'authentification, souvent sans accès à la console) | non | `stack.env` + `.env.example` |
| `KEYCLOAK_DROITS_CIBLE_CLIENT_ID` | client dont les rôles sont synchronisés (défaut : `OIDC_CLIENT_ID`) | non | `stack.env` |

Sans `KEYCLOAK_DROITS_SECRET` : le deployer démarre, journalise « catalogue de rôles non synchronisé » et la page Accès (`/api/acces/*`) répond « gestion des accès non configurée » (503) ;
les rôles doivent alors être créés à la main (§5).

**(b) À modifier** (passage au realm dédié)

| Variable | Valeur |
|---|---|
| `OIDC_ISSUER` | `<adresse>/realms/<realm dédié>` (aujourd'hui `https://auth.silvain.eu/realms/Silvain.Eu`). Sert aussi à déduire l'adresse et le realm de la synchronisation. |
| `OIDC_CLIENT_ID` | `deployer` (client du realm dédié, §2) ; c'est aussi le client dont les rôles sont synchronisés |
| `OIDC_CLIENT_SECRET` | secret du client `deployer` **du nouveau realm** (variable Coolify, déjà obligatoire dans `compose.yaml`) |
| `OIDC_REDIRECT_URL` | inchangée (`https://deploy.project.silvain.eu/auth/callback`) ; à enregistrer comme *Valid redirect URI* du client |

**(c) Inutiles en modèle `perimetres`** (ne pas les supprimer avant la fin de la bascule : un retour arrière en a besoin) : `OIDC_GROUPS_CLAIM` (aujourd'hui `roles`), `DEPLOYER_VIEWER_GROUPS`,
`DEPLOYER_OPERATOR_GROUPS`, `DEPLOYER_KEYCLOAK_*_GROUPS`, `DEPLOYER_CLUSTER_<NOM>_ADMIN_GROUPS`. Les droits viennent uniquement du claim `deployer_acces` du jeton d'identité.

**(d) Inchangées** : `KEYCLOAK_BASE_URL`, `KEYCLOAK_ACCES_<REALM>_*`, `DEPLOYER_KEYCLOAK_MODE` (accès du deployer aux realms **gérés**, `KEYCLOAK-ACCES.md`, rien à voir avec la connexion des personnes),
`DEPLOYER_KEYCLOAK_REAUTH_MINUTES` / `DEPLOYER_REAUTH_MINUTES`, `DEPLOYER_STEP_UP_ACR` (défaut `2`), `DEPLOYER_STEP_UP_TTL_SECONDS` (défaut `300`), `DEPLOYER_CLUSTER_MODE`, `DEPLOYER_AUTH_DEV`
(jamais en production). Aucune variable ne fixe la durée de vie des droits : c'est l'échéance du jeton d'identité, réglée dans Keycloak.

**(e) Ordre d'activation sûr** (la connexion actuelle n'est pas touchée tant que les deux dernières étapes ne sont pas faites) :

1. Realm dédié, client `deployer`, jar de l'extension déployé (⚠ **reconstruit** : il doit connaître `deployer_universel`), mapper ajouté au client, client `deployer-droits` créé (§1 à §3, §8) : **aucun changement de variable**.
   *Option* : créer dès maintenant rôles et groupes par défaut dans le realm dédié, sans bascule : `DEPLOYER_DROITS_SYNC_SEULE=true`, `KEYCLOAK_DROITS_ISSUER`, `KEYCLOAK_DROITS_SECRET`, redéploiement ; le modèle reste `historique`. Puis ajouter votre compte à `Deployer | Administrator` (§7).
2. Dans cloud-infra : ajouter `KEYCLOAK_DROITS_SECRET` à `compose.yaml` (`environment:`) et `.env.example` ; saisir le secret dans Coolify ; redéployer sans changer le modèle (sans effet visible).
3. Valider le claim sur un vrai jeton du nouveau realm (§9) **avant** de basculer.
4. Bascule, en une seule modification : `OIDC_ISSUER`, `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET` du nouveau realm + `DEPLOYER_DROITS_MODELE=perimetres`, puis redéploiement. La synchronisation crée les rôles au démarrage ; affecter alors les rôles
   (`access.manage`, etc.) au groupe global (§7), puis se reconnecter. En attendant, les connexions n'ont aucun droit (403), ce qui est le comportement voulu.
5. Retour arrière : remettre les anciennes valeurs d'`OIDC_*` et retirer `DEPLOYER_DROITS_MODELE`, puis redéployer ; rien d'autre n'a été modifié.

⚠ En modèle `perimetres`, certaines routes et tâches sont encore refusées (voir `DROITS-INVENTAIRE.md` : step-up, plans Keycloak, redémarrage de cluster réel) : ne basculer qu'une fois validé qu'on peut s'en passer.

## 10 bis. Flux d'authentification spécifique : step-up et ré-authentification

**Réponse courte : oui, à reproduire dans le realm dédié, mais par configuration standard Keycloak. Aucun authenticator personnalisé n'est nécessaire**
(l'extension Java ne porte que le mapper). Le flux est décrit en détail dans `GUIDE-KEYCLOAK-STEP-UP.md` (arbre des flux, §4.3 ; préparation pas à
pas, §4.4 ; verrouillage de l'enrôlement, §3 ; tests, §7) : ce guide n'est pas dupliqué ici, seulement ce qu'il faut refaire dans le nouveau realm.

Ce que le deployer exige de Keycloak (code : `rust/adapters/src/oidc.rs`, `rust/web/src/config.rs`) :

| Besoin du deployer | Réglage Keycloak | Variable du deployer |
|---|---|---|
| Ré-authentification récente (`prompt=login`, `max_age=0`) avant les actions Keycloak/clusters | standard OIDC, rien à créer ; le flux Browser du client doit vraiment redemander l'identité (IdP fédéré ou mot de passe) | `DEPLOYER_KEYCLOAK_REAUTH_MINUTES` (âge maximal accepté de la connexion) |
| Step-up : second facteur OTP **ou** WebAuthn à chaque application de plan Keycloak ou redémarrage réel de cluster | flux Browser dédié au client `deployer` : sous-flux conditionnel « Level Of Authentication » 1 (connexion existante) puis sous-flux conditionnel LoA 2 (*Max Age* 0) contenant « Choix du second facteur » (OTP Form + WebAuthn Authenticator en *Alternative*, aucune branche réussissant sans facteur) | `DEPLOYER_STEP_UP_ACR` (défaut `2`), `DEPLOYER_STEP_UP_TTL_SECONDS` (défaut 300) |
| Requête d'autorisation protégée | **PAR** disponible : le deployer pousse la demande (`claims` avec `acr` essentiel) sur le `pushed_authorization_request_endpoint` de la découverte (HTTPS) | — |
| Vérification du retour | le jeton d'identité doit porter `acr` = la valeur demandée, même sujet, état/nonce/PKCE neufs | — |
| Aucun enrôlement libre-service du facteur | actions requises *Configure OTP*, *WebAuthn Register*(-Passwordless), *Recovery Authentication Codes* désactivées ; enrôlement par fenêtre administrateur ; événements activés | — |

Étapes dans le nouveau realm (à faire **après** le client `deployer`, §2, et avant d'ouvrir les actions sensibles) :

1. Authentication → Flows : dupliquer le flux Browser du realm (ou en construire un équivalent) sous un nom à vous, par exemple `deployer-step-up`, puis suivre
   `GUIDE-KEYCLOAK-STEP-UP.md` §4.4 (étapes 2 à 8) ; conserver à l'identique toute exécution de restriction de clients existante (ici l'exécution
   `restrict-client-auth-authenticator` de l'ancien realm est **spécifique à celui-ci** : décider si le nouveau realm la reprend, ce qui exige son fournisseur installé).
2. *Mapping ACR → LoA* : ⚠ non vérifié. Les conditions « Level Of Authentication » portent un niveau (1, 2) ; le client doit faire correspondre la valeur demandée
   (`DEPLOYER_STEP_UP_ACR`, `2` par défaut) à ce niveau (*Advanced → ACR to LoA Mapping* du client ou du realm). Relever l'`acr` d'un vrai jeton (§9) avant d'aller plus loin.
3. Clients → `deployer` → *Advanced → Authentication flow overrides → Browser Flow* = `deployer-step-up` (jamais le flux du realm partagé).
4. Activer PAR : le point d'accès doit apparaître dans `<keycloak>/realms/<realm>/.well-known/openid-configuration` (`pushed_authorization_request_endpoint`) ; ne **pas** le rendre
   obligatoire pour le client tant que la connexion normale n'a pas été testée sans PAR (la connexion ordinaire du deployer n'utilise pas PAR).
5. Verrouiller l'enrôlement (`GUIDE-KEYCLOAK-STEP-UP.md` §3), puis enrôler le premier administrateur et le compte de secours par la fenêtre administrateur.
6. Tests (`GUIDE-KEYCLOAK-STEP-UP.md` §7) : facteur redemandé à chaque action malgré le SSO, aucun facteur = refus sans écran d'enrôlement, `kc_action` refusé, autre identité refusée.

⚠ Limite actuelle du code : en modèle `perimetres`, les routes `/api/step-up*` et les tâches à validation renforcée (`keycloak-application`, `cluster-redemarrage` réel) sont
**refusées** (`non_classee`) ; l'intention step-up compare encore les **groupes** de la session, qui n'existent plus dans ce modèle. Elles ne seront rouvertes qu'après
adaptation (comparer l'instantané des droits plutôt que les groupes) et revue : tant que ce n'est pas fait, on ne peut ni appliquer un plan Keycloak ni redémarrer un cluster
avec le nouveau modèle ; le flux ci-dessus n'est donc à valider qu'en préparation.

### Arbre du flux Keycloak à créer (Authentication → Flows)

Légende : `[Required]`, `[Alternative]`, `[Conditional]`, `[Disabled]` = exigence choisie dans la colonne *Requirement* de la console ; `(+)` = bouton *Add step* / *Add condition* / *Add sub-flow* ;
`⚙` = engrenage de configuration. Les libellés sont ceux du guide step-up validé sur le pilote (26.8.2) ; **« ? »** = supposé, à contrôler dans la console.

```text
deployer-step-up                                   [Flow, type « Basic flow » ; créé par Action → Duplicate du flux Browser du realm]
|
+-- Niveau 1                                        [Conditional]   (+ Add sub-flow, type Basic flow)
|   |
|   +-- Condition - Level Of Authentication         [Required]      (+ Add condition)
|   |      ⚙ Alias : deployer-loa1        (obligatoire, unique dans le realm)
|   |      ⚙ Level of authentication : 1
|   |      ⚙ Max age : durée SSO retenue en secondes (ex. 36000) — « 0 » interdirait le SSO
|   |
|   +-- Login                                       [Required]      (sous-flux : le sous-flux « forms » de votre flux Browser d'origine)
|          +-- Cookie                               [Alternative]   (+ Add step → « Cookie »)
|          +-- Identity Provider Redirector         [Alternative]   (seulement si un IdP externe est fédéré dans ce realm ; ⚙ alias + IdP par défaut ?)
|          +-- Formulaire de connexion              [Alternative]   (sous-flux « forms » d'origine : Username Password Form [Required], …)
|          +-- Kerberos / X509                      [Disabled]      (laisser comme dans le flux d'origine)
|
+-- Restrict user authentication on clients         [Required]      (provider spécifique de l'ancien realm : à ne garder QUE si installé ici ; sinon supprimer cette ligne)
|
+-- Niveau 2                                        [Conditional]   (+ Add sub-flow, type Basic flow)
    |
    +-- Condition - Level Of Authentication         [Required]
    |      ⚙ Alias : deployer-loa2
    |      ⚙ Level of authentication : 2
    |      ⚙ Max age : 0      (le facteur est redemandé à chaque demande de niveau 2, même avec le SSO actif)
    |
    +-- Choix du second facteur                     [Required]      (sous-flux Basic flow)
           +-- OTP Form                             [Alternative]   (+ Add step → « OTP Form »)
           +-- WebAuthn Authenticator               [Alternative]   (+ Add step → « WebAuthn Authenticator »)
           +-- Deny access                          [Alternative]   (+ Add step → « Deny access » ; dernier : refus explicite si aucun facteur n'est configuré ; ⚙ message d'erreur ?)
```

Règles à respecter (le détail est dans `GUIDE-KEYCLOAK-STEP-UP.md` §4.2 à §4.4) :

- Ne jamais mélanger `Required` et `Alternative` au même niveau (les alternatives seraient ignorées) : d'où les deux sous-flux `Login` et `Choix du second facteur`.
- Ne **pas** ajouter de branche qui réussisse sans facteur, ni de code de récupération comme troisième alternative. Pas de « Condition - user configured » dans cet arbre.
- `OTP Form` n'exige pas d'action *Configure OTP* ici : l'enrôlement reste verrouillé (ci-dessous) ; sans facteur, `Deny access` refuse.

**Enrôlement verrouillé** (Authentication → Required actions ; `GUIDE-KEYCLOAK-STEP-UP.md` §3) :

```text
Required actions                         Enabled   Set as default action
+-- Configure OTP                        Off       Off      (activée seulement pendant la fenêtre d'enrôlement administrateur)
+-- WebAuthn Register                    Off       Off      (idem)
+-- WebAuthn Register Passwordless       Off       Off
+-- Recovery Authentication Codes        Off       Off
Realm settings → Events → Config : activer UPDATE_TOTP, REMOVE_TOTP, UPDATE_CREDENTIAL, REMOVE_CREDENTIAL, CUSTOM_REQUIRED_ACTION ?
Rôle par défaut du realm : retirer `manage-account` (console de compte) pour les comptes ordinaires ?
```

**Liaisons** (où le flux est utilisé, et la correspondance acr → niveau) :

```text
Clients → deployer → Advanced
+-- Authentication flow overrides
|     +-- Browser Flow : deployer-step-up            (jamais « Bind flow → Browser flow » au niveau du realm : les autres clients ne doivent pas changer)
+-- Advanced settings
|     +-- ACR to LoA Mapping : clé « 2 » → valeur 2   (? ; le client demande acr « 2 » = DEPLOYER_STEP_UP_ACR ; ajouter « 1 » → 1 si l'acr 1 est lu)
|     +-- Proof Key for Code Exchange Code Challenge Method : S256
|     +-- Pushed authorization request required : Off   (PAR reste disponible ; le rendre obligatoire seulement après test de la connexion ordinaire)
Realm settings → General → ACR to LoA Mapping   (? alternative au réglage du client : mêmes clés/valeurs)
Découverte : <keycloak>/realms/<realm>/.well-known/openid-configuration doit exposer `pushed_authorization_request_endpoint` (HTTPS)
```

Vérification : une connexion normale donne `acr` = `1` ; une demande de step-up (PAR avec `acr` essentiel `2`) force le sous-flux `Niveau 2` et le jeton retourné doit porter `acr` = `2`
exactement (sinon le deployer refuse). Test sans facteur : refus par `Deny access`, aucun écran d'enrôlement, aucun facteur créé.

### Schéma des échanges (second plan : à lire après l'arbre ; d'après `routes.rs`, `oidc.rs`, `auth.rs` ; non exécuté sur un vrai Keycloak)

```text
A. CONNEXION INITIALE (niveau 1) ----------------------------------------------------------------------------
Navigateur            Deployer (web)                          Keycloak (realm dédié, flux Browser du client)
    | GET /auth/login      |                                          |
    |--------------------->| état, nonce, PKCE S256 (verifier gardé)  |
    |<-- 302 autorisation -|  scope "openid profile email"            |
    |------------------------------------------ GET auth -------------->  flux : LoA 1 (cookie / IdP / ...) [+ Restrict]
    |<----------------------------------- 302 /auth/callback?code&state -
    |--------------------->| POST token (code + code_verifier) ------>|
    |                      |<-- id_token (+ refresh_token) -----------|
    |                      | vérifie : signature JWKS, iss, aud=client, exp, nonce
    |                      | lit le claim `deployer_acces` (mapper)  → AccessGrants valables jusqu'à `exp`
    |<-- cookie de session-|  (session en mémoire ; aucun droit hors du jeton)

B. RENOUVELLEMENT DES DROITS (sans action de l'utilisateur) --------------------------------------------------
    requête API ──> droits expirés (`exp` passé) ? ── non ─> continue
                                  └ oui ─> POST token (refresh_token) ─> Keycloak
                                           ├ nouveau id_token : mêmes vérifications, nouveau claim ─> droits remplacés
                                           ├ refus (session SSO finie, droits retirés) ─> 401, session terminée
                                           └ Keycloak injoignable ─> 503 `keycloak_indisponible` (jamais de droits prolongés)

C. STEP-UP : application d'un plan Keycloak / redémarrage réel de cluster (niveau 2) -------------------------
Navigateur            Deployer (web)                          Keycloak
    | POST /api/step-up    |  (pipeline + params, en-tête anti-CSRF)  |
    |--------------------->| 1. contrôle droits + instantané (plan, membres) de l'action
    |                      | 2. POST PAR (client_id, redirect, PKCE, nouvel état/nonce,
    |                      |    claims={"id_token":{"acr":{"essential":true,"values":["2"]}}}) ->|
    |                      |<-- request_uri, expires_in --------------|   (HTTPS obligatoire ; le navigateur ne peut pas
    |                      | 3. intention gardée en mémoire :          |    modifier le niveau demandé)
    |                      |    (session, action, instantané, TTL = DEPLOYER_STEP_UP_TTL_SECONDS, défaut 300 s,
    |                      |     usage unique)
    |<-- {id, url} --------|
    |------------------------------------------ GET auth?request_uri ->  flux Browser dédié
    |                                                                    ├ Niveau 1 : LoA 1 déjà prouvé (SSO) ─ ok
    |                                                                    ├ Restrict … (si repris)
    |                                                                    └ Niveau 2 : LoA 2, Max Age 0
    |                                                                         └ Choix du 2ᵉ facteur : OTP | WebAuthn
    |                                                                            (toujours redemandé malgré le SSO)
    |<----------------------------------- 302 /auth/callback?code&state -
    |--------------------->| POST token (code + verifier de l'intention) ->|
    |                      |<-- id_token --------------------------------|
    |                      | vérifie : signature, iss, aud, exp, nonce, **acr == "2" exactement**,
    |                      |           même sujet que la session (sinon refus), intention connue et non expirée
    |<-- 302 /step-up?intention=<id> (ou ?erreur=refuse) -
    | POST /api/tasks {pipeline, params, step_up:<id>} + confirmation saisie (mot, empreinte)
    |--------------------->| 4. consomme l'intention (usage unique), compare action + instantané recalculé
    |                      |    (changement → 409 action_modifiee), droits courants, ré-authentification récente
    |<-- 202 tâche --------|

D. CAS D'ÉCHEC (tous = aucune action, aucune autorisation accordée) ------------------------------------------
    PAR indisponible / non HTTPS / réponse invalide ..... 502 `step_up_indisponible`, pas d'intention créée
    Facteur absent, annulé, échec, flux mal configuré ... retour sans code ou `acr` ≠ attendu -> `?erreur=refuse`, intention rejetée
    Autre utilisateur au retour ......................... refus (sujet ≠ sujet de la session)
    Intention expirée, déjà utilisée, inconnue .......... 403 `step_up_invalide`
    Paramètres ou instantané modifiés ................... 409 `action_modifiee`, recommencer
    Keycloak injoignable pendant l'échange .............. refus, journal (sans jeton) ; l'API refuse sans intention valide
    Redémarrage du deployer ............................. sessions et intentions en mémoire perdues (une seule instance)

Ré-authentification simple (actions Keycloak non critiques, `DEPLOYER_KEYCLOAK_REAUTH_MINUTES`) : même schéma que A avec
`prompt=login` et `max_age=0` (connexion forcée, pas de second facteur) ; le deployer relit alors l'âge de la connexion.
```

Lecture : A fixe les droits (claim `deployer_acces`) ; B les rafraîchit sans interaction ; C ne **change pas** les droits (il prouve seulement un second
facteur frais pour une action précise) ; D rappelle que tout échec refuse l'action. ⚠ En modèle `perimetres`, C est aujourd'hui refusé côté code (voir la limite ci-dessus).

## 11. Checklist de validation avant la bascule

- [ ] Realm `<realm>` créé, hors `master` ; durée des jetons décidée et appliquée.
- [ ] Client `deployer` : redirect URI exacte, PKCE S256, secret dans Coolify, scopes standard, mapper `deployer_acces` (ID token seulement).
- [ ] Provider installé et listé sur **tous** les nœuds, même version 26.8.2 ; jeton de test conforme au §9.
- [ ] Rôles du client = catalogue exact (créés par la synchronisation, ou saisis à l'identique) ; marqueur `deployer.catalogue.v1` présent.
- [ ] Groupes Lecteur/Opérateur par stack, groupe global, groupe `tous` pour l'administrateur ; rôles affectés aux groupes, aucun à l'utilisateur ; aucun *Default group*.
- [ ] Deux comptes d'administration (dont secours) ; correspondance des `sub` validée (`DROITS-BASCULE.md`).
- [ ] Client `deployer-droits` : `kc-admin-api` en Default, rôles minimaux, secret en Coolify (quand l'adaptateur existe).
- [ ] Instance de test en `perimetres` : connexion/déconnexion, refus hors périmètre, utilisateur sans groupe = aucun droit, expiration, arrêt de Keycloak = `503 keycloak_indisponible`.
- [ ] Flux de step-up (§10 bis) créé, lié au client `deployer`, PAR disponible, `acr` vérifié sur un vrai jeton, enrôlement verrouillé ; routes step-up rouvertes côté code.
- [ ] Toutes les routes classées (`DROITS-INVENTAIRE.md`) ; sauvegarde et politique de l'historique décidées ; plan de retour arrière lu.
