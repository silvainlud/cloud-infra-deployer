# Étude : gestion des clients Keycloak par le deployer

Statut : **étude validée ; étapes 1 et 2 implémentées (lecture seule, classification, liaison), voir « État d'avancement » en fin de document.** Date : 26/12/2026. Source de la demande : message de Ludwig du 26/12.
Les points marqués **(à vérifier)** sont des comportements de Keycloak 26.8 que je n'ai pas pu tester ici : ils sont à valider sur un realm de test
avant l'étape correspondante (voir « Découpage »).

## 1. Besoin et contraintes (reprises telles que données)

1. Gérer les clients OIDC (client id, secret, URL, rôles, mappers) de **plusieurs realms**.
2. **Séparer** ce que le deployer gère de ce qui existe déjà, et **exclure/protéger** les clients nécessaires au fonctionnement de Keycloak.
3. **Aucune synchronisation déclenchée depuis le dépôt** (trop sensible) : la pipeline ne se lance que **depuis le réseau privé (tailnet) et par l'interface**.
   Jamais par GitHub Actions, jamais par webhook.
4. Interface : clients **rangés par realm** et **liés aux ressources** ; vue des clients **non liés** (lier / supprimer) ; vue des clients **système en lecture seule absolue**.
5. Fichier de configuration **simple, normé, générique** : on peut ne déclarer qu'un mapper de rôles sans écrire le mapper entier, mais on peut aussi tout écrire.
6. Fonctionnalité **très protégée** : rôles, confirmation, audit, secrets jamais affichés ni journalisés, stockage des secrets, Coolify.
7. Documenter les **clients d'accès** du deployer à Keycloak, avec **le moins de privilèges possible** (rôles `realm-management` précis, par realm).

## 2. État des lieux (lu dans les deux dépôts)

- Aujourd'hui, chaque stack documente son client à la main dans `src/<serveur>/<stack>/KEYCLOAK-CLIENT.md` (`dozzle`, `deployer`, `bield`, plus hub, riftbound…) : « rien de ceci n'est dans le dépôt, ni le secret ».
  Les secrets vivent dans des variables Coolify (`OIDC_CLIENT_SECRET`, `DOZZLE_AUTH_OIDC_CLIENT_SECRET`, `BIELD_OIDC_CLIENT_SECRET`…).
- Realms rencontrés : `Silvain.Eu` (principal) et `headScale.silvain.eu` (Bield) et `riftbound` (API, MCP, front, batch Riftbound) ; **décidé le 26/12** : les **trois** realms sont couverts, un client d'accès chacun, Bield reste dans `headScale.silvain.eu` ; `master` existe forcément. Keycloak : `quay.io/keycloak/keycloak:26.8.2`, deux nœuds (data2, project), `auth.silvain.eu`.
- Trois formes de configuration à couvrir, vues dans ces fichiers : client confidentiel standard flow + PKCE, **mapper Group Membership** (`groups`, deployer),
  **mapper User Realm Role** (`roles`, Bield), **mapper Client Roles + User Attribute agrégé** (Dozzle), plus des **rôles de client** (Dozzle : `viewer`, `download`, `actions`, `shell`, `notifications`, `all`).
- `commun/keycloak/provider/` contient `keycloak-restrict-client-auth.jar` : un provider qui restreint l'authentification des clients. Je ne l'ai pas lu : **à vérifier** s'il permet de limiter les clients d'accès du deployer à l'IP tailnet de `project` (voir §9).
- Le deployer sait déjà : tâches (`POST /api/tasks`, une pipeline par action, audience interface / GitHub), rôles viewer/operator par groupes Keycloak, SQLite avec audit des runs (rétention 90 j), lecture de variables Coolify (`read:sensitive`) et écriture de variables Coolify (`TAG_VERSION_*`), pull requests (Confirmations/Conformité), deux écoutes séparées (8080 interface derrière le VPN, 8081 exposée à GitHub).
- Conséquence importante : **le plus sûr pour la contrainte 3 est architectural** — la pipeline Keycloak n'est enregistrée que sur le routeur de l'interface (8080) et n'existe pas du tout dans celui de l'écoute GitHub (8081).

## 3. Options étudiées

### 3.1 Moteur d'application

*Validé par Ludwig le 26/12.*

| Option | Principe | Pour | Contre |
|---|---|---|---|
| **A. Admin REST API directe, réconciliation dans le deployer** (recommandée) | le deployer lit l'état, calcule un plan, l'applique champ par champ | cohérent avec l'architecture (ports/adapters, tâches, audit) ; droits minimaux (`manage-clients` seul) ; on contrôle précisément ce qui est touché | un adaptateur Keycloak à écrire et à tester |
| B. Realm import / `partialImport` | pousser un JSON de realm | simple | écrase des objets entiers, exige `manage-realm`, aucune notion de « possédé » : rejeté |
| C. keycloak-config-cli / Terraform | outil externe, état externe | éprouvé | droits larges, état à part, pensé pour être lancé depuis CI/dépôt (contraire à la contrainte 3) : rejeté |

### 3.2 Comment reconnaître un client « géré »

| Option | Principe | Verdict |
|---|---|---|
| Préfixe de nom (`dp-…`) | convention sur le client id | rejeté : `dozzle`, `bield`, `deployer` existent déjà sans préfixe |
| Registre SQLite seul | le deployer se souvient | fragile : perdu avec la base, invisible dans Keycloak |
| Attribut + registre, les deux d'accord | double clé | **écarté (décision du 2026-12-26)** : deux sources de vérité à réconcilier, pour un gain limité (voir les compensations ci-dessous) |
| **Attribut Keycloak seul** (**retenue**) | `deployer.managed=true` + `deployer.id=<id logique>` sur le client ; Keycloak est l'unique source de vérité de la propriété | visible dans Keycloak, survit à la perte de la base du deployer ; faiblesse : n'importe qui avec `manage-clients` peut poser l'attribut (compensations ci-dessous) |
| Realm dédié aux clients gérés | tout ce qui est géré dans un realm | rejeté : les clients doivent vivre dans les realms des utilisateurs |

### 3.3 Où vit la configuration

*Validé par Ludwig le 26/12.*

| Option | Pour | Contre |
|---|---|---|
| **Un fichier `keycloak.yaml` par stack** (`src/<serveur>/<stack>/keycloak.yaml`) + un fichier central de garde-fous (recommandée) | le client est à côté de la stack qui le consomme, lié par le `.coolify.yaml` ; remplace `KEYCLOAK-CLIENT.md`, qui a vocation à **disparaître** (`keycloak.yaml` est la seule source de vérité ; ils sont supprimés stack par stack une fois le `keycloak.yaml` complet (rôles et mappers compris) et les liens des README corrigés ; pas de génération de documentation à partir du yaml) | plusieurs fichiers à valider (un schéma JSON et une commande `valider-keycloak` suffisent) |
| Un fichier unique | tout au même endroit | gros fichier, conflits, éloigné de la stack |

Le **fichier central** `src/project/deployer/config/keycloak.yaml` ne déclare pas de clients : il liste les realms couverts, l'URL de Keycloak, les clients d'accès (noms, jamais de secret), des protections **supplémentaires** et les seuils de validation supplémentaire (§5.3).
Les protections intégrées au code ne peuvent pas être retirées par un fichier.

**Rôle du fichier central.** Il fixe le cadre dans lequel le deployer a le droit d'agir : realms couverts, URL de Keycloak, noms des clients d'accès (sans secret), protections supplémentaires, seuils de validation supplémentaire, exceptions explicites et clients critiques. Il est séparé des `keycloak.yaml` de stack pour qu'une déclaration de client ne puisse pas s'autoriser elle-même un realm, un seuil ou une exception. Ses modifications ne s'appliquent qu'après un plan relu et confirmé dans l'interface.

### 3.4 Où est le secret d'un client

*Validé par Ludwig le 26/12.*

| Option | Verdict |
|---|---|
| **Keycloak génère le secret ; le deployer le recopie dans la variable Coolify de la stack, sans jamais le conserver** (recommandée) | une seule source de vérité (Keycloak), le secret n'existe qu'en transit en mémoire, la base SQLite sauvegardée (Databasus/Zerobyte) n'en contient aucun |
| Secret choisi dans le dépôt ou l'interface | rejeté : secret en clair dans un fichier ou saisi par un humain |
| Secret chiffré dans SQLite | rejeté : on ajoute une clé de chiffrement à protéger et une copie à sauvegarder |
| Coffre externe (Vault…) | hors périmètre ; réexaminable plus tard |

## 4. Recommandation (résumé)

*Décidé : §3.1 (moteur A), §3.2 (attribut Keycloak seul), §3.3 (un `keycloak.yaml` par stack + fichier central), §3.4 (Keycloak génère le secret, recopié dans Coolify sans être conservé).*

1. **Moteur A** : le deployer pilote l'Admin REST API de chaque realm avec **un client d'accès par realm**, dans ce realm (jamais de compte `master`), limité à `view-clients` en lecture et `manage-clients` en écriture (§9).
2. **Trois classes de clients** : *système* (protégés, lecture seule absolue), *gérés* (attribut Keycloak `deployer.managed`, déclarés dans un `keycloak.yaml`), *non liés* (existent dans Keycloak, hors des deux autres) ; les non liés peuvent être **liés** (observation seule), **adoptés** (devenir gérés) ou **supprimés**.
3. **Aucun déclenchement par le dépôt** : pipelines enregistrées uniquement côté interface, mode d'écriture désactivé par défaut (variable d'environnement), plan relu et confirmé dans l'interface, empreinte du plan vérifiée.
4. **Config déclarative minimale** avec profils (préréglages) et mappers abrégés, plus une échappatoire « représentation complète » filtrée.
5. **Secrets** : Keycloak → mémoire → variable Coolify, jamais affichés, jamais journalisés, jamais persistés ; état « synchronisé / divergent / absent » calculé par comparaison en mémoire.
6. **Trois niveaux de rôle** dans le deployer (lecteur, opérateur Keycloak, administrateur Keycloak), confirmation par saisie, ré-authentification récente pour les actions destructrices, audit append-only distinct des runs.

## 5. Modèle de classification (cœur de la protection)

### 5.1 Classes

| Classe | Définition | Écriture ? |
|---|---|---|
| `systeme` | voir §5.2 | **jamais** : aucune route, aucun bouton, aucune méthode du port ne l'accepte |
| `gere` | attribut `deployer.managed=true` + `deployer.id=<id logique>` présents, **et** realm + `id` logique concordant avec un client déclaré dans un `keycloak.yaml` du clone lu, `id` unique | oui, uniquement les champs déclarés |
| `non_lie` | ni système ni géré | pas de modification ; actions : lier, adopter, supprimer |
| `a_examiner` | attribut `deployer.managed` présent mais client **absent de tout** `keycloak.yaml`, ou `deployer.id` **en double** (ou manquant / déclaré dans un autre realm) | **aucune** écriture jusqu'à résolution manuelle (déclarer le client, ou corriger / retirer l'attribut dans Keycloak) |

**Règle absolue : `systeme` gagne toujours, même si le client porte l'attribut `deployer.managed`.** L'ordre d'évaluation est fixe : système, puis attribut, puis déclaration.

La classification est une **fonction pure du domaine** (`classify(client, declarations, protections) -> Classe`) évaluée à chaque lecture **et de nouveau juste avant chaque écriture** (relecture du client vivant : parade au TOCTOU).
**Retenue : attribut Keycloak seul.** Compensations de sa faiblesse (n'importe quel détenteur de `manage-clients` peut le poser) :
- la classe `systeme` est évaluée **avant** l'attribut : poser `deployer.managed` sur un client intégré ou sur un client d'accès ne l'ouvre jamais à l'écriture ;
- l'attribut seul ne suffit pas : le client doit aussi être **déclaré** dans un `keycloak.yaml` (relu depuis le clone, pipeline interface uniquement) et le plan ne touche que les champs déclarés ;
- l'attribut n'est posé que par le deployer, par l'action « adopter », **réservée à l'administrateur Keycloak** et confirmée ; tout attribut apparu hors audit du deployer est signalé par l'inventaire (et visible dans les Admin Events Keycloak) ;
- première écriture sur un client portant la marque **sans historique dans l'audit du deployer** : plan et confirmation renforcée obligatoires, rien d'automatique ;
- `kc_clients` (§7) est un **cache d'affichage et de liens**, jamais utilisé pour autoriser une écriture : perdre la base ne perd aucune propriété.

Le port d'écriture ne prend qu'un type `ClientGere` (constructeur privé, créé uniquement par `classify`) : on ne peut pas écrire sur autre chose, le compilateur l'interdit.

### 5.1 bis Règle absolue : les rôles de realm et des clients intégrés ne sont jamais gérés

Le deployer **ne crée, ne modifie, ne supprime et n'affecte jamais** un rôle de **realm** ni un rôle d'un **client intégré** de Keycloak (`realm-management`, `broker`, `account`, `account-console`, `admin-cli`, `security-admin-console`). Il ne lit ni n'écrit non plus les rôles des **comptes de service** (une section `roles_compte_service` éventuelle est ignorée, avec un avertissement non bloquant) : l'attribution de droits (rôles de realm, `realm-management`, rôles de client affectés à un compte de service) reste **manuelle**, dans Keycloak. Un agrégat (`agrege`) vers un rôle de realm ou d'un autre client est **documentaire** : présent dans le fichier, capté, jamais comparé ni écrit (seuls les agrégats vers un autre rôle du **même** client sont synchronisés). `souhaite()` ne porte aucun rôle pour un client intégré, et le port d'écriture n'accepte que des `ClientGere` et des noms de rôles de ce client. Les droits de `deployer-acces` (`view-clients`, `manage-clients`…) sont hors périmètre du deployer (§9).

### 5.2 Ce qui est « système » (liste d'ensemble, non retirable)

1. **Clients intégrés de chaque realm** : `account`, `account-console`, `admin-cli`, `broker`, `realm-management`, `security-admin-console`, ainsi que tout client dont l'identifiant finit par `-realm` (clients de realm du `master`) et tout client `bearerOnly` natif.
2. **Clients d'accès du deployer** (ceux de §9) et **le client OIDC de l'interface** (`deployer`) : le deployer ne doit jamais pouvoir se couper l'accès ni élargir ses droits.
3. **Tout client du realm `master`** (le deployer ne couvre pas `master`, il le liste au mieux en lecture, ou pas du tout).
4. **Protections ajoutées par le fichier central** (liste de `client_id` ou motifs, ex. `systeme: [authentik-*, …]`), qui ne font que **s'ajouter** à 1 à 3.
5. **Ceux qui portent un attribut `deployer.systeme=true`** (marquage manuel dans Keycloak, optionnel).
6. Les clients dont un **service account** porte un rôle `realm-management` (ils peuvent administrer Keycloak : calculés à la lecture, **(à vérifier)** qu'une lecture avec `view-clients` seul suffit à le voir ; sinon, s'en tenir aux listes 1 à 5).

7. **Tout client dont une URL pointe vers Keycloak lui-même** (26/12/2026) : redirections, `rootUrl`, `baseUrl`, `adminUrl` ou URI de retour après déconnexion dont **l'hôte** est exactement celui de `KEYCLOAK_BASE_URL` (comparaison après analyse de l'URL, schémas `http` et `https`, casse et point final ignorés, port ignoré ; ni « contient », ni sous-domaine : `auth.silvain.eu.evil.com` et `sub.auth.silvain.eu` ne correspondent pas ; une URL relative ou d'un autre schéma non plus). Motif affiché : « redirige vers Keycloak lui-même ». Même priorité que les autres règles système : elle gagne sur `deployer.managed` et sur une déclaration, donc plan « refusé », écriture, adoption et suppression refusées, client non liable. L'adresse est un **paramètre** de la classification (le domaine ne lit pas l'environnement) ; sans `KEYCLOAK_BASE_URL`, la règle est inactive et l'inventaire le signale.

Les listes 1 et 2 sont **dans le code** (constantes + tests) ; le fichier de configuration n'en retire rien. Une raison est affichée pour chaque client système (« intégré », « accès du deployer », « fichier central »).

### 5.3 Seuils de validation supplémentaire et garde-fous globaux

- **Pas de plafond bloquant** (décision du 26/12) : un seuil dépassé ne refuse pas l'exécution, il exige une **validation supplémentaire explicite de l'utilisateur** : second écran de confirmation avec la liste récapitulative des changements, saisie d'un mot de confirmation et ré-authentification récente (§8.2). Seuils par défaut : plus de 10 clients modifiés, ou plus d'1 suppression, dans une exécution. Le seuil se règle dans le fichier central ; il ne peut qu'ajouter des validations, jamais en retirer ; le plan affiche explicitement quel seuil est dépassé et pourquoi.
- **Aucune URL obligatoire (27/12/2026)** : `urls` (et `urls.racine`) sont facultatifs quel que soit le profil : un client machine à machine (profil `service`, client_credentials) n'en a typiquement aucune. Seule une URL relative (`/cb`) exige une `racine` pour être résolue. La reprise d'un client Keycloak sans URL ne produit pas de bloc `urls` ; l'absence d'URL ne rend jamais un client suspect (la règle « redirige vers Keycloak » ne s'applique qu'à une URL présente) ; un client sans URL ne reçoit aucune liste vide qui écraserait l'existant ; l'interface l'affiche comme « Machine à machine » sans le présenter comme un défaut. Vérifié sur les 16 `keycloak.yaml` du dépôt.
- **Origines et URI valides (27/12/2026)** : Keycloak refuse un `webOrigins` invalide (400 « A web origin is not a valid URI »), même renvoyé tel que stocké. La validation du `keycloak.yaml` refuse en amont `urls.origines` / `representation.webOrigins` qui ne sont pas `+`, `*` ou `schéma://hôte[:port]` (sans chemin, slash final, espace, joker ni valeur vide), et des `redirections` / `deconnexion` avec espace ou joker ailleurs qu'en fin. La reprise et la resynchronisation ne reprennent que des origines valides (les autres sont signalées « non reprises »), et l'écriture (adoption, mise à jour) ne renvoie jamais une origine invalide lue de Keycloak.
- **Adoption = fusion minimale** (27/12/2026) : le PUT ne change que les attributs `deployer.managed` et `deployer.id` de la représentation relue (le reste est renvoyé tel que lu, `secret` et `registrationAccessToken` retirés) ; l'alignement des champs voulus relève de la mise à jour qui suit dans le plan. Un refus de l'Admin API (400/405/415/422) remonte le motif donné par Keycloak (`errorMessage`, `error`, `error_description`, nettoyé et tronqué, jamais le corps brut) et, pour l'adoption, l'appel `PUT /admin/realms/<realm>/clients/<uuid>`. Si le 400 persiste : regarder les Admin Events du realm (option « Include representation ») et les *client policies* / profils de clients du realm.

- Un client « critique » (`confirmation_forte: true` dans le fichier central, ou tout client dont l'adoption touche `redirectUris`) exige la double confirmation (§8.2).
- Interdits par politique, refusés au **plan** (pas seulement à l'application) : redirect URI avec `*` hors dernier segment de chemin, `webOrigins: ["*"]`, `implicitFlowEnabled`, `directAccessGrantsEnabled` (sauf `autorise: [direct_access]` explicite dans le fichier central), client public sans PKCE S256, `serviceAccountsEnabled` avec rôles `realm-management`, `fullScopeAllowed: true` sur un client confidentiel qui expose des rôles (décision à confirmer), redirections `http://` hors localhost.

## 6. Fichier de configuration

### 6.1 Principes

- **Déclaratif, additif, normé** : un `keycloak.yaml` (schéma JSON, `version: 1`, champs inconnus **refusés**, comme `ressources.yaml`).
- **Le deployer ne gère que ce qui est déclaré** : à l'application, il fusionne les champs déclarés dans la représentation vivante ; les champs non déclarés ne sont jamais écrasés (pas de « tout remplacer »).
- **Trois niveaux de précision**, du plus court au plus complet :
  1. **profil** (préréglage qui se déplie en réglages sûrs) ;
  2. **blocs abrégés** (`roles`, `mappers` en forme courte) ;
  3. **`representation`** : fragment brut de `ClientRepresentation` / `ProtocolMapperRepresentation`, fusionné après les deux niveaux précédents, filtré par une liste de champs autorisés (§6.4).
- **Aucun secret** dans ce fichier. Un identifiant logique stable (`id`) relie client Keycloak, fichier et ressource.

### 6.2 Schéma

```yaml
version: 1
# src/project/deployer/keycloak.yaml, src/data2/dozzle/keycloak.yaml, etc. (un fichier par stack ; plusieurs clients possibles)
clients:
  - id: dozzle                    # identifiant logique, stable, unique dans tout le dépôt (valeur de l'attribut `deployer.id`)
    realm: Silvain.Eu             # doit figurer dans le fichier central (realms couverts)
    client_id: dozzle             # clientId Keycloak
    nom: Dozzle                   # name affiché (optionnel)
    profil: web-confidentiel      # web-confidentiel | spa-public-pkce | service | bearer
    urls:
      racine: https://dozzle.silvain.eu
      redirections: [/api/auth/callback]   # chemin relatif : résolu contre racine
      deconnexion:  ["{racine}/login"]     # placeholder {racine} équivalent à /login ; entre guillemets obligatoires en YAML
      # origines : défaut = origine de racine (schéma + hôte + port, sans chemin)
      # hotes_supplementaires: [autre.silvain.eu]   # seulement si une URL absolue sort de l'hôte de racine
    injection:                    # variables Coolify alimentées (détail §6.6) ; liste de cibles
      - ressource: data2/dozzle   # stack du catalogue / clé de ressources.yaml ; tout le reste vient du .coolify.yaml
        variables:                # nom de variable → information ; listée = écrite
          DOZZLE_AUTH_OIDC_CLIENT_SECRET: secret
    rotation: manuelle            # manuelle (défaut) ; pas de rotation automatique
    roles:                        # rôles de CLIENT
      client: [viewer, download, actions, shell, notifications, all]
      supprimer_orphelins: false  # défaut : ne supprime jamais un rôle non déclaré
    mappers:                      # forme abrégée
      - roles-client: { claim: "resource_access.${client_id}.roles", id_token: true }
      - attribut: { nom: dozzle_filters, claim: dozzle_filters, multivalue: true, agreger: true, id_token: true }
  - id: bield
    realm: headScale.silvain.eu
    client_id: bield
    profil: web-confidentiel
    urls: { racine: https://bield.silvain.eu, redirection: /auth/oidc/callback }   # forme courte, une seule redirection
    injection:
      - ressource: project/bield
        variables: { BIELD_OIDC_CLIENT_SECRET: secret }
    mappers:
      - roles-realm: { claim: roles, multivalue: true, id_token: true }   # « juste un mapper de rôles », rien d'autre
    prerequis:                    # vérifié en lecture seule, jamais créé par le deployer
      roles_realm: [bield-admin, bield-viewers]
  - id: deployer-ui
    realm: Silvain.Eu
    client_id: deployer
    ressource: project/deployer      # liaison seule (pas d'`injection`) : rien n'est écrit
    profil: web-confidentiel
    urls: { racine: https://deploy.project.silvain.eu, redirection: /auth/callback }
    mappers:
      - groupes: { claim: groups, chemin_complet: false, id_token: true }
    protection: critique          # confirmation forte ; le client est de toute façon système (§5.2) : exemple, ne serait pas géré
```

**URL racine implicite** (bloc `urls`) :
1. `racine` est la **seule URL absolue obligatoire** (`https://`, sans paramètre ni fragment).
2. `redirections` et `deconnexion` acceptent des **chemins relatifs** (`/api/auth/callback`) résolus contre `racine`, ou le placeholder `{racine}` (`"{racine}/login"`). En YAML, le placeholder `{racine}` doit toujours être écrit entre guillemets (sinon `{` ouvre une table en style flux). Une URL absolue reste permise, mais ne peut sortir de l'hôte de `racine` que si cet hôte figure dans la clé explicite `hotes_supplementaires` ; sinon la validation la refuse.
3. `origines` : par défaut, l'origine de `racine` (schéma + hôte + port, sans chemin).
4. `deconnexion` : par défaut, `racine`.
5. Root URL, Home URL et Admin URL du client Keycloak valent `racine`.
6. Les URL sont **résolues avant** la validation de politique du §5.3 (pas de joker, pas de `http` hors localhost, refus de `..` et `//`) ; le plan et le diff affichent toujours les **URL absolues résolues**, jamais la forme abrégée seule.
7. Forme courte : `redirection: /chemin` (une seule) est acceptée à la place de `redirections: [...]`.

(`deployer` est un client **système** : l'exemple ci-dessus ne sera donc pas appliqué ; le deployer le signale. Sa création manuelle sera documentée dans `KEYCLOAK-ACCES.md` ou le README du deployer.)

Mapper complet, quand l'abrégé ne suffit pas :

```yaml
    mappers:
      - complet:
          name: ma-claim-speciale
          protocolMapper: oidc-usermodel-attribute-mapper
          config: { user.attribute: foo, claim.name: foo, jsonType.label: String, id.token.claim: "true" }
```

#### Rôles de client et rôles du compte de service (forme simple ou détaillée)

```yaml
roles:
  client:
    - lecteur                        # forme simple (historique, inchangée)
    - nom: admin                     # forme détaillée, facultative, mélangeable dans la même liste
      description: Administre l'application
      agrege:                        # rôles agrégés (composite)
        - lecteur                    #   autre rôle du même client
        - realm: offline_access      #   rôle de realm
        - { client: mon-api, role: lire }   # rôle d'un autre client
      attributs:
        famille: [gestion]
```

Validation : nom de rôle unique (toutes formes confondues), un agrégat du même client doit être déclaré, pas d'auto-agrégat ni de cycle. Les rôles de client sont **synchronisés** (§8.5). Schéma : `docs/schemas/keycloak-stack.schema.json`.

### 6.3 Profils et mappers abrégés (liste fermée, extensible par le code)

| Profil | Se déplie en |
|---|---|
| `web-confidentiel` | `publicClient=false`, standard flow, PKCE `S256`, implicit/direct grants/device **désactivés** |
| `spa-public-pkce` | client public, standard flow, PKCE `S256` obligatoire |
| `service` | client confidentiel sans flux standard ni redirections ; le compte de service et ses droits sont configurés manuellement dans Keycloak |
| `bearer` | `bearerOnly` (ressource protégée) |

L'activation et les droits des comptes de service restent **toujours manuels** : le deployer ne les compare pas et ne les modifie pas. À la création, il ne demande pas l'activation d'un compte de service, y compris pour le profil `service` : il faut l'activer dans Keycloak pour utiliser `client_credentials`. Pour un client existant, les mises à jour et l'adoption conservent l'état relu ; si cet état est absent ou illisible, l'écriture est refusée. Une ancienne valeur `representation.serviceAccountsEnabled` est ignorée avec un avertissement.

Les définitions de rôles de client restent gérées séparément par la section `roles` : supprimer explicitement une définition de rôle retire ses affectations à tous ses détenteurs, y compris d'éventuels comptes de service. Il faut donc vérifier les conséquences avant de sélectionner une telle suppression.

| Mapper abrégé | Mapper Keycloak |
|---|---|
| `groupes` | Group Membership |
| `roles-realm` | User Realm Role |
| `roles-client` | Client Roles |
| `attribut` | User Attribute |
| `audience` | Audience |
| `complet` | n'importe quel `ProtocolMapperRepresentation` (liste des types autorisés dans le fichier central) |

### 6.4 `representation` (échappatoire) et champs interdits

Fusion profonde sur `ClientRepresentation`, avec une **liste blanche de champs** (urls, attributs OIDC, durées de jeton, `consentRequired`, `frontchannelLogout`, `attributes.*` de la liste blanche) et une **liste noire non contournable** : `secret`, `registrationAccessToken`, `authorizationServicesEnabled`, `defaultClientScopes` qui ajoute un scope donnant des rôles d'administration, tout champ touchant `realm-management`. `serviceAccountsEnabled` est ignoré : son activation est manuelle quel que soit le profil.
Un champ hors liste = erreur de validation avec le chemin fautif (jamais ignoré en silence).
**Logo.** Sans `logoUri` déclaré, le logo par défaut suit **la règle de l'interface des stacks**, **une seule implémentation**, côté serveur (`rust/domain/src/keycloak/icone_selfhst.rs` : alias, motifs, noms génériques, normalisation) ; l'interface l'interroge via `GET /api/icones/noms?n=…` et n'en garde aucune copie (`web/src/diagram/logos.ts` supprimé) : 1. `icon.<ext>` du dossier de la stack (sa `ressource`, sinon la première de son `injection`, sinon le dossier où vit son `keycloak.yaml`) ; 2. icône selfh.st (CDN jsDelivr) par les noms candidats, un 404 passant au suivant ; 3. `icon.*` du dossier parent d'une sous-stack (jamais celui du serveur). Tout passe par les mêmes limites et validations que l'URL déclarée (512 Ko, type image, SVG sans script) et devient une data URI base64. Source mémorisée dans `deployer.logo.source` : `stack:<dossier>#<empreinte>`, `selfhst:<nom>`, ou `selfhst:-` (rien trouvé : pas de nouvelle recherche). Le plan signale un écart `logoUri` quand cette source n'est pas l'une des sources acceptables de la stack (y compris logo absent), sauf pour un logo posé à la main dans Keycloak (sans source mémorisée), ni signalé ni écrasé. Échec passager (réseau, type refusé) : avertissement au journal, rien n'est écrit, l'écart reste. Un `logoUri` déclaré garde la priorité (`representation.attributes.logoUri`) : URL https téléchargée (10 s, 3 redirections, 512 Ko max, `Content-Type` `image/*` et signature PNG/JPEG/GIF/WebP/ICO/SVG sans script) puis remplacée par une data URI ; une valeur déjà `data:` est écrite telle quelle. La source de l'URL d'origine est aussi mémorisée : pas d'écart perpétuel ni de re-téléchargement tant qu'elle ne change pas, et la reprise renvoie cette URL, jamais la data URI. Échec de cette URL : avertissement, valeur existante inchangée, synchronisation non bloquée.

**Publication sur S3.** Les thèmes Keycloak n'affichent pas la data URI : le deployer publie aussi, pour chaque client déclaré (géré **ou** observé), son logo converti en PNG carré de 256 px dans un bucket S3 en accès web (`<realm>/<clientId>.png`), avec la même résolution de la source (logo posé à la main dans Keycloak, `logoUri` déclaré, logo par défaut de la stack). Fonctionnalité optionnelle, désactivée sans `DEPLOYER_LOGOS_S3_*` ; état et passage forcé dans Diagnostic. Voir `docs/rust/LOGOS-S3.md`.

### 6.5 Validation

- Commande locale `valider-keycloak <fichiers…> [--central f]` (comme `valider-crons`) : schéma, unicité des `id` et `client_id` par realm, realms connus, interdits du §5.3, destinations de secret connues du catalogue, aucun client système visé.
- Injection : `ressource` inconnue du catalogue, ou sans `.coolify.yaml` (non liée à Coolify) = **erreur** ; nom de variable absent du compose / `stack.env` de la ressource = **erreur** ; **doublon** de nom dans une même ressource = erreur (aussi entre deux clients) ; information inconnue ou `secret` sur un client public = erreur ; variable listée qui existe aussi dans `stack.env` = **avertissement du plan** (la valeur Coolify prime : la retirer de `stack.env`).
- La **même validation** s'exécute à la planification, sur ce que le deployer lit **dans son clone** : une validation côté dépôt ne dispense jamais d'une validation côté deployer.

### 6.6 Variables d'environnement injectées dans les ressources Coolify

Principe : le deployer **n'invente aucun nom de variable**. `injection` est une **liste de cibles** ; chaque cible pointe vers **une ressource** (`ressource:`) ou **plusieurs** (`ressources: [...]`), et sous elle la table `variables:` associe un **nom de variable** à une **information** Keycloak.

**Règle : une variable listée est écrite.** Il n'y a ni statut « écrire / vérifier » ni valeur par défaut cachée : ce qu'on ne veut pas écrire, on ne le liste pas (les valeurs fixes restent dans `stack.env`).

```yaml
    injection:
      - ressource: data2/dozzle                  # une ressource
        variables:
          DOZZLE_AUTH_OIDC_CLIENT_SECRET: secret
          DOZZLE_AUTH_OIDC_CLIENT_ID: client_id
          DOZZLE_AUTH_OIDC_ISSUER: issuer
      - ressources: [project/dozzle-agent, project/dozzle-agent-2]   # même table pour plusieurs ressources
        variables:
          AGENT_OIDC_SECRET: secret              # même secret écrit dans deux ressources
          AGENT_OIDC_ISSUER: issuer
```

Les noms de variable peuvent différer d'une cible à l'autre. **Le lien de ressource fournit tout le reste** : l'instance et l'équipe Coolify, l'uuid de la ressource, le projet et l'environnement viennent du `.coolify.yaml` de la stack ; **aucune clé `coolify:` ni aucun uuid dans `keycloak.yaml`**. La même référence relie le client à la page de la ressource dans l'interface.

Informations disponibles (liste fermée) :

| Information | Contenu | Confidentiel |
|---|---|---|
| `secret` | secret du client (profil confidentiel seulement) | **oui** : variable de runtime Coolify marquée secrète, jamais relue ni affichée |
| `client_id` | `clientId` Keycloak | non |
| `issuer` | `<base_url>/realms/<realm>` | non |
| `realm` | nom du realm | non |
| `url_discovery` | `<issuer>/.well-known/openid-configuration` | non |
| `url_jwks` | `<issuer>/protocol/openid-connect/certs` | non |
| `url_token` | `<issuer>/protocol/openid-connect/token` | non |
| `url_userinfo` | `<issuer>/protocol/openid-connect/userinfo` | non |
| `url_auth` | `<issuer>/protocol/openid-connect/auth` | non |
| `redirection` | première URL de redirection **résolue** (§6.2) | non |
| `jwt_audience` | audience attendue des jetons (le `client_id`, ou l'audience du mapper `audience`) | non |

Les URL sont calculées depuis le fichier central (`base_url`) et le realm, jamais depuis une entrée utilisateur. Seul `secret` est confidentiel ; les autres sont écrites en clair.

Règles :

- Les noms de variables suivent la convention **déjà utilisée par la stack** : le compose reste la référence, le deployer s'y adapte.
- Validation : voir §6.5 (ressource inconnue ou sans `.coolify.yaml`, variable absente du compose / `stack.env`, doublon, avertissement si la variable est aussi dans `stack.env`).
- Une variable Coolify non listée n'est jamais modifiée ni supprimée.
- Écriture dans la **ressource** (variables de l'application ou du service Compose), jamais dans les variables partagées d'équipe ou d'environnement ; l'écriture ne redéploie pas : l'interface propose le redéploiement (§10, rotation).
- **État affiché** `ok` / `divergent` / `absent` pour **chaque variable listée**, calculé en mémoire par comparaison avec Coolify ; l'interface montre les noms et l'état, **jamais les valeurs**. **Échec partiel** sur plusieurs ressources (décidé le 26/12) : en cas d'échec d'écriture d'un secret sur une ressource parmi plusieurs, la tâche **réessaie automatiquement** la ressource en échec (3 tentatives par défaut, délai croissant, dans la même tâche), sans retour arrière sur les ressources déjà écrites ; le secret n'est jamais conservé : il est relu depuis Keycloak à chaque tentative. Si les tentatives échouent, la tâche se termine en échec, la ressource est affichée `divergent` et l'interface propose un bouton « Reprendre » (opérateur Keycloak) qui relance seulement les écritures manquantes ; jamais de reprise en tâche de fond ni par minuteur (rien ne se déclenche hors interface).
- Variables **du deployer lui-même** (hors stacks gérées) : `KEYCLOAK_BASE_URL`, `KEYCLOAK_ACCES_<REALM>_CLIENT_ID`, `KEYCLOAK_ACCES_<REALM>_SECRET` au départ (secret client), puis `KEYCLOAK_ACCES_<REALM>_CLE_PRIVEE` (clé privée *Signed JWT*) au durcissement et `DEPLOYER_KEYCLOAK_MODE` (§8.1, §9.4) ; posées à la main dans Coolify, jamais écrites par le deployer.

## 7. Modèle de données (SQLite, migrations suivantes de la base partagée)

Aucun secret, aucune valeur de secret, aucune empreinte de secret.

| Table | Colonnes principales | Rôle |
|---|---|---|
| `kc_realms` | `realm` (PK), `base_url`, `acces_client_id`, `couvert`, `lu_a` | realms connus (venus du fichier central), dernier inventaire |
| `kc_clients` | `realm`, `uuid_kc` (PK composite), `client_id`, `classe`, `raison_classe`, `id_logique` (nullable), `ressource` (nullable), `mode_lien` (`aucun`/`observe`/`gere`), `vu_a`, `absent_depuis` | cache d'affichage et de liens, reconstructible ; **jamais** utilisé pour autoriser une écriture (la propriété vit dans Keycloak, attribut `deployer.managed`, et la classe est recalculée sur le client vivant) |
| ~~`kc_liens`~~ | (migration 10, **inutilisée**) | **Décidé le 26/12 : les liens ne sont pas en base.** Un lien client ↔ ressource est une entrée `mode: observe` du `keycloak.yaml` de la stack (dépôt cloud-infra), **déduite à la lecture** ; la ressource vient du fichier (`ressource:`, cible d'injection, sinon le dossier du fichier (`src/<serveur>/<stack…>/`, à toute profondeur de stack)). La table reste créée, vide et sans lecteur, car supprimer la migration ferait refuser par le binaire une base locale qui l'aurait déjà appliquée |
| `kc_roles` | `realm`, `client_id`, `role`, `gere_par_deployer` | rôles de client créés par le deployer (seuls ceux-là sont supprimables avec `supprimer_orphelins`) |
| `kc_secrets_etat` | `realm`, `client_id`, `ressource`, `variable` (une ligne par ressource + variable listée), `etat` (`ok`/`divergent`/`absent`/`inconnu`), `verifie_a`, `ecrit_a` | **état seulement**, jamais la valeur (clé primaire : les quatre premières colonnes) |
| `kc_plans` | `id`, `empreinte` (sha-256 du plan canonique), `commit`, `cree_par`, `cree_a`, `expire_a`, `statut` | plans proposés ; un plan expire (15 min) et ne s'applique qu'une fois |
| `kc_audit` | `id`, `at`, `acteur`, `role`, `ip`, `action`, `realm`, `client_id`, `diff_redige`, `resultat`, `run_id`, `plan_id`, `hash_prec`, `hash` | journal **append-only** : triggers SQL qui refusent `UPDATE`/`DELETE`, chaînage de hachages (détection d'altération) ; **rétention séparée des runs** (2 ans, décidé le 26/12 ; lecture réservée à l'administrateur Keycloak, §8.4) |

Les runs (`runs`, `run_events`) existants portent les traces d'exécution ; l'audit Keycloak est une table à part pour survivre à la purge de 90 jours. `params` des tâches Keycloak ne contiennent que identifiants logiques et empreinte de plan.
Étant dans la base sauvegardée par Databasus/Zerobyte, ces tables ne contiennent par conception rien de sensible (le diff est **rédigé** : valeurs de secret et jetons remplacés par `«masqué»`).

## 8. Flux et interface

### 8.5 Synchronisation des rôles définis par le client

Pour un client **géré** dont le `keycloak.yaml` déclare une section `roles` :

- **Lecture** : le plan lit les rôles du client (description, attributs, agrégats du même client) ; illisibles, ils ne sont pas comparés et la ligne le dit (« rôles non lus : non comparés »).
- **Plan** : écarts dans la ligne du client (`rôle X` à créer, `· description`, `· attribut k`, `· agrège Y` à ajouter), donc sélectionnables, comptés dans les seuils et le plafond journalier, couverts par l'empreinte, l'audit et la confirmation habituelle. Un rôle simple (`- viewer`) ne touche ni description ni attributs ; une forme détaillée ne fixe que ce qu'elle déclare.
- **Écriture** (mode `ecriture`, opérateur) : création des rôles manquants, mise à jour de description/attributs déclarés, ajout des agrégats déclarés manquants, avec la création ou la mise à jour du client ; idempotent. Aucune suppression ici.
- **Suppressions** : elles font partie de la synchronisation, au même titre que les autres écarts. Un rôle de client absent d'un `roles:` explicite (ou un agrégat du même client absent de la liste `agrege` d'un rôle qui en déclare) devient une ligne `supprimer_role` du plan, visible dans la carte du client (détail dans le « i »), sélectionnable, appliquée par `keycloak-application` si elle est cochée : mêmes seuils, plafond journalier, confirmation, relecture du client avant écriture, audit chaîné et même droit que les autres lignes. Une application sans sélection explicite n'écrit pas les suppressions (elles se cochent). Un `roles:` explicite est la source de vérité : `roles.supprimer_orphelins` vaut `true` par défaut, `supprimer_orphelins: false` conserve les rôles non déclarés ; sans `roles:` dans le fichier, rien n'est comparé ni supprimé. Supprimer un rôle retire aussi ses affectations et les agrégats qui l'incluent (leur nombre n'est pas lisible). Jamais pour un rôle de realm, un client intégré, `uma_protection`, ni un client système ou non géré.
- **Droits** : `manage-clients` (déjà requis pour écrire les clients, §9) ; rien de plus.

> **Liaison et rôles** : « Lier » lit, en lecture seule, les rôles du client avec leur description et leurs composites (au plus 60 requêtes supplémentaires par client ; une composition illisible est marquée « non lue »). Forme détaillée générée seulement quand une description, un agrégat ou un attribut existe, forme simple sinon. Les attributs au nom sensible (secret, token, password…) ne sont jamais repris.


### 8.6 Resynchroniser un keycloak.yaml d'après Keycloak (sens inverse du plan)

Pour un client **déjà lié** (déclaré dans un `keycloak.yaml`, en `mode: observe` ou géré), l'assistant « Resynchroniser depuis Keycloak » (pleine page : Écarts › Aperçu du YAML › Brouillon) rapproche le fichier de la configuration réelle. **Rien n'est écrit dans Keycloak.** Accessible depuis la fiche du client (« Resynchroniser », « Toute la ressource ») et depuis l'en-tête d'un realm (tous ses clients liés). Opérateur Keycloak, comme « Lier » ; tâche `keycloak-resync` (étapes `ecarts`, `apercu`, `brouillon`), jamais ouverte à un workflow GitHub.

- **Écarts** : la configuration est relue en entier (reprise de « Lier », §6) puis comparée à l'entrée du fichier, élément par élément : nom, profil, URL (racine, redirections, déconnexion, origines), rôles de client (avec description et agrégats), mappers, `representation` (attributs, portées, champs simples). Trois genres : *à ajouter* (dans Keycloak, absent du fichier), *à mettre à jour* (valeur différente), *à retirer* (absent de Keycloak). Chaque écart est une case, détail avant/après dans le « i » (en place, sans fenêtre). Jamais comparés : `id`, `realm`, `client_id`, `mode`, `ressource`, `injection`, `rotation`, `prerequis`, `protection` (Keycloak ne sait pas les dire). Jamais lus ni repris : secrets, jetons, clés. Ce que la lecture n'a pas pu établir (rôles ou mappers non lus, composition d'un rôle) n'est ni comparé ni proposé. Les rôles d'un client intégré (§5.1 bis) restent **documentaires** : proposés, décochés par défaut ; un client système est refusé.
- **Application au fichier** : seul le **bloc du client** est régénéré (les commentaires placés dans ce bloc sont perdus, l'aperçu le dit) ; le reste du fichier est conservé octet pour octet, un seul fichier par client. Le résultat est relu par le deployer, validé comme le dépôt (seules les erreurs que la resynchronisation introduit bloquent : un fichier déjà incomplet peut être complété) et vérifié contre `.yamllint` (`indent-sequences`).
- **Règle : rien de ce que Keycloak ne dit n'est touché.** `injection`, `rotation`, `prerequis`, `mode`, `ressource`, `id` (et toute section dont la valeur ne change pas) gardent leur **texte d'origine, octet pour octet** (formes en flux, ordre, indentation, commentaires) : seules les sections modifiées sont régénérées. Aucun écart d'`injection` n'est jamais proposé. Une entrée écrite en style flux sur une ligne ne peut pas être découpée : elle est alors régénérée en entier (valeurs conservées, forme perdue). Tests : fichiers réels de cloud-infra (copie locale, ignoré si absente) et cas avec commentaires.
- **Base de comparaison** : les écarts sont toujours calculés sur le fichier **incluant le brouillon en cours** (le contenu qui sera proposé en pull request), identique à l'aperçu et à l'enregistrement. Un écart que le brouillon couvre déjà reste affiché « déjà au brouillon » (non sélectionnable) ; une sélection qui en contient un est acceptée, il est ignoré avec un avertissement ; seul un identifiant réellement inconnu échoue, en disant la base utilisée.
- **Brouillon et pull request** : même brouillon (`kc_lien_drafts`) et même pull request (branche `liens-keycloak/…`) que « Lier ». Un client ne peut figurer qu'une fois au brouillon d'un fichier ; si le fichier a changé dans le dépôt depuis le brouillon, message clair et retrait du brouillon (§8.1). Toute erreur de brouillon (client déjà au brouillon, brouillon périmé) s'affiche, dans « Lier » comme dans « Resynchroniser », avec « Retirer le brouillon de ce fichier » (deux clics) et « Ouvrir le brouillon » ; la barre « Valider le brouillon » apparaît dès qu'un fichier est au brouillon, même périmé, et la page de validation propose « Vider tout le brouillon ». Le brouillon est partagé par tous les opérateurs (table `kc_lien_drafts`, pas par utilisateur).
- **Client géré** : le fichier est la source de vérité du plan ; la resynchronisation le remplace par l'état de Keycloak (avertissement explicite dans l'assistant, le prochain plan ne réécrira plus ces écarts dans Keycloak).
- **Audit** : la demande de brouillon est tracée dans le journal chaîné (`resync_brouillon`, liste des écarts) quand le mode écriture a monté le journal ; en mode lecture seule, il n'y a pas de journal Keycloak et seul le brouillon la mémorise.

### 8.1 Pipelines (toutes de l'interface uniquement)

| Pipeline | Rôle requis | Effet sur Keycloak |
|---|---|---|
| `keycloak-lecture` | lecteur | lecture seule : inventaire, classification, état des secrets (comparaison en mémoire) |
| `keycloak-plan` | opérateur Keycloak | lecture seule : lit les `keycloak.yaml` **du clone actuel**, valide, calcule le diff rédigé, enregistre un plan (empreinte, commit lu) |
| `keycloak-application` | opérateur Keycloak | applique **un plan** précis : création/mise à jour de clients, rôles de client, mappers ; pose l'attribut de propriété ; écrit les secrets dans Coolify |
| `keycloak-lien-brouillon` | opérateur Keycloak | ajoute au **brouillon** (table `kc_lien_drafts`) l'entrée `mode: observe` d'un client non lié dans le `keycloak.yaml` de la stack choisie ; n'écrit ni Keycloak ni le dépôt ; refuse un client système, géré, à examiner ou déjà déclaré |
| `keycloak-lien-retrait` | opérateur Keycloak | retire un fichier du brouillon |
| `keycloak-lien-pull-request` | opérateur Keycloak | propose les liens du brouillon en une pull request cloud-infra (branche `liens-keycloak/…`) ; le lien n'existe qu'une fois elle fusionnée |
| `keycloak-adoption` | administrateur Keycloak | pose l'attribut de propriété et passe le client en `gere` après plan sans écart bloquant |
| `keycloak-secret` | administrateur Keycloak | (re)génère le secret d'un client géré et l'écrit dans Coolify (rotation explicite) |
| `keycloak-suppression` | administrateur Keycloak | supprime un client **non lié ou géré** (jamais système) |

**Contrainte 3, comment elle est tenue** :
1. Ces pipelines sont enregistrées **seulement** dans le registre de l'écoute 8080 ; l'écoute GitHub 8081 ne les connaît pas (`403 non_autorise` si on les demande : audience `interface`, comme `applications-lecture`) ; **test** : le routeur 8081 ne contient aucune de ces pipelines.
2. `depot-synchronisation` (webhook, minuteur, bouton) ne met à jour que le clone ; elle **ne soumet aucune** tâche Keycloak. Un commit sur `main` ne produit donc jamais d'écriture dans Keycloak.
3. Écriture désactivée par défaut : `DEPLOYER_KEYCLOAK_MODE=off|lecture|ecriture` (défaut `lecture`), réglé **dans Coolify**, jamais dans le dépôt. `lecture` : plan et inventaire seulement.
4. Aucune action planifiée (`schedule`) : le minuteur n'a pas le droit d'invoquer ces pipelines (liste blanche des origines : `manual` uniquement).
5. Le client d'accès n'est joignable que depuis le tailnet (§9.4) : même un deployer détourné vers GitHub ne pourrait pas appeler Keycloak depuis ailleurs.

### 8.2 Confirmation et protection des actions

- **Application d'un plan** : l'interface affiche le diff rédigé, le commit du clone lu, l'empreinte ; l'utilisateur confirme ; le serveur recalcule le plan sur l'état vivant et **refuse si l'empreinte a changé** (`409 plan_perime`).
- **Actions destructrices** (suppression, rotation de secret, adoption d'un client critique) : saisir le `client_id` pour confirmer + **ré-authentification récente** (`prompt=login`/`max_age` ≤ 5 min, vérifié dans le jeton d'identité) ; en-tête `X-Requested-With: deployer` comme les autres actions.
- **Au-delà des seuils (§5.3)** : plus de 10 clients modifiés ou plus d'1 suppression dans une exécution ne sont pas refusés mais exigent une **validation supplémentaire** : second écran avec la liste récapitulative des changements, saisie d'un mot de confirmation, ré-authentification récente. Le serveur exige la preuve de cette validation (jeton lié à l'empreinte du plan) et **refuse l'application sans elle** (`403 validation_supplementaire_requise`).
- **Pas de suppression** d'un client qui porte des rôles encore affectés à des utilisateurs sans alerte rouge ; après suppression, la variable Coolify liée n'est **pas** effacée (affichée comme « secret orphelin »).
- **Suppression d'un client : parcours en trois temps, tout revérifié par le serveur** (jamais confiance à l'interface). **Règle (décidée le 26/12) : la suppression n'est plus réservée aux clients marqués `deployer.managed`** : un client non lié créé à la main est supprimable lui aussi, avec la même confirmation forte et un avertissement renforcé « ce client n'a pas été créé par le deployer ». Elle reste toujours refusée pour un client système, un client déclaré dans un keycloak.yaml (lié ou géré), un client en brouillon de lien, un realm non couvert et un client à l'état ambigu. (1) `keycloak-suppression-preparation` (administrateur, connexion récente, aucune écriture) revérifie l'éligibilité (`409 suppression_refusee` avec la marche à suivre pour le délier) et mémorise l'identifiant interne du client ; à l'exécution le client relu doit avoir le même identifiant interne (anti-course), calcule l'impact (redirections, rôles, mappers, variables Coolify liées, sans secret), journalise l'ouverture dans `kc_audit` et démarre le délai. (2) `keycloak-suppression` exige `client_id` ET realm retapés, la case d'irréversibilité cochée (`409 confirmation_insuffisante`), une ouverture datant d'au moins `delai_suppression` (5 s ; `409 confirmation_trop_tot`) et d'au plus 15 minutes, et une connexion récente (`403 validation_supplementaire_requise`). L'ouverture est consommée à chaque suppression. (3) La demande et le résultat sont journalisés (audit chaîné). Mode lecture ou off : `409 mode_ecriture_requis`, bouton désactivé avec la raison. La dernière activité du client n'est pas disponible via l'API d'administration utilisée : elle n'est pas affichée.
- **Doublon de lien** : `409 deja_declare` si la déclaration vient du DÉPÔT (chemin du fichier lu dans le clone) ; `409 deja_au_brouillon` si elle vient d'un brouillon en attente (fichier, auteur, date) : l'assistant Lier propose alors « Retirer le brouillon de ce fichier » (confirmation simple en deux clics, pas de modale). Un brouillon déjà transformé en pull request ne bloque pas.
- **Verrou** : une seule tâche Keycloak à la fois (verrou à bail comme les sauvegardes), seuils de validation supplémentaire du §5.3.
- **Une personne suffit** (décidé le 26/12) : confirmation par saisie et ré-authentification récente ; l'option « deux personnes » reste une extension future, sans objet tant que l'utilisateur est seul.
- **Suppression d'un client lié à une stack déployée** (décidé le 26/12) : avertissement seulement, sans blocage ; elle passe après confirmation forte et la variable de secret est signalée « secret orphelin ».

### 8.3 Écrans (menu « Keycloak », navigation par realm)

1. **Vue par realm** : un bandeau par realm (couvert / non couvert, version, âge de l'inventaire, mode lecture/écriture), puis trois onglets.
2. **Onglet « Gérés »** : cartes par **ressource** (stack du catalogue, avec lien vers sa page) puis par client ; état : conforme / écart (nombre de champs) / absent / à examiner ; état du secret (ok / divergent / absent) **sans valeur** ; boutons *Planifier*, *Appliquer le plan*, *Rotation* (administrateur).
3. **Onglet « Non liés »** : clients existants hors système et hors gérés ; pour chacun : *Lier à une ressource* (liste du catalogue, mode observe), *Adopter* (aperçu de l'écart avec ce qui serait déclaré), *Supprimer* (confirmation forte). Rien n'est modifié par la simple présence ici.
4. **Onglet « Système »** : **lecture seule absolue** : aucun bouton rendu, aucune route d'écriture ne les accepte (le serveur refuse même un appel manuel : `403 systeme_protege`) ; chaque ligne montre la raison de protection.
5. **Écran d'un plan** : diff champ par champ (valeurs de secret masquées), alertes de politique (§5.3), bouton « Appliquer » désactivé en mode `lecture` avec l'explication.
6. **Écran d'audit** : journal filtrable (acteur, realm, client, action), lecture réservée à l'administrateur Keycloak.
7. Lien depuis la page d'une **ressource** vers ses clients (et inversement), via `ressources:` du fichier ou le lien manuel.

**Fiche d'un client (panneau latéral).** Les cartes restent synthétiques ; un clic ouvre un panneau (`?client=<client_id>`) qui charge `GET /api/keycloak/clients/{realm}/{client_id}`. Lecture seule, tout utilisateur connecté (comme l'inventaire), limitée aux realms couverts et à un client existant (`404 client_introuvable`, `422 realm_non_couvert`). Elle réutilise la lecture complète de l'assistant de lien (`KeycloakReader::detail`, puis la reprise pure `reprendre`) : redirections, rôles de client, mappers sous forme abrégée quand elle est exacte, attributs non sensibles. Jamais de secret, de jeton d'enregistrement ni d'attribut contenant secret, private, password, keystore ou registration. Un client système est consultable (aucune action). Si la lecture détaillée est impossible, `lue: false` et l'entrée se limite à l'identité, avec le motif dans le rapport. Aucune écriture n'est possible par cette route.

### 8.4 Rôles dans le deployer

| Rôle | Groupe Keycloak (variable) | Droits |
|---|---|---|
| lecteur | `deployer-viewers` (existant) | voir inventaire, classes, états, plans ; **pas** l'audit détaillé |
| opérateur Keycloak | `deployer-keycloak` (`DEPLOYER_KEYCLOAK_OPERATOR_GROUPS`) | planifier, appliquer un plan, lier |
| administrateur Keycloak | `deployer-keycloak-admin` (`DEPLOYER_KEYCLOAK_ADMIN_GROUPS`) | adoption, suppression, rotation, audit |

L'opérateur actuel (`deployer-admins`) **n'a pas** ces droits : la fonctionnalité exige un groupe dédié (séparation des tâches).

## 9. Clients d'accès du deployer à Keycloak (privilèges minimaux)

### 9.1 Principe

- **Un client d'accès par realm couvert** (trois : `Silvain.Eu`, `headScale.silvain.eu`, `riftbound`), créé **dans ce realm** (pas dans `master`) : `deployer-acces` (nom proposé), confidentiel, **service account uniquement**.
- Réglages : `serviceAccountsEnabled=true`, **standard flow, implicit, direct access grants, device : tous désactivés**, pas de redirect URI, client authentication activée, durée du jeton d'accès courte (60 s), pas de refresh.
- Ce client est **distinct** du client `deployer` (connexion des utilisateurs à l'interface) : on ne les fusionne jamais.
- Le service account ne porte **aucun autre rôle** que ceux ci-dessous. Surtout pas `realm-admin`.

### 9.2 Rôles `realm-management` par palier (à attribuer au service account du client d'accès, dans chaque realm)

| Palier | Rôles `realm-management` | Permet |
|---|---|---|
| **P0 : inventaire** (étapes 1 et 2) | `view-clients` | lister et lire les clients, leurs rôles, mappers ; état des secrets **(à vérifier : lecture du secret requiert `manage-clients`)** |
| **P1 : écriture clients** (étapes 4 et suivantes) | `view-clients`, `manage-clients` | créer/modifier/supprimer des clients, leurs rôles de client, mappers, régénérer le secret, lire le secret |
| **P1 + realm en lecture** (seulement si un client déclare `prerequis.roles_realm` ou le mapper `roles-realm`) | + `view-realm` | vérifier l'existence de rôles de realm et résoudre leurs noms ; **jamais** en créer |

À vérifier (realm de test) : `create-client` seul ne suffit pas pour modifier ensuite ; `manage-clients` couvre la création, les rôles de client, les mappers et `client-secret` ; `view-clients` inclut la requête de liste (`query-clients`).
Explicitement **non accordés** : `realm-admin`, `manage-realm`, `manage-users`, `view-users`, `query-users`, `query-groups`, `impersonation`, `manage-authorization`, `manage-identity-providers`, `manage-events`.
Conséquence assumée : le deployer **ne crée ni groupe ni rôle de realm ni utilisateur** ; les groupes (`dozzle-*`, `deployer-*`) et les rôles de realm (`bield-admin`) restent créés à la main (ou par un autre outil), et sont seulement **vérifiés** (rôles de realm) ou **documentés** (groupes).

### 9.3 Limite à connaître : `manage-clients` est valable pour **tous** les clients du realm

Keycloak ne sait pas, avec les rôles `realm-management`, limiter `manage-clients` à « seulement les clients marqués ». Un deployer détourné pourrait donc modifier **n'importe quel** client du realm (par exemple ajouter une redirect URI à `account-console`).
Défenses, par ordre :
1. **Contrôles du deployer** : classification système, attribut + déclaration dans le fichier, politique §5.3 (c'est la première ligne, mais elle est dans le même processus que l'attaquant éventuel).
2. **Fine-Grained Admin Permissions v2** de Keycloak 26 **(à vérifier sur 26.8)** : permission « manage » restreinte à une liste de clients, via des politiques ; la liste doit être mise à jour quand un client géré est ajouté (étape manuelle, donc un second verrou : le deployer ne peut gérer que ce qu'un humain a autorisé côté Keycloak). Solution recommandée pour l'étape de durcissement (étape 7), au prix d'un geste de plus lors de l'ajout d'un client.
3. **Détection** : inventaire périodique en lecture (tâche `keycloak-lecture`) qui alerte si un client système a changé (hash des champs sensibles) entre deux lectures ; événements d'administration activés dans Keycloak (Admin Events) et conservés.

### 9.4 Authentification du client d'accès

| Option | Verdict |
|---|---|
| Secret client simple, variable Coolify du deployer (`KEYCLOAK_ACCES_<REALM>_SECRET`) | **démarrage** (étapes 1 à 4, décidé le 26/12) |
| **Signed JWT** (`private_key_jwt`) : clé privée dans Coolify, clé publique (JWKS) dans le client | **recommandé** pour le durcissement (étape 7, décidé le 26/12) : une fuite de la base Keycloak ne livre plus d'identifiant utilisable |
| Restriction réseau avec le provider `keycloak-restrict-client-auth` | **(à vérifier)** s'il limite par IP/réseau : n'accepter ces clients que depuis l'IP tailnet de `project` (`100.64.0.13`) |

Dans tous les cas : le jeton d'accès n'est demandé qu'au début d'une tâche, gardé en mémoire, jamais écrit sur disque ni journalisé ; URL de Keycloak lue de l'environnement (jamais dérivée d'une entrée utilisateur : pas de SSRF).

### 9.5 Procédure de création (à documenter, pour chaque realm couvert)

1. Realm → Clients → *Create client* : `deployer-acces`, OpenID Connect, **Client authentication : On**, **Service accounts roles : On**, tous les flows « Standard / Implicit / Direct access / Device » à **Off**.
2. Credentials : authentification par secret au départ (`KEYCLOAK_ACCES_<REALM>_SECRET`, copié **directement** dans Coolify, ne pas le conserver ailleurs) ; au durcissement (étape 7), *Client Authenticator* = **Signed JWT** : paire de clés, clé privée dans Coolify (`KEYCLOAK_ACCES_<REALM>_CLE_PRIVEE`), clé publique en JWKS dans le client.
3. Onglet *Service accounts roles* → *Assign role* → filtre « Filter by clients » → `realm-management` → le palier du §9.2, rien d'autre.
4. Onglet *Advanced* : durée de vie du jeton d'accès 60 s (ou `Access Token Lifespan` du client), désactiver le refresh.
5. Contrôle : *Client scopes → Evaluate* sur le service account, ne montrer que les rôles du palier ; essayer `GET /admin/realms/<realm>/users` avec ce jeton : **doit renvoyer 403**.
6. Ajouter le realm dans le fichier central `keycloak.yaml` (`acces_client_id`, aucun secret) et la paire de variables dans Coolify.

Un seul document de procédure sera livré (`KEYCLOAK-ACCES.md`), avec les captures de contrôle.

## 10. Secrets : stockage, affichage, circulation

| Règle | Mise en œuvre |
|---|---|
| Jamais affiché | l'API ne renvoie jamais de secret ; l'interface montre seulement l'état (`ok` / `divergent` / `absent`) et l'horodatage |
| Jamais journalisé | type `Secret` (Rust) : `Debug`/`Display` rédigés, `zeroize` à la libération ; couche de rédaction pour `tracing` ; les corps des endpoints `client-secret` et des jetons ne sont **jamais** journalisés ; messages d'erreur nettoyés |
| Jamais persisté | pas de colonne, pas de fichier, pas de brouillon ; les rapports de tâche ne contiennent que des états |
| Source unique | Keycloak génère ; le deployer lit **au moment de l'écriture dans Coolify** et oublie |
| Destination | variables listées dans `injection` (§6.6), écrites dans la ressource Coolify désignée ; instance, équipe, uuid, projet et environnement viennent du `.coolify.yaml` de la stack ; la variable doit **déjà exister** dans le compose / `stack.env` (le deployer n'invente aucun nom) ; plusieurs ressources possibles pour un même secret |
| Échec partiel | En cas d'échec d'écriture d'un secret sur une ressource parmi plusieurs, la tâche **réessaie automatiquement** la ressource en échec (3 tentatives par défaut, délai croissant, dans la même tâche), sans retour arrière sur les ressources déjà écrites ; le secret n'est jamais conservé : il est relu depuis Keycloak à chaque tentative. Si les tentatives échouent, la tâche se termine en échec, la ressource est affichée `divergent` et l'interface propose un bouton « Reprendre » (opérateur Keycloak) qui relance seulement les écritures manquantes ; jamais de reprise en tâche de fond ni par minuteur (rien ne se déclenche hors interface). |
| Comparaison | état « ok » = valeur Keycloak identique à la valeur Coolify, comparées **en mémoire** (jeton Coolify `read:sensitive`, déjà utilisé pour les sauvegardes) ; temps constant ; rien n'est conservé |
| Rotation | jamais automatique ; `keycloak-secret` (administrateur) : régénère, écrit dans Coolify, **puis** propose le redéploiement de la ressource (le secret change immédiatement côté Keycloak : l'application est en échec jusqu'au redéploiement ; l'écran l'avertit). Piste : politique de rotation Keycloak (client policy `secret-rotation`, ancien secret valable un délai) **(à vérifier)** pour supprimer la coupure |
| Jeton Coolify | l'écriture de variables exige un jeton `write` (donc large : l'API Coolify n'a pas de droit « variables seulement ») ; **décidé le 26/12 : on réutilise le jeton du déploiement** (pas de jeton dédié ; le risque d'un jeton `write` large servant à tout est assumé) ; jeton réservé à la paire INFRA/PROJECT déjà utilisée par le deployer, rotation planifiée, **non** exposé à la tâche GitHub (les tâches 8081 n'y ont pas accès) |
| Sauvegardes | la base SQLite sauvegardée ne contient aucun secret (§7) ; les secrets d'accès aux realms sont dans les variables Coolify du deployer (déjà sauvegardées/protégées côté Coolify, pas dans le dépôt) |

## 11. Modèle de menaces

| # | Menace | Impact | Parades |
|---|---|---|---|
| T1 | Quelqu'un avec accès en écriture au dépôt modifie un `keycloak.yaml` (ex. redirect URI vers un domaine à lui) | prise de contrôle d'un client, vol de comptes | rien ne s'applique sans clic ; plan relu (diff rédigé) ; politique §5.3 au plan ; alerte pour tout changement de `redirections`/`origines` ; commit épinglé dans le plan ; branche `main` protégée (à documenter) |
| T2 | Compromission de GitHub Actions / d'un jeton OIDC GitHub | tentative de déclencher des tâches | pipelines absentes de l'écoute 8081 ; test d'absence ; aucune origine `github` admise |
| T3 | Compromission d'une session utilisateur de l'interface | actions Keycloak sensibles | groupe dédié, ré-authentification récente pour les actions destructrices, saisie de confirmation, CSRF (`X-Requested-With`), cookie `HttpOnly`/`SameSite`, mode `lecture` par défaut, validation supplémentaire au-delà des seuils |
| T4 | Compromission du deployer (processus ou conteneur) | accès à tous les clients d'accès, à Coolify | paliers minimaux (§9), `manage-clients` limité par FGAP v2 (à tester à l'étape 0, décision après essai), client d'accès limité par IP et passé en Signed JWT au durcissement (étape 7), jeton d'accès de 60 s, alerte sur changement de client système, Admin Events Keycloak |
| T5 | Fuite de secret (logs, UI, base, sauvegardes, traces de tâche) | usurpation d'un client | §10 : type `Secret`, rédaction, aucune persistance, tests de non-fuite (voir §14) |
| T6 | Modification d'un client système (ex. `security-admin-console`, `broker`, `realm-management`) | perte ou prise de contrôle de Keycloak | liste intégrée dans le code, type `ClientGere`, double vérification avant écriture (TOCTOU), 403 serveur même en appel manuel, test qui parcourt tous les clients intégrés |
| T7 | Auto-verrouillage (suppression/modif du client d'accès ou de `deployer`) | deployer coupé de Keycloak, connexion impossible | ces clients sont système (§5.2) ; procédure de secours : création manuelle dans la console Keycloak |
| T8 | Rejeu d'un plan ou plan obsolète appliqué | écrasement d'un changement manuel récent | empreinte de plan, expiration 15 min, usage unique, recalcul sur l'état vivant |
| T9 | Suppression de masse / erreur d'opérateur | perte de clients | validation supplémentaire au-delà des seuils (saisie du nombre d'opérations, ré-authentification), confirmation par saisie, rien n'est supprimé automatiquement (pas de « supprimer les orphelins » pour les clients), suppression de rôles désactivée par défaut |
| T10 | Rotation de secret qui coupe un service | indisponibilité | avertissement explicite, redéploiement proposé, piste de rotation avec délai de grâce |
| T11 | Altération de l'audit | perte de traçabilité | table append-only (triggers), chaînage de hachages, rétention séparée, copie via les sauvegardes existantes |
| T12 | SSRF / injection par le realm ou l'URL | appels vers une cible arbitraire | realms et `base_url` viennent uniquement du fichier central + environnement ; noms de realm validés (liste blanche) ; échappement des segments d'URL |
| T13 | Dérive du schéma Keycloak (mise à jour 26.x) | écritures incorrectes | adaptateur testé contre un Keycloak réel (conteneur) en CI ; version vérifiée à la lecture (refus d'écrire si version majeure inconnue) |
| T14 | Écriture involontaire en mode lecture | modification imprévue | `MODE=lecture` : le port d'écriture est une implémentation « refus » injectée à la composition (pas un simple `if`) |
| T15 | Marque `deployer.managed` posée par quelqu'un d'autre sur un client | prise de contrôle d'un client existant par le deployer, ou fausse impression de propriété | `systeme` prioritaire (aucune marque n'ouvre un client système) ; adoption réservée à l'administrateur Keycloak ; audit de toute écriture ; attribut apparu hors audit du deployer = alerte de l'inventaire ; plan et confirmation avant première écriture sur un client marqué sans historique dans l'audit ; client absent de tout `keycloak.yaml` ou `id` en double = `a_examiner`, aucune écriture |

## 12. Découpage en étapes (chacune livrable seule)

0. **Documents et realm de test** : cette étude relue, `KEYCLOAK-ACCES.md`, un Keycloak jetable (conteneur) pour vérifier les points « à vérifier » (§9.2, FGAP v2, `restrict-client-auth`, secret-rotation). Aucune écriture en production.
1. **Lecture seule + classification** : client d'accès par secret palier P0 dans chaque realm ; fichier central ; domaine `classify` + tests ; tâche `keycloak-lecture` ; page « Keycloak » avec les onglets Gérés (vide), Non liés, Système (tout en lecture). Rôles dédiés dans le deployer.
2. **Liaison** : action *Lier* (mode `observe`), liens depuis/vers les ressources. **Révisé le 26/12** : les liens vivent dans le dépôt (`keycloak.yaml`), plus en base ; l'assistant prépare le changement du dépôt.
3. **Configuration et plan** : schéma JSON, `valider-keycloak`, expansion des profils/mappers, `keycloak-plan` (diff rédigé, sans écriture), écran de plan. Toujours `MODE=lecture`.
4. **Écriture clients** (palier P1) : création/mise à jour de clients, rôles de client, mappers pour les clients **créés par le deployer** (nouveaux, pas existants) ; audit append-only ; `MODE=ecriture` activé réalm par realm.
5. **Secrets → Coolify** : écriture, état ok/divergent/absent, rotation explicite.
6. **Adoption des existants, suppression** : adoption (`dozzle`, `bield`, hub…) en deux temps (liaison → plan sans effet → adoption), suppression des non liés, ré-authentification récente, validation supplémentaire au-delà des seuils (§5.3, §8.2).
7. **Durcissement** : `private_key_jwt` (Signed JWT), restriction réseau, FGAP v2, alerte de dérive des clients système, tests de mutation et de non-fuite, revue de menaces.

Chaque étape ajoute sa migration SQLite et ses tests ; les étapes 1 à 3 n'ont aucun effet d'écriture sur Keycloak.

## 13. Questions ouvertes

*Les choix des §3.1 à §3.4 sont décidés (voir §4) ; restent ouvertes les questions ci-dessous.*

1. **Realms à couvrir** — **Décidé le 26/12** : trois realms : `Silvain.Eu`, `headScale.silvain.eu` et `riftbound` (trouvé dans le dépôt, carte du 13:20), donc trois clients d'accès ; Bield reste dans `headScale.silvain.eu`. Les clients Riftbound (mcp, front, batch, admin de l'API) sont gérés depuis le realm `riftbound`.
2. **Rôles et groupes** — **Décidé le 26/12** : non, vérification seule (paliers `view-clients` / `manage-clients`, `view-realm` au besoin ; groupes et rôles créés à la main). Question initiale : acceptes-tu que le deployer ne crée jamais groupes ni rôles de realm (création manuelle, vérification seule) ? Sinon il faudrait `manage-realm`/`manage-users`, ce qui élargit beaucoup les droits.
3. **Clients des autres stacks** (hub, riftbound, losc, warpgate, healthchecks, paperless…) : à lister pour préparer les `keycloak.yaml` et l'inventaire des non liés au premier passage.
4. **Mode d'authentification du client d'accès** — **Décidé le 26/12** : secret client au démarrage, puis clé signée (`private_key_jwt`) à l'étape de durcissement (réponse corrigée par l'utilisateur à 13:15, remplace « clé signée dès le début »).
5. **`keycloak-restrict-client-auth`** : que restreint exactement ce provider (IP ? type de client ?) ; peut-il limiter les clients d'accès au tailnet ?
6. **FGAP v2** — **Décidé le 26/12** : à tester d'abord sur un Keycloak jetable à l'étape 0, décision après essai. Question initiale : accepter le geste manuel supplémentaire à chaque nouveau client géré en échange de la limite de portée de `manage-clients` ?
7. **Deux personnes** pour les actions critiques — **Décidé le 26/12** : non, une personne suffit (confirmation par saisie + ré-authentification récente). Question initiale : utile ou superflu (utilisateur unique) ?
8. **Rétention de l'audit Keycloak** — **Décidé le 26/12** : conservé 2 ans, lisible par l'administrateur Keycloak seul.
9. **Coolify** — **Décidé le 26/12** : on réutilise le jeton du déploiement (risque d'un jeton large assumé). Question initiale : un jeton `write` dédié (nouvelle équipe ou jeton séparé) pour l'écriture des secrets, plutôt que de réutiliser celui du déploiement ?
10. **Suppression d'un client lié à une stack déployée** — **Décidé le 26/12** : avertir seulement (confirmation forte, variable signalée « secret orphelin », pas de blocage). Question initiale : exiger que la ressource Coolify liée soit arrêtée ou que la variable de secret soit vidée au préalable ?
11. **Rotation** — **Décidé le 26/12** : coupure courte acceptée (redéploiement) ; la politique `secret-rotation` reste une piste ultérieure. Question initiale : acceptable avec coupure courte (redéploiement), ou veux-tu la politique `secret-rotation` de Keycloak (à tester) ?
12. **Confirmation par PR** — **Décidé le 26/12** : non, le plan relu et confirmé dans l'interface suffit. Question initiale : certains changements (redirections) doivent-ils passer par une pull request revue avant d'être **plan-ables**, comme Confirmations, ou la relecture du diff dans l'interface suffit-elle ?
13. **Client `deployer`** — **Décidé le 26/12** : oui, création manuelle, client système, sa création manuelle étant documentée dans `KEYCLOAK-ACCES.md` ou le README du deployer, plus dans un `KEYCLOAK-CLIENT.md` (§5.2). Question initiale : le client de connexion à l'interface est système donc non géré par le deployer : accepté (création manuelle, documentée) ?
14. **Mention dans la doc** — **Décidé le 26/12** : les `KEYCLOAK-CLIENT.md` ont vocation à **disparaître** : `keycloak.yaml` devient la seule source de vérité de la configuration d'un client ; ils sont supprimés stack par stack une fois le `keycloak.yaml` complet (rôles et mappers compris) et les liens des README corrigés (pas de suppression maintenant) ; pas de génération de documentation à partir du yaml (remplace la décision précédente « génération plus tard »).
15. **Échec partiel d'une injection multi-ressources** — **Décidé le 26/12** : reprise automatique : en cas d'échec d'écriture d'un secret sur une ressource parmi plusieurs, la tâche **réessaie automatiquement** la ressource en échec (3 tentatives par défaut, délai croissant, dans la même tâche), sans retour arrière sur les ressources déjà écrites ; le secret n'est jamais conservé : il est relu depuis Keycloak à chaque tentative. Si les tentatives échouent, la tâche se termine en échec, la ressource est affichée `divergent` et l'interface propose un bouton « Reprendre » (opérateur Keycloak) qui relance seulement les écritures manquantes ; jamais de reprise en tâche de fond ni par minuteur (rien ne se déclenche hors interface). Question initiale : si l'écriture réussit sur une ressource et échoue sur l'autre, état `divergent` affiché et reprise manuelle, ou retour arrière du secret ?
16. **Nomenclature cible des `client_id`** : à définir plus tard (les noms courts `dozzle`, `wallos` sont évoqués). Les noms actuels restent en vigueur jusque-là, utilisés tels quels dans les `keycloak.yaml` (Annexe A, point 9).

## 14. Tests prévus (à écrire avec les étapes)

- **Domaine** : `classify` (propriété : tout client intégré est `systeme` ; un client `systeme` n'est jamais accepté par le port d'écriture) ; validation du schéma (interdits §5.3, champs inconnus) ; expansion des profils ; diff stable et rédigé.
- **Application (injection partielle)** : faux Coolify qui échoue sur une ressource sur deux : 3 tentatives à délai croissant dans la même tâche, secret relu depuis Keycloak à chaque tentative, aucun retour arrière, état `divergent` et tâche en échec si les tentatives échouent, « Reprendre » relance seulement les écritures manquantes, aucune reprise par minuteur.
- **Application** : faux Keycloak enregistrant tous les appels — jamais d'appel d'écriture sur un client système, jamais plus d'écritures que le plan annoncé, au-delà du seuil, l'application exige la validation supplémentaire et **refuse sans elle** (et la refuse si l'empreinte du plan a changé), plan périmé refusé, mode `lecture` = zéro écriture.
- **Sécurité** : routeur 8081 sans pipelines Keycloak ; origine `github`/`schedule` refusée ; la sortie de l'API, les traces, le rapport, la base et les messages d'erreur ne contiennent aucune valeur de secret (jeu de secrets sentinelles recherché partout) ; audit append-only.
- **Contrat** : Keycloak 26.8.2 en conteneur (CI) : paliers de rôles du §9.2, FGAP v2, 403 sur `/users`, comportement de `manage-clients`.
- **Interface** (Playwright, mocks comme les pages existantes) : onglet Système sans bouton ; non liés : lier/supprimer ; secret jamais dans le DOM ; confirmation par saisie ; au-delà du seuil, second écran récapitulatif + mot de confirmation, sans lesquels le bouton d'application reste inactif.

## 15. Ce qui n'est pas dans cette étude

Groupes, rôles de realm, utilisateurs, fournisseurs d'identité, thèmes, flux d'authentification, événements : hors périmètre. Le realm `master` n'est ni lu ni écrit.

## Annexe A : inventaire des clients trouvés dans cloud-infra (déduit du dépôt, à corriger)

Lecture seule de `cloud-infra` (`src/**`, `KEYCLOAK-CLIENT.md`, `endpoint.md`, `README.md`, `stack.env`, `.env.example`, `compose.yaml`), le 26/12. Aucune valeur de secret relevée, seulement des noms de variables. Ce que le dépôt ne dit pas est marqué « non précisé ».

| # | client_id | Realm | Stack (serveur) | Type | Variables (id / secret / issuer) | Rôles, groupes, mappers requis |
|---|---|---|---|---|---|---|
| 1 | `dozzle-data2-silvain-eu` (ancienne nomenclature, **conservée pour l'instant** ; nom court cible : `dozzle`, confirmé le 26/12) | `Silvain.Eu` | dozzle (data2) | confidentiel, Standard flow | `DOZZLE_AUTH_OIDC_CLIENT_ID`, `DOZZLE_AUTH_OIDC_CLIENT_SECRET`, `DOZZLE_AUTH_OIDC_ISSUER` | rôles de client `viewer`, `download`, `actions`, `shell`, `notifications`, `all` ; attribut `dozzle_filters` via groupes ; mappers Client Roles + User Attribute (ID token) |
| 2 | `garage-ui-data2-silvain-eu` | `Silvain.Eu` | garage (data2) | confidentiel, derrière `traefik-forward-auth` | `PROVIDERS_OIDC_CLIENT_ID` (en dur), `OIDC_CLIENT_SECRET`, `PROVIDERS_OIDC_ISSUER_URL` | scopes `email, profile, openid` |
| 3 | `healthchecks-data2-silvain-eu` | `Silvain.Eu` | healthcheck-io (data2) | confidentiel, `traefik-forward-auth` | `PROVIDERS_OIDC_CLIENT_ID` (en dur), `OIDC_CLIENT_SECRET`, `PROVIDERS_OIDC_ISSUER_URL` | scopes `email, profile, openid` |
| 4 | `paperless-ngx-data-silvain-eu` | `Silvain.Eu` | paperless (data2) | confidentiel, PKCE activé | `client_id` en dur dans `PAPERLESS_SOCIALACCOUNT_PROVIDERS`, `OIDC_CLIENT_SECRET` | aucun rôle précisé |
| 5 | `wallos-git-silvain-eu` (ancienne nomenclature, **conservée pour l'instant** ; nom court cible : `wallos`, confirmé le 26/12) | `Silvain.Eu` | wallos (data2) | confidentiel | `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `OIDC_ISSUER_URL`, `OIDC_*_URL` | redirect `https://wallos.data2.silvain.eu/*` à ajouter (format exact attendu par Wallos) |
| 6 | `ragnamod-Infomaniak-public-cloud` | non précisé | informaniak-discord-bot (data2) | non précisé (secret présent : confidentiel) | `KEYCLOAK_CLIENT_ID`, `KEYCLOAK_CLIENT_SECRET` | non précisés |
| 7 | `deployer` | `Silvain.Eu` | deployer (project) | confidentiel, PKCE S256 | `OIDC_CLIENT_ID`, `OIDC_CLIENT_SECRET`, `OIDC_ISSUER` | groupes `deployer-viewers`, `deployer-admins` ; mapper Group Membership `groups` (ID token) |
| 8 | `hub-git-silvain-eu` | `Silvain.Eu` | hub (project) | public + PKCE (d'après le README du hub : pas de `AUTH_OIDC_SECRET`) | `AUTH_OIDC_ID`, `AUTH_OIDC_ISSUER` | callback `https://hub.silvain.eu/api/auth/callback/oidc` |
| 9 | `bield` | `headScale.silvain.eu` | bield (project) | confidentiel | `BIELD_OIDC_CLIENT_ID`, `BIELD_OIDC_CLIENT_SECRET`, `BIELD_OIDC_ISSUER` | rôles de realm `bield-admin`, `bield-viewers` ; mapper User Realm Role `roles` (ID token) |
| 10 | `heascale-git-silvain-eu` (sic) | `headScale.silvain.eu` | headscale + headplane (project) | non précisé ; **un seul client partagé** par les deux services | `oidc.client_id` dans `headscale.yaml` et `headplane.yaml` (secret non relevé) | redirect headplane `https://headscale.silvain.eu/admin/oidc/callback` ; redirect headscale non précisé |
| 11 | `riftbound-mcp` | `riftbound` | riftbound/mcp (project) | confidentiel | `MCP_CLIENT_ID`, `KEYCLOAK_ISSUER_URI` | audience des mappers = `MCP_RESOURCE_URL` |
| 12 | `riftbound-mcp-assistant` | `riftbound` | riftbound/mcp (project) | public | `MCP_PUBLIC_CLIENT_ID` | audience des mappers = `MCP_RESOURCE_URL` |
| 13 | client du front (valeur non dans le dépôt) | `VITE_KEYCLOAK_REALM` (valeur non dans le dépôt) | riftbound/front (project) | public (valeurs intégrées au front) | `VITE_KEYCLOAK_URL`, `VITE_KEYCLOAK_REALM`, `VITE_KEYCLOAK_CLIENT_ID` | non précisés |
| 14 | client « admin » de l'API (id non précisé) | `riftbound` (d'après le README) | riftbound/api (project) | confidentiel, probablement service account d'administration | `KEYCLOAK_ADMIN_CLIENT_SECRET` | rôles `realm-management` probables |
| 15 | client « batch » (valeur de `BATCH_CLIENT_ID` non dans le dépôt) | non précisé | riftbound/api (project), utilisé par le batch | confidentiel, service account probable | `BATCH_CLIENT_ID`, `BATCH_CLIENT_SECRET` | non précisés |

Hors compose, configurés dans l'application (rien à relever dans le dépôt) : **Immich** (OAuth activé dans l'interface) et **Warpgate** (`warpgate.yaml`, « si utilisé »).

**Total : 15 entrées**, dont 12 avec un `client_id` écrit dans le dépôt (1 à 12) et 3 dont l'identifiant n'y est pas (13, 14, 15).

### Points à confirmer

1. **Realm `riftbound`** (clients 11, 12, 14 ; peut-être 13 et 15) : **couvert** (décidé le 26/12, Q1 : trois realms, un troisième client d'accès à créer dans `riftbound`). Reste à confirmer le realm exact des clients 13 et 15.
2. **Dozzle** : nom court cible `dozzle` (confirmé le 26/12) ; **pour l'instant on garde l'ancien** `dozzle-data2-silvain-eu` (`stack.env` de cloud-infra). Dozzle lit les rôles sur `resource_access.dozzle.roles` : à traiter à la migration.
3. **Wallos** : nom court cible `wallos` (confirmé le 26/12) ; **pour l'instant on garde l'ancien** `wallos-git-silvain-eu` (README de wallos ; le `stack.env` dit déjà `wallos`, à vérifier lequel est réellement dans Keycloak).
4. **Headscale/Headplane** : un seul client `heascale-git-silvain-eu` (faute de frappe probable, mais à vérifier tel quel) pour deux services, donc deux redirect URI ; redirect de headscale non précisé.
5. **`ragnamod-Infomaniak-public-cloud`** : realm et type non précisés (le nom suggère « public » mais un secret est utilisé).
6. **Client du front, client admin et client batch Riftbound** : identifiants hors dépôt. Le client admin (`KEYCLOAK_ADMIN_CLIENT_SECRET`, « probablement système », à confirmer) administre sans doute Keycloak : s'il porte des rôles `realm-management`, il est **système** (§5.2, point 6) et en lecture seule pour le deployer.
7. **Realm de `deployer`, `hub`, `dozzle`, `paperless`** : `Silvain.Eu` déduit des URL d'issuer ; les `KEYCLOAK-CLIENT.md` de dozzle et deployer disent encore « à confirmer ».
8. **Types** (public ou confidentiel, PKCE) et mappers : seuls dozzle, deployer et bield les documentent ; les autres sont déduits des variables.
9. **Ancienne nomenclature** (décidé le 26/12) : les `client_id` actuels (`*-git-silvain-eu`, `*-data2-silvain-eu`, `*-data-silvain-eu`) ne seront pas conservés à terme, mais **sont conservés pour l'instant et utilisés tels quels dans les `keycloak.yaml`** (aucun renommage maintenant). Un renommage ultérieur est un changement de `client_id` : nouveau client puis bascule, jamais un renommage en place.
10. **Redirect URI** de garage, healthchecks, paperless, hub (au-delà du callback), wallos et headscale : non documentées dans des `KEYCLOAK-CLIENT.md` ; à relever dans Keycloak lors de la liaison (étape 1).

## État d'avancement (étapes 1 et 2, 26/12/2026)

Implémenté, sur la branche `keycloak-impl` (rien n'est poussé) :

| Élément | Où |
|---|---|
| Types du fichier central et du `keycloak.yaml` de stack (champs inconnus refusés), `Secret` (Debug/Display rédigés, `zeroize`), rôles Keycloak distincts de `deployer-admins` | `rust/domain/src/keycloak/` |
| `classify` pure (système > attribut > déclaration), liste des clients intégrés codée en dur, `ClientGere` à constructeur privé | `rust/domain/src/keycloak/classify.rs` |
| Port `KeycloakReader` (lecture seule), service d'inventaire et de liaison, pipelines `keycloak-lecture` (lecteur) et `keycloak-lien-brouillon` (opérateur Keycloak), doublures en mémoire | `rust/application/src/keycloak/` |
| Admin REST en lecture (`client_credentials`, jeton court en mémoire), lecture des `keycloak.yaml` du clone (et d'un fichier précis, pour préparer un lien) ; la table `kc_liens` (migration 10) n'est plus utilisée | `rust/adapters/src/keycloak_http.rs`, `keycloak_fs.rs` |
| `GET /api/keycloak`, `/inventaire`, `/liens`, contrôle des droits, pipelines enregistrées sur le répartiteur de l'interface seulement | `rust/web/src/keycloak_api.rs` |
| Page « Keycloak » : realms, onglets Gérés / Non liés / Système (sans bouton), action « Lier » | `web/src/pages/Keycloak.tsx`, `web/src/keycloakApi.ts` |

Variables d'environnement (Coolify, jamais le dépôt) : `DEPLOYER_KEYCLOAK_MODE` (`off`, `lecture` par défaut, `ecriture` : sans effet tant que l'écriture n'existe pas), `DEPLOYER_KEYCLOAK_OPERATOR_GROUPS` (défaut `deployer-keycloak`), `DEPLOYER_KEYCLOAK_ADMIN_GROUPS` (défaut `deployer-keycloak-admin`), `KEYCLOAK_BASE_URL`, `KEYCLOAK_ACCES_<REALM>_CLIENT_ID` (défaut `deployer-acces`) et `KEYCLOAK_ACCES_<REALM>_SECRET`. Procédure de création des clients d'accès : `KEYCLOAK-ACCES.md`.

Décisions prises à l'implémentation (recommandation de l'étude, ou point resté ambigu) :

1. **L'URL de Keycloak ne vient que de `KEYCLOAK_BASE_URL`.** Le `base_url` du fichier central est informatif : un commit sur le dépôt ne doit pas pouvoir rediriger les identifiants d'accès vers une autre adresse (§9.4, pas de SSRF).
2. **Tout client `bearerOnly` est système** (§5.2 dit « bearer-only natif » sans moyen de distinguer un natif d'un autre). Conséquence : le profil `bearer` d'un `keycloak.yaml` ne pourra être géré que si cette règle est assouplie à l'étape 3 (à décider alors).
3. **Un client déclaré mais sans attribut `deployer.managed` est `non_lie`** (candidat à l'adoption, étape 6) ; avec l'attribut mais sans déclaration concordante (absent, realm ou `client_id` différent, doublon) il est `a_examiner`, rangé dans l'onglet Gérés sous « À examiner ».
4. **Les liens sont dans le dépôt, pas en base (décidé le 26/12).** Un client Keycloak est « lié » s'il est déclaré (realm + `client_id`) dans un `keycloak.yaml` ; avec `mode: observe`, `profil` est facultatif et rien n'est jamais écrit dans Keycloak. La classification reste la fonction pure (un client lié en observe reste `non_lie`) ; l'inventaire lui ajoute sa ressource et l'interface l'affiche « lié · observé ». L'assistant « Lier » **prépare** l'entrée (fichier `src/<ressource>/keycloak.yaml`, créé si absent, entrée ajoutée en fin de liste `clients:` sans toucher au reste ni aux commentaires ; refus si `clients:` n'est pas la dernière clé) et la montre avec son diff et deux boutons de copie. **Brouillon et pull request (décidé le 26/12)** : l'ajout va dans un **brouillon regroupant plusieurs liens** (table `kc_lien_drafts`, migration 11, une ligne par fichier, `base` = texte du dépôt au moment de l'ajout ; brouillon obsolète si le fichier change), proposé en **une pull request** `liens-keycloak/…` par la mécanique commune (`ChangeSource` + `ComplianceService` + `PullRequestPublisher`, `DEPLOY_GITHUB_TOKEN`) et la barre « Valider le brouillon » de la page ; tâches `keycloak-lien-brouillon` (ajout), `keycloak-lien-retrait` (retire un fichier du brouillon), `keycloak-lien-pull-request` (opérateur Keycloak) ; `GET /api/keycloak/brouillon`. Rien n'est écrit dans Keycloak. Retirer un lien = retirer l'entrée du fichier.
5. Les droits Keycloak sont vérifiés à l'admission de `POST /api/tasks` : toute pipeline `keycloak-*` inconnue exige l'administrateur Keycloak (refus par défaut). En mode développement local (`DEPLOYER_AUTH_DEV=1`) l'identité fixe a tous les droits Keycloak.
6. Les pipelines n'ont pas de répartiteur séparé : l'écoute GitHub (8081) partage le `RunService` de l'interface, mais les pipelines sont d'audience « interface », donc refusées (`403 non_autorise`) et absentes de `GET /api/pipelines` sur 8081 ; `rust/web/tests/keycloak.rs` le prouve et prouve aussi que les routes `/api/keycloak*` n'existent pas sur cette écoute.
7. Le nom du client d'accès réellement utilisé (`KEYCLOAK_ACCES_<REALM>_CLIENT_ID`) est protégé comme système, même s'il diffère de `client_acces` du fichier central.
8. L'inventaire est gardé en mémoire (dernier résultat de `keycloak-lecture`), pas en base : la table `kc_clients` du §7 n'est pas créée à ce stade (cache reconstructible, sans effet sur les droits).

**Non vérifié** (aucun vrai Keycloak n'est disponible ici ; point de l'étape 0 à valider sur un realm de test avant de passer en production) :

- le palier P0 (`view-clients` seul) suffit à lister les clients et leurs attributs (`GET /admin/realms/<realm>/clients`) ; l'adaptateur n'a été testé que contre un faux serveur ;
- la lecture des rôles du compte de service avec `view-clients` seul : `service_realm_management` reste `None` (règle §5.2 point 6 non appliquée) ;
- la version de Keycloak n'est pas lue (`/admin/serverinfo` demande davantage de droits) ;
- FGAP v2 sur 26.8, le provider `keycloak-restrict-client-auth`, la politique `secret-rotation` : non essayés (étapes 0 et 7).

Reste à faire : étape 3 (schéma JSON, `valider-keycloak`, plan sans écriture), 4 (écriture, audit append-only), 5 (secrets vers Coolify), 6 (adoption, suppression), 7 (durcissement), puis la migration des `KEYCLOAK-CLIENT.md` de cloud-infra vers des `keycloak.yaml`.

## État d'avancement (étape 3, 26/12/2026)

Fait : validation pure du dépôt (`deployer_domain::keycloak::valider_depot` : unicité des `id` et `(realm, client_id)`, realms couverts, clients système refusés, ressources du catalogue, informations d'injection connues, `secret` refusé sur un client public, doublons de variable par ressource, liste noire de `representation`, `mode: observe` qui ne gère rien) ; commande `deployer-web valider-keycloak [fichiers…] [--racine dir] [--central f]` (sans réseau ; vérifiée sur le vrai cloud-infra : 5 fichiers, 0 erreur) ; schéma JSON `docs/schemas/keycloak-stack.schema.json` ; plan **sans écriture** (`planifier`, pur : créer / mettre à jour / conforme / adoption requise / refusé, écarts de champs, empreinte sha-256 des lignes canoniques sans heure ni secret, validité 15 min) ; tâche `keycloak-plan` (opérateur Keycloak), `GET /api/keycloak/plan`, panneau « Plan » de la page.

Décisions et limites :
1. Le plan compare `publicClient`, `bearerOnly`, `redirectUris` et les rôles de client déclarés. Il ne compare jamais `serviceAccountsEnabled`, dont la gestion est manuelle.
2. Une ressource à trois composants (`project/headscale/headplane`) est admise ; le chargeur du clone parcourt `src/` récursivement (jusqu'à 4 niveaux sous `src/<serveur>`, dossiers cachés et fichier central exclus, liens symboliques non suivis) : `src/data2/backups/zerobyte/keycloak.yaml` est lu, et sa ressource est son dossier (`data2/backups/zerobyte`). Avant le 26/12 le chargeur ne lisait que `src/<serveur>/<stack>/` : ce fichier était ignoré sans erreur et le client Zerobyte apparaissait « non lié ». Un fichier illisible est toujours rapporté (« chemin : raison »), jamais ignoré. Les dossiers `config/` (fichier central, définitions de clusters) ne sont jamais des stacks. **Ressource Coolify d'une ressource `serveur/stack[/sous-stack]`** : le `.coolify.yaml` du dossier lui-même (clé `.`), sinon celui du dossier parent (clé = dernier segment : `project/headscale/headplane` → `src/project/headscale/.coolify.yaml`, clé `headplane` ; `data2/backups/zerobyte` → `src/data2/backups/.coolify.yaml`, clé `zerobyte`). Si un `.coolify.yaml` existe mais ne désigne pas la ressource, la raison « non vérifiable » dit « ressource Coolify ambiguë » avec les ressources du fichier et les chemins cherchés ; sans aucun fichier : « aucun .coolify.yaml » + les deux chemins cherchés.
3. Le contrôle « nom de variable présent dans le compose / `stack.env` de la ressource » (§6.5) n'est pas encore fait.
4. Le plan est gardé en mémoire (dernier seulement) ; il n'est pas encore persisté (`kc_plans`, étape 4).

## État d'avancement (étape 4, 26/12/2026)

Fait, **testé contre des doublures seulement** (aucun vrai Keycloak n'a été écrit) : application d'un plan (`KeycloakService::appliquer`, tâche `keycloak-application`, opérateur Keycloak) ; port d'écriture `KeycloakWriter` qui n'accepte que `ClientGere` (par `classify`) et `ClientACreer` (par `a_creer` : client absent et non protégé) ; écrivain HTTP (`POST` création sans secret avec `deployer.managed`, `deployer.id`, PKCE S256 pour les profils web ; `PUT` qui relit la représentation complète, ne change que les champs voulus et ne renvoie jamais le `secret` lu), vérifié sur un faux serveur ; audit `kc_audit` (migration 12) : triggers qui refusent `UPDATE`/`DELETE`, chaînage sha-256, vérification de la chaîne ; `GET /api/keycloak/audit` réservé à l'administrateur Keycloak ; panneau Plan : bouton « Appliquer » (mode écriture seulement, saisie des 8 premiers caractères de l'empreinte, case « confirmation forte » au-delà de 10 changements).

Garde-fous de `appliquer`, dans l'ordre : mode `ecriture` (défaut `lecture` : refus) → plan connu par son empreinte → non expiré (15 min) → jamais appliqué → **recalcul à l'instant, empreinte identique** (sinon `plan_perime`, le nouveau plan est gardé pour relecture) → seuil (`validation_supplementaire.clients_modifies_plus_de`, défaut 10) sans confirmation forte = refus → audit « tentative » → **relecture et reclassement du client avant chaque écriture** → écriture → audit « ok » ou « echec » ; le premier échec arrête tout, le plan n'est pas consommé (le recalcul suivant dit ce qui reste).

Décisions et limites :
1. Rôle inscrit à l'audit : « operateur-keycloak » (la pipeline ne connaît pas le rôle exact, contrôlé à l'admission) ; l'adresse IP et `run_id` ne sont pas encore journalisés.
2. `kc_plans` (persistance des plans) n'est pas créée : le dernier plan vit en mémoire ; un redémarrage l'invalide (il faut recalculer, ce qui est le comportement sûr).
3. Pas de suppression, pas de rôles de client ni de mappers (le plan ne les compare pas encore) : étapes suivantes.
4. **Non vérifié** : comportement de Keycloak 26.8 sur `POST`/`PUT` (champs refusés, `attributes` fusionnés ou remplacés, PKCE) — à vérifier dans un Keycloak jetable (étape 0 de l'étude) avant tout `DEPLOYER_KEYCLOAK_MODE=ecriture` ; et le palier d'écriture (`manage-clients`) n'est pas accordé au client d'accès actuel de façon voulue (voir §9).


## État d'avancement (étape 5, 26/12/2026)

Fait, **testé contre des doublures seulement** : cibles d'injection (`cibles`) et valeurs non confidentielles (`valeur_information` : issuer, realm, URL OIDC, redirection, audience) calculées depuis le fichier central, jamais depuis une saisie (liste d'informations alignée sur §6.6 ; le schéma JSON aussi) ; ports `KeycloakSecrets` (secret d'un `ClientGere` seulement ; implémenté par `HttpKeycloak`, testé sur faux serveur) et `CoolifyVariables` (`etat`, `ecrire` : aucune méthode ne renvoie une valeur) ; `KeycloakService::etat_variables` (`ok` / `divergent` / `absent`, sans valeur ; `GET /api/keycloak/variables`) et `injecter_variables` (tâche `keycloak-injection`, opérateur, mode `ecriture`) : 3 essais par variable avec délai croissant, secret **relu dans Keycloak à chaque essai** et jamais gardé, audit sans valeur (cible et type d'information seulement), arrêt au premier échec définitif sans retour arrière, reprise = relancer la tâche (n'écrit que ce qui manque).

**Adaptateur Coolify d'écriture** (`CoolifyEnvs`, monté dans le binaire) : la ressource (`data2/dozzle`) est résolue par son `.coolify.yaml` (équipe, uuid, type `application` ou `service`), avec le jeton `COOLIFY_<ÉQUIPE>_URL/_TOKEN` du déploiement ; lecture de `…/envs`, `POST` si la variable n'existe pas (hors `is_preview`), sinon `PATCH`, corps `{key, value, is_preview:false, is_literal:true, is_runtime:true, is_buildtime:false}` ; seules les variables de la ressource sont touchées, jamais de redéploiement ; l'erreur ne contient jamais le jeton. Testé **uniquement sur un faux serveur local**. **Non vérifié contre un vrai Coolify** : les noms exacts des champs (`is_runtime`/`is_buildtime` selon la version), le routage `PATCH` sans uuid de variable, le comportement des services Compose. `is_shown_once` n'est volontairement pas posé (Coolify ne renverrait plus la valeur : l'état ok/divergent deviendrait inobservable) ; le secret est donc lisible dans Coolify par qui y a accès, ce qui diffère de §6.6 (« marquée secrète ») : **décision à confirmer**.

Interface : sur la page d'un realm, chaque carte de client lié affiche ses variables et leur état (`ok` / `divergent` / `absent`, jamais de valeur) ; bandeau « Reprendre » (mode `ecriture` et droit opérateur) qui relance `keycloak-injection`.

## État d'avancement (étape 6, 26/12/2026)

Fait, **testé sur doublures seulement** : adoption (`keycloak-adoption`, **administrateur Keycloak**, mode `ecriture`) — seul un client vivant, non protégé et **non marqué**, ayant une déclaration gérée (pas `observe`), est adopté (`ClientAAdopter`, construit uniquement par `a_adopter`) ; le deployer relit le client, pose `deployer.managed` / `deployer.id`, aligne les champs voulus (`PUT` après relecture, `secret` jamais renvoyé) ; un client déjà marqué autrement reste « à examiner ». Suppression (`keycloak-suppression`, administrateur, mode `ecriture`) — seul un client **marqué par le deployer et absent de toute déclaration** est supprimable (`ClientASupprimer`, construit uniquement par `a_supprimer`), avec **confirmation = `client_id` retapé** ; refus pour un client protégé, encore déclaré ou non marqué. Les deux sont journalisées (tentative puis résultat) dans l'audit chaîné et relisent le client juste avant d'écrire.

Pas encore fait : boutons d'adoption et de suppression dans les cartes (le bouton de suppression y reste désactivé), nouvelle authentification de l'administrateur avant ces actions (§8.4), seuils par jour. **Non vérifié** : `DELETE`/`PUT` contre un vrai Keycloak 26.8.

### Correctif : « la variable n'existe pas » alors qu'elle existe dans Coolify (26/12/2026)

Cause : `etat_variables` laissait l'état à « absent » **sans interroger Coolify** dès que la valeur voulue n'était pas calculable (secret Keycloak illisible — client d'accès sans `manage-clients` — ou mode `lecture`), et traduisait une erreur de lecture Coolify en « divergent ». Corrigé : cinq états distincts — `ok` (présente et identique), `divergent` (présente et différente), `absent` (absente de la ressource interrogée, avec motif : seulement en « preview », autre casse, ou N variables lues), `illisible` (présente mais Coolify masque la valeur : `read:sensitive` manquant, `is_shown_once`), `non_verifiable` (valeur voulue non calculable ou lecture Coolify en erreur) ; la présence est constatée même sans valeur voulue ; les doublons build/runtime/preview sont gérés ; chaque ligne porte la ressource Coolify interrogée (équipe, uuid, type, nom) et un motif, affichés sur la carte, jamais une valeur. « Reprendre » ne réécrit que `absent` et `divergent`. Le contrôle de présence du compose/`stack.env` (§6.5) n'est pas implémenté : il ne repose donc sur aucune lecture Coolify. **Non vérifié** : la forme réelle de la réponse d'un vrai Coolify (testée sur la forme documentée).

## État d'avancement (étape 7, 26/12/2026)

Durcissement en place (acquis des étapes 4 à 6, tous testés) : écriture refusée par défaut (mode `lecture`) ; types d'écriture dédiés (`ClientGere`, `ClientACreer`, `ClientAAdopter`, `ClientASupprimer`) qui rendent impossible, à la compilation, d'écrire sur un client système, non lié ou à examiner ; relecture avant chaque écriture ; plan à usage unique, expirant, recalculé à l'application ; audit append-only chaîné (triggers SQL + vérification de chaîne exposée à l'administrateur) ; secrets en `Secret` (sans `Serialize`, ni `Debug` en clair), relus à chaque essai, absents de l'audit, des états, des erreurs et des rapports (tests de non-fuite avec valeurs sentinelles sur l'écrivain HTTP, l'injection, l'audit et les états).

**Ajouts ultérieurs (26/12/2026, doublures seulement)** : boutons « Adopter » / « Supprimer » sur les cartes, avec assistant en pleine page (administrateur, mode `ecriture`, `client_id` retapé pour supprimer ; désactivés avec explication sinon) ; **ré-authentification récente** avant adoption et suppression (`DEPLOYER_KEYCLOAK_REAUTH_MINUTES`, 10 par défaut ; au-delà `403 validation_supplementaire_requise` et bouton « Se reconnecter » → `/auth/login?reauth=1`, qui force `prompt=login&max_age=0` ; l'âge est celui de la session, jamais prolongée ; sans OIDC (développement local) la connexion est jugée récente) ; **persistance du dernier plan** (`kc_plans`, migration 13, une ligne : le plan et l'état « appliqué » survivent à un redémarrage, un plan expiré reste expiré) ; **plafond journalier** (`validation_supplementaire.ecritures_par_jour`, 50 par défaut, sur 24 h glissantes : au-delà, confirmation forte, jamais un blocage) ; **indicateur de dérive** (`GET /api/keycloak/derive`, bandeau « N écarts avec le dépôt » sur la page des realms, lecture seule, aucune notification externe, ne remplace pas le plan mémorisé).

**Non fait** : authentification `private_key_jwt` du client d'accès (changer la méthode touche la configuration des clients Keycloak) ; tests de mutation automatisés (outil non installé) ; notification externe des dérives. **Non vérifié** : le comportement réel de `prompt=login` / `max_age=0` chez Keycloak (la requête est construite et testée, pas jouée contre un fournisseur), et l'interface des assistants dans un navigateur. **À vérifier avant `DEPLOYER_KEYCLOAK_MODE=ecriture`** : un Keycloak jetable (comportement de `POST`/`PUT`/`DELETE`), l'API Coolify réelle (forme des variables, `is_shown_once`), et les droits du client d'accès (`manage-clients` seulement dans les realms voulus).


## §8 (complément) — Plan sélectif et assistant (26/12/2026)

**Application sélective.** Chaque ligne du plan qui écrit (créer, mettre à jour) et chaque variable à injecter a une case à cocher. L'application envoie l'empreinte du **plan complet** et la liste des identifiants cochés (`realm/client_id` pour les clients, `ressource:variable` pour les variables) ; le serveur recalcule le plan, compare l'empreinte, puis n'écrit **que** ces lignes. Une ligne inconnue, refusée, conforme ou d'adoption, ou une sélection vide, est un `400 selection_invalide` et rien n'est écrit. Les seuils (10 changements, plafond journalier) comptent les lignes **sélectionnées**. L'audit garde, dans l'entrée de début, le plan (empreinte), les lignes choisies **et** les lignes non choisies. Après une application partielle, le plan est recalculé et mémorisé : il ne contient plus que les lignes restantes (nouvelle empreinte et nouvelle expiration de 15 minutes) ; l'ancien plan est consommé.

**Décisions.** (1) Les lignes « adoption requise » ne s'appliquent pas par ce plan : l'adoption exige l'administrateur et une connexion récente, elle garde son assistant ; la carte l'explique. (2) Les variables d'un client **à créer** sont cochables : cocher la variable coche la création, décocher la création décoche les variables ; l'interface applique la création, puis l'injection (le secret n'est lisible qu'une fois le client créé). Les variables d'un client à adopter sont désactivées. (3) Mode `lecture` : la sélection est possible, l'application est refusée avec explication.

**Assistant en pleine page** (aucune modale pour le flux) : 1 Choisir (cartes par client avec l'icône de la ressource, badge de l'action, cases, « tout / rien », compteur « N sur M », lignes refusées ou conformes grisées avec la raison) › 2 Vérifications (mode, droits, péremption avec compte à rebours, seuil, dépendances, avertissements) › 3 Récapitulatif (sera fait / ne sera pas fait, impact par ressource Coolify sans valeur, confirmation par les 8 premiers caractères de l'empreinte, confirmation forte au-delà du seuil) › 4 Résultat (par ligne : appliquée, échouée avec motif, ignorée ; lien vers la ressource ; « Reprendre » recalcule le plan). L'icône « i » de chaque carte ouvre la **seule modale** (`<dialog>` natif : focus piégé, Échap, `aria-labelledby`) : champ par champ avant → après (URI ajoutées et retirées), pourquoi la ligne existe (déclaration, fichier, écart), ce qui ne changera pas, risque et réversibilité, variables Coolify concernées (nom, ressource, équipe, uuid), règle qui refuse. Aucune valeur de variable ni de secret n'est jamais affichée.

**Non vérifié** : le parcours dans un vrai navigateur contre un vrai serveur (captures faites avec des réponses simulées), et les rôles/mappers que le plan ne compare pas encore.


## §6/§8 (complément) — Le lien reprend toute la configuration du client (26/12/2026)

Lier un client (assistant « Lier », tâche `keycloak-lien-brouillon`) ne produit plus une entrée minimale : le deployer lit la **représentation complète** du client (`GET /admin/realms/{realm}/clients/{id}` et ses rôles de client) et en constitue l'entrée du `keycloak.yaml`, **toujours en `mode: observe`**. Le fichier porte alors toute la configuration : en passant plus tard le client en géré (retrait de `mode: observe`), l'adoption n'écrase rien. Tant que le mode est `observe`, aucune de ces rubriques n'est écrite dans Keycloak.

**Ce qui est repris.** `nom` ; `profil` **déduit** (`bearerOnly` → `bearer` ; `publicClient` → `spa-public-pkce` ; compte de service sans flux standard → `service` ; sinon `web-confidentiel`) ; `urls.racine` déduite (rootUrl, sinon baseUrl, sinon origine de la première redirection), redirections en chemins relatifs quand elles dérivent de la racine, `deconnexion` (attribut `post.logout.redirect.uris`), `origines`, `hotes_supplementaires` pour les hôtes qui sortent de la racine ; `roles.client` ; `mappers` en **forme abrégée** quand toutes les clés de configuration se traduisent exactement (groupes, roles-realm, roles-client, attribut, audience ; chaque mapper garde son `name`), sinon en forme `complet` ; et dans `representation` : description, `enabled`, `consentRequired`, `frontchannelLogout`, `fullScopeAllowed`, `alwaysDisplayInConsole`, `clientAuthenticatorType`, scopes par défaut et optionnels, flux qui diffèrent du profil, `baseUrl` / `adminUrl` / `webOrigins` qui ne dérivent pas de la racine, et **tous les attributs non sensibles** (durées de jeton, etc.).

**Jamais repris.** `secret`, `registrationAccessToken` (retirés dès la lecture par l'adaptateur, puis écartés une seconde fois par la reprise), identifiant interne, tout attribut dont le nom contient secret, private, password, keystore ou registration, `authorizationSettings`, services d'autorisation et activation du compte de service (gérée manuellement et conservée lors des mises à jour).

**Rapport.** Chaque morceau est marqué **déduit**, **repris** ou **non repris** (avec le motif) ; les champs inconnus de Keycloak sont nommés (jamais leur valeur) dans « autres champs ». Non repris aujourd'hui, et dit comme tel : scope mappings et rôles du compte de service (non lus), composition des rôles composites, descriptions des rôles, PKCE absent alors que le profil l'exige, client non OpenID Connect (SAML : identité et nom seulement).

**Validation.** L'entrée est insérée dans le fichier tel qu'il serait, puis validée comme le fait la planification (`valider_depot`). En cas d'échec ou de lecture détaillée impossible (droits, indisponibilité), l'entrée retombe sur l'identité seule et le rapport en donne le motif : jamais une entrée invalide.

**Validateur.** En `mode: observe`, `profil`, `urls`, `mappers`, `roles` et `representation` sont désormais admis (état de référence, jamais écrit) ; restent refusés `injection`, `rotation` et `prerequis` (ils écriraient ailleurs), et la liste noire de `representation`.

**Interface.** L'étape « Récapitulatif » de l'assistant appelle la même tâche avec `apercu: true` (rien n'est mis au brouillon) : l'entrée complète et le rapport (sections repliables déduit / repris / non repris) sont montrés avant l'ajout, puis de nouveau dans le résultat.

**Non vérifié.** La lecture détaillée contre un vrai Keycloak (testée contre un faux serveur HTTP local) ; les droits nécessaires à la lecture des rôles de client ; la forme exacte des mappers réels du realm.


## Classification : `headscale-realm-keycloak` et règle « redirige vers Keycloak » (26/12/2026)

`headscale-realm-keycloak` est ajouté à `systeme:` du fichier central de cloud-infra (il ne finit pas par `-realm` : la règle codée en dur ne le couvrait pas). Règle générale ajoutée en §5.2, point 7. À savoir : la règle repose sur `KEYCLOAK_BASE_URL` seul (pas sur `base_url` du fichier central) ; les port et schéma ne sont pas comparés, par prudence, un client dont une URL vise cet hôte est protégé quel que soit le port.
