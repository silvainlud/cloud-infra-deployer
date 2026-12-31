# Droits par section et par périmètre

> **Statut : implémentation complète côté code, inactive par défaut** (réglage
> `DEPLOYER_DROITS_MODELE`, voir `DROITS-INVENTAIRE.md` et `DROITS-BASCULE.md`).
> Faits : domaine (catalogue, périmètres, claim, décision, résolution,
> délégation), application côté serveur de toutes les routes et tâches de
> l'interface (extracteur unique `Access`, routes et tâches non classées
> refusées, test de couverture), filtrage des exécutions, du diagramme, de
> Keycloak, des clusters, des images Docker, step-up migré, synchronisation
> des rôles et des groupes par défaut, adaptateur et API de gestion des
> groupes (membres gérés dans Keycloak), aperçu des stacks, filtrage de la
> navigation, mapper Java (`keycloak-extension/`, non validé sur un Keycloak
> réel). Restent refusées : le retour arrière de déploiement (écoute GitHub).
> À faire : validation sur un Keycloak et un Coolify réels, puis bascule
> (l'ancien modèle n'est retiré qu'après validation par le propriétaire).
> Les noms de droits et de groupes ci-dessous sont proposés et ne correspondent
> pas encore à une configuration Keycloak existante. Les droits peuvent varier
> selon le périmètre d'une même personne. L'interface doit proposer deux
> profils génériques, Lecteur et Opérateur, et permettre à un administrateur
> de créer des groupes personnalisés nommés. Le périmètre correspond
> exactement au nom de la stack principale dans cloud-infra, jamais à celui
> d'une sous-stack. Des stacks principales de même nom sur plusieurs serveurs
> appartiennent au même périmètre. Un mapper Keycloak personnalisé transmettra
> les droits associés à chaque périmètre dans le jeton.

## 1. Objectif

Donner à chaque utilisateur les seules fonctionnalités dont il a besoin et
limiter, lorsque c'est pertinent, les données et les actions aux ressources de
ses périmètres. Par exemple, une personne disposant de tous les droits
fonctionnels mais du seul périmètre `losc` ne voit dans les sections
périmétrées que les éléments autorisés pour `losc`.

Cette spécification concerne les utilisateurs de l'interface et ses API. Elle
ne remplace pas les autorisations des appels GitHub Actions, ni les droits des
comptes techniques utilisés par le deployer auprès de Coolify ou de Keycloak.

## 2. Situation actuelle

- L'identité reçue contient des groupes Keycloak. La politique générale les
  convertit en un rôle unique `viewer` ou `operator` ; `operator` gagne si les
  deux groupes sont présents. Par défaut, les groupes correspondants sont
  `deployer-viewers` et `deployer-admins`. Le nom de ce dernier ne signifie
  pas aujourd'hui que le modèle possède un rôle général `admin` distinct.
- Keycloak dispose en plus de ses propres groupes opérateur et administrateur
  (`deployer-keycloak` et `deployer-keycloak-admin` par défaut), distincts de
  `deployer-admins`. Les clusters ont également des contrôles spécifiques.
- Les données nécessaires aux différentes pages proviennent de plusieurs
  sources. La résolution automatique d'un objet vers sa stack principale
  cloud-infra reste à étudier ; un alias, un client Keycloak ou un cluster ne
  portent pas nécessairement eux-mêmes le nom de cette stack.

Voir [l'identité et la politique actuelles](../../rust/domain/src/identity.rs),
[les accès Keycloak](KEYCLOAK-ACCES.md) et
[la spécification des clusters](CLUSTERS-REDEMARRAGE.md).

## 3. Modèle proposé

### 3.1 Deux dimensions indépendantes

Une autorisation résulte de la combinaison :

1. d'une **permission**, qui décrit une action : `applications.read` par
   exemple ;
2. pour une permission périmétrée, d'un **groupe Keycloak** auquel appartient
   l'utilisateur, portant à la fois cette permission et un attribut de
   périmètre, ainsi que d'une association fiable de l'objet à ce périmètre.

Les permissions de chaque groupe s'appliquent uniquement au périmètre indiqué
sur ce groupe. Elles s'additionnent **sans produit croisé** : appartenir à un
groupe opérateur `losc` et à un groupe lecteur `autre` donne les droits
d'opérateur sur `losc`, mais uniquement ceux de lecteur sur `autre`.

Un droit global ne dépend pas du périmètre. Il n'accorde pas implicitement
l'accès global aux données des sections périmétrées. Un administrateur limité
à `losc` conserve donc ce filtre dans ces sections.

### 3.2 Périmètres

- Le périmètre est le **nom exact de la stack principale** dans cloud-infra :
  pour une stack nommée `losc`, l'attribut Keycloak est `losc`. La structure
  de confiance du dépôt permet de distinguer stack principale et sous-stack ;
  une sous-stack nommée `api` ou `front` ne définit jamais un périmètre. La
  correspondance ne repose ni sur un préfixe, ni sur un nom approchant.
- Le deployer rattache automatiquement une ressource à sa stack principale au
  moyen de relations fiables issues de cloud-infra. Aucun tableau manuel
  ressource-vers-périmètre n'est nécessaire lorsque ces relations permettent
  une résolution certaine. Les parcours exacts par type d'objet restent à
  vérifier.
- Les stacks principales de même nom sur plusieurs serveurs appartiennent au
  même périmètre. Ainsi `project/losc/api` et `data2/losc/front` relèvent
  tous deux de `losc` : un utilisateur autorisé sur `losc` peut accéder aux
  deux selon ses permissions. Le serveur reste nécessaire pour identifier
  précisément chaque ressource, sans faire partie du nom du périmètre.
- Une ressource peut appartenir à plusieurs périmètres. En lecture, une
  intersection non vide suffit uniquement pour les informations pouvant
  être affichées sans révéler celles des autres périmètres. Si une telle vue
  partielle n'est pas possible, la ressource partagée reste masquée. Les
  relations doivent permettre d'identifier de manière fiable toutes les
  stacks concernées.
- Pour une **écriture**, une intersection ne suffit pas nécessairement :
  l'action peut affecter d'autres périmètres. N'autoriser une action que si
  tous les objets et périmètres effectivement affectés sont autorisés et si
  leur ensemble peut être déterminé. Sinon, refuser et expliquer sans exposer
  de données interdites. Pas de filtrage silencieux d'une opération globale.
- Une affectation explicite d'une permission ou d'un profil au périmètre
  spécial `tous` l'applique à tous les périmètres, sous réserve des autres
  garde-fous. Elle est distincte du rôle administrateur et ne doit jamais être
  déduite d'une liste vide ou d'une erreur de configuration. Les objets non
  résolus sont exclus, y compris avec `tous`.
- Il n'y a pas d'héritage automatique entre périmètres. Les changements de
  nom de stack ou de relations dans cloud-infra et leurs effets sur les accès
  doivent être traçables. Un renommage ne met pas automatiquement à jour les
  attributs des groupes Keycloak : son traitement reste à définir.

### 3.3 Règle de décision

Pour une action périmétrée : **session valide ET affectation de la permission
sur le périmètre de la ressource résolue ET garde-fous propres à l'action**.
Pour une écriture affectant plusieurs périmètres, la permission d'écriture
doit être affectée sur chacun d'eux. Les modes
lecture/écriture, protections des clients système, validations, exclusions et
ré-authentifications existants restent applicables : le nouveau droit ne les
assouplit pas.

Pour une action globale : session valide, permission globale et garde-fous
propres à l'action. Aucune permission n'est accordée par défaut si les données
d'autorisation nécessaires sont absentes, invalides ou non reconnues ;
l'absence de périmètre ne signifie jamais « tous ».

## 4. Catalogue proposé de permissions

Les droits de lecture et d'action sont distincts. Un droit d'action implique
le droit de lecture de sa section, mais ne rend pas les autres actions
possibles. Les noms précis restent à valider avant de devenir un contrat.

| Section | Permission de consultation | Permission d'action | Portée et remarques |
|---|---|---|---|
| Documentation | Aucune permission fonctionnelle | — | Accessible à tous les utilisateurs connectés, indépendamment du périmètre ; accès sans authentification interdit. |
| Applications | `applications.read` | `applications.operate` | Périmétré : applications, détails et opérations autorisées. |
| Pipelines | `admin.pipelines` | `admin.pipelines` | Global, réservé au profil administrateur. Les lancements conservent leurs contrôles métier et, s'ils affectent des ressources, leurs contrôles de périmètre. |
| Exécutions | `executions.read` | `executions.operate` | Périmétré : statut, détail, journaux, résultats et opérations éventuelles ; une exécution globale ou d'impact inconnu n'est pas visible par défaut. |
| Sauvegardes | `backups.read` | `backups.operate` | Périmétré par ressource sauvegardée ; une synchronisation globale n'est pas accordée si son impact dépasse les droits. |
| Traefik | `admin.traefik` | `admin.traefik` | Global, réservé au profil administrateur ; garder les validations spécifiques aux changements. |
| Diagramme | `diagram.read` | — | Périmétré : nœuds, métadonnées et liens visibles seulement selon les règles de la section 5. |
| Keycloak | `keycloak.read` | `keycloak.operate`, `keycloak.admin` | Droits spécifiques et périmétrés. `operate` implique `read` ; `admin` implique les deux. Les actions exactes et protections existantes restent à inventorier. |
| Clusters | `clusters.read` | `clusters.operate` | Périmétré ; redémarrage soumis en plus aux restrictions propres à chaque cluster. |
| Liens Coolify | `coolify-links.read` | `coolify-links.write` | Global, indépendant du périmètre ; accès réservé à ces droits spécifiques. |
| Confirmations | `confirmations.read` | `confirmations.write` | Global, indépendant du périmètre ; accès réservé à ces droits spécifiques. |
| Images Docker | `docker-images.read` | `docker-images.operate` | Périmétré par utilisation de l'image, pas seulement par nom d'image. Les actions futures nécessitent aussi leurs garde-fous propres. |
| Crons | `crons.read` | `crons.operate` | Périmétrage par ressource et refus des opérations d'impact global indéterminé. |
| Gestion des accès | `access.manage` | `access.manage` | Droit spécifique global pour gérer à la demande la définition des groupes (les membres s'affectent dans Keycloak), distinct des droits fonctionnels et soumis aux restrictions de délégation. |

`admin.pipelines` et `admin.traefik` sont explicitement réservés à
l'administration ; les profils non administrateurs ne les contiennent pas.
Le détail entre consultation et action sur ces deux sections pourra être affiné
si nécessaire. Les opérations associées aux actions ci-dessus doivent être
inventoriées avant leur mise en œuvre ; une action non classée est refusée.

Le tableau de bord, les notifications, les recherches, les compteurs, les
exports et les liens ne constituent pas une exception : ils ne montrent que les
informations que l'utilisateur peut obtenir dans les sections concernées.

## 5. Résolution et cas particuliers

Le nom de la stack **principale** fournit le périmètre, mais pas nécessairement
le lien entre une ressource externe et sa stack. La vérification de
cloud-infra à la révision
[`a377855`](https://github.com/silvainlud/cloud-infra/tree/a377855441324cb2469b81689f3b61c6c0b41914)
confirme la structure `src/<serveur>/<stack>/` et l'existence de familles de
sous-stacks. Par exemple, `src/project/losc` contient `api`, `front` et un
`.coolify.yaml` commun : les deux sous-stacks relèvent donc de `losc`.
Voir le [README cloud-infra](https://github.com/silvainlud/cloud-infra/blob/a377855441324cb2469b81689f3b61c6c0b41914/README.md)
et le [guide des liaisons Coolify](https://github.com/silvainlud/cloud-infra/blob/a377855441324cb2469b81689f3b61c6c0b41914/docs/coolify-lien.md).

Les relations vérifiées ci-dessous donnent les voies de résolution à utiliser.
Elles ne démontrent pas que tous les objets existants sont liés ni que le
filtrage par périmètre est déjà implémenté :

- **Applications** : les fichiers `.coolify.yaml` associent les ressources
  Coolify aux chemins des stacks ; un fichier à la racine peut contenir les
  liaisons des sous-stacks. L'alias dans `ressources.yaml` référence notamment
  un serveur et un UUID : sa résolution vers le catalogue doit passer par la
  liaison fiable, sans déduire le périmètre de l'alias ou d'un nom fourni par
  le navigateur. Les références manquantes ou conflictuelles sont non résolues.
- **Sauvegardes** : les jobs de
  [`jobs.yaml`](https://github.com/silvainlud/cloud-infra/blob/a377855441324cb2469b81689f3b61c6c0b41914/src/data2/backups/jobs.yaml)
  contiennent par exemple `data2/keycloak/database#postgres` et
  `project/keycloak/database#postgres` ; dans les deux cas, la stack principale
  est `keycloak`. Vérifier les autres formes de source et les sauvegardes
  découvertes sans job lié.
- **Clients Keycloak** : les déclarations `keycloak.yaml` se trouvent dans les
  dossiers de stack, parfois de sous-stack, et certaines contiennent des
  références `injection.ressource`. Par exemple,
  [`data2/dozzle/keycloak.yaml`](https://github.com/silvainlud/cloud-infra/blob/a377855441324cb2469b81689f3b61c6c0b41914/src/data2/dozzle/keycloak.yaml)
  référence `data2/dozzle`. Utiliser les déclarations et liaisons fiables,
  notamment l'identité du realm et du client ; un client observé sans
  rattachement exploitable reste non résolu.
- **Clusters** : la
  [définition du cluster Keycloak](https://github.com/silvainlud/cloud-infra/blob/a377855441324cb2469b81689f3b61c6c0b41914/src/project/deployer/config/clusters/keycloak.yaml)
  référence les membres `data2/keycloak/...` et `project/keycloak/...`.
  Leurs deux stacks principales donnent le même périmètre `keycloak`.

L'implémentation devra vérifier chaque forme de relation et son identité
technique avant de l'utiliser, et traiter l'absence ou le conflit selon la
règle des objets non résolus. Autres cas :

- **Crons** : résoudre la ressource liée vers la stack principale. Un job
  partagé ou une synchronisation globale doit passer le contrôle de tous ses
  impacts.
- **Exécutions** : conserver les références fiables des objets et périmètres
  affectés au lancement, y compris pour les tâches asynchrones. Une tâche
  multi-périmètre n'est visible que si tous ses impacts sont autorisés ; ses
  journaux et résultats suivent la même règle. Tout l'historique existant des
  exécutions sera supprimé à la bascule selon la section 8.
- **Diagramme** : n'afficher un lien que si ses deux extrémités sont visibles ;
  retirer les étiquettes, totaux et métadonnées qui révéleraient un objet
  masqué. Ne pas remplacer un nœud caché par un nom ou un lien révélateur.
- **Keycloak** : retrouver les stacks principales associées à chaque client
  par les liens fiables existants ; un realm entier ne devient pas visible
  parce qu'il contient un client autorisé. Les clients système conservent
  leurs protections. Les clients non liés sont exclus par défaut.
- **Clusters** : rattacher le cluster et ses membres. La lecture ne doit pas
  exposer de membre hors périmètre ; une opération sur plusieurs membres exige
  l'autorisation sur tous ses impacts, même si l'interface n'en affiche qu'un.
- **Images Docker** : filtrer chaque utilisation par sa ressource. Une image
  utilisée par deux périmètres peut apparaître pour chacun, sans divulguer les
  autres utilisations, totaux ou résultats associés à des ressources cachées.
- **Liens Coolify et confirmations** : leur droit global donne accès à leurs
  propres données globales, y compris si elles concernent d'autres périmètres.
  Il faut donc l'attribuer consciemment ; il ne donne pas accès aux autres
  sections.

### Objets partagés ou non résolus

- Pour un objet partagé entre `losc` et `rcl`, un utilisateur ayant la
  permission de lecture sur `losc` ne voit que la vue partielle sûre pour
  `losc` ; si elle est impossible, il ne voit pas l'objet. Une action affectant
  les deux périmètres exige la permission correspondante sur chacun.
- Si la stack principale ou l'ensemble des périmètres concernés ne peut être
  établi de manière certaine et complète, l'objet est **non résolu**. Aucun
  droit périmétré de l'utilisateur, même sur `tous`, ne donne accès à cet
  objet ni ne permet une action dessus. Les droits restent applicables aux
  autres objets correctement résolus. Ce refus ne supprime pas les exceptions
  explicites des sections globales de liens Coolify et de confirmations.
- Le deployer émet un journal de niveau **warning** signalant l'échec de
  résolution et son motif, avec les références techniques nécessaires au
  diagnostic sans secret. L'avertissement est réservé aux journaux
  administrateurs ; il ne révèle pas l'objet dans les réponses des sections
  périmétrées. La correction consiste à rétablir les relations fiables dans
  cloud-infra, puis à relancer ou attendre la résolution ; les modalités
  concrètes de diagnostic et de rafraîchissement restent à définir.

Les liens externes ne délèguent pas d'autorisation au deployer : Coolify,
Keycloak et GitHub continuent d'appliquer leurs propres contrôles. Un lien
vers une ressource cachée ne doit pas être exposé par une autre section
périmétrée.

## 6. Profils et groupes Keycloak

### 6.1 Deux profils génériques

Pour le cas courant, l'interface propose **Lecteur** et **Opérateur**. Un
profil est un ensemble prédéfini de permissions ; il n'accorde aucun périmètre
à lui seul. Pour affecter le profil sur un périmètre, l'interface utilise un
groupe Keycloak portant les permissions du profil et l'attribut de ce périmètre.

| Profil | Contenu proposé |
|---|---|
| Lecteur | Droits `.read` périmétrés du tableau de la section 4 ; aucun droit global. |
| Opérateur | Droits de Lecteur et actions courantes `applications.operate`, `executions.operate`, `backups.operate`, `crons.operate`, `docker-images.operate` et `clusters.operate` ; aucun droit global ni écriture Keycloak. |

Ces profils et les droits des crons sont validés. Les actions Keycloak et
cluster conservent les niveaux renforcés et garde-fous existants : le profil
Opérateur ne les affaiblit pas. Ces profils ne donnent ni les droits globaux
d'administration, de gestion des accès ou de conformité, ni un accès implicite
à tous les périmètres.

### 6.1 bis Groupes par défaut et convention de nom

Le deployer crée **trois groupes universels**, sans périmètre déclaré, qui couvrent tous les périmètres et portent chacun leurs droits seuls :

| Groupe | Droits |
|---|---|
| `Deployer | Viewer` | toutes les lectures : `.read` périmétrés et globaux (`coolify-links.read`, `confirmations.read`) |
| `Deployer | Operator` | Viewer + `applications|executions|backups|crons|docker-images|clusters.operate` (**pas** `keycloak.operate/admin`, ni droit global d'écriture) |
| `Deployer | Administrator` | tout le catalogue : Operator + `keycloak.operate|admin`, `admin.pipelines`, `admin.traefik`, `coolify-links.write`, `confirmations.write`, `access.manage` |

Ce sont les points de départ pour affecter les personnes ; l'administrateur crée ensuite les groupes périmétrés dans la page Accès.

- **Marquage explicite** : attribut de groupe `deployer_universel=true` (une seule valeur, ni `perimetre` ni `deployer_global`). Il est équivalent
  à `tous` **et** autorise les droits globaux dans le même groupe. Il n'est jamais déduit d'un attribut absent ; un marquage invalide ou mêlé à
  `perimetre`/`deployer_global` ne donne aucun droit. Le claim v1 porte alors `"perimetre": "tous", "universel": true` ; sans `universel`, un
  groupe périmétré qui porte un droit global reste invalide. **Garantie affaiblie, et pourquoi** : jusqu'ici aucun groupe ne pouvait mêler droits
  globaux et périmétrés ; seul le marquage `deployer_universel`, posé par un administrateur du realm, l'autorise. L'accès `tous` était déjà le plus
  fort des périmètres, et `access.manage` ne peut toujours pas être délégué par l'interface (anti-escalade, `Refusal::GlobalPermissionNotDelegable`).
- **Création** : au démarrage, après la synchronisation du catalogue de rôles (modèle `perimetres`, ou synchronisation seule), les groupes absents
  sont créés **sans membre**. Reconnus par l'attribut technique `deployer_default` (`viewer`, `operator`, `administrator`), jamais par leur nom : un
  groupe renommé à la main n'est pas recréé. Jamais modifiés, jamais supprimés, membres jamais retirés ; un groupe de même nom sans cet attribut fait
  échouer l'étape (état « groupes » en échec, rien n'est écrasé). Un groupe par défaut supprimé est recréé (vide) au démarrage suivant.
- **Gestion** : ces groupes n'ont pas d'attribut `perimetre` : la page Accès ne les liste ni ne les modifie ; membres et droits se gèrent dans Keycloak.
- **Nom** : universels `Deployer | <type>` ; groupes périmétrés (page Accès) `Deployer | <périmètre> - <type de droits>`, préfixe et périmètre
  imposés par le deployer, type libre (« Viewer » / « Operator » par défaut avec un profil), unique sans tenir compte de la casse. Changer le périmètre
  d'un groupe recompose son nom.

### 6.2 Groupes personnalisés dans l'interface

Si les deux profils ne suffisent pas, l'administrateur peut créer un groupe
supplémentaire en indiquant :

1. un périmètre déclaré, par exemple `losc` (aperçu des stacks couvertes
   affiché, avec avertissement si aucune stack ne porte ce nom) ;
2. un **type de droits** explicite : le nom du groupe est composé
   `Deployer | <périmètre> - <type>`, par exemple « Deployer | losc - Sauvegardes » ;
3. les permissions choisies dans le catalogue, par exemple `backups.read` et
   `backups.operate` ; l'interface montre les droits de lecture impliqués.

**Le deployer n'affecte aucune personne à un groupe** (décision du propriétaire) :
l'ajout et le retrait de membres se font dans Keycloak. L'interface peut afficher
le nombre de membres (lecture seule) et renvoie vers le groupe dans la console Keycloak.

L'interface récapitule le nom, le périmètre et les droits effectifs avant
validation ; elle permet ensuite de consulter et modifier ces éléments. Une
modification de droits ou de périmètre affecte potentiellement
**tous les membres** : afficher cet impact avant confirmation et l'auditer.
La politique de nommage et de gestion des doublons est à préciser ; un nom
d'affichage n'est pas une identité technique fiable.

Exemple :

| Groupe | Attribut de périmètre | Permissions | Membres |
|---|---|---|---|
| LOSC - Opérateurs | `losc` | Profil Opérateur | Alice, Bob |
| LOSC - Sauvegardes | `losc` | Lecture et action sur les sauvegardes | Chloé |
| RCL - Lecteurs | `rcl` | Profil Lecteur | Alice |

Alice peut agir sur LOSC et consulter RCL, sans obtenir le profil Opérateur
sur RCL. Les groupes génériques et personnalisés sont créés **à la demande**
par une personne disposant de `access.manage`, et non automatiquement pour
chaque stack. Les personnes s'ajoutent et se retirent dans Keycloak, pas dans le deployer
(la modification des droits d'un groupe dont l'acteur est membre reste refusée, section 6.4).

### 6.3 Realm, groupes et récupération des droits

La connexion et les groupes du deployer seront placés dans un **realm dédié au
deployer**, sans autre application, avec un client de connexion et un client
de service distinct pour l'administration des groupes. Il n'est donc pas
nécessaire d'isoler les groupes du deployer de ceux d'autres applications dans
ce realm. L'isolation du realm ne remplace pas une instance Keycloak séparée.
La migration et la bascule du flux de connexion sont détaillées en section 8.

Dans ce realm, chaque groupe de droits périmétrés porte :

- un nom lisible et un identifiant technique stable ;
- un attribut administré `perimetre`, par exemple `losc` ;
- les rôles Keycloak représentant les permissions ou un profil du catalogue ;
- ses membres.

Un mapper personnalisé Keycloak associe de façon fiable **pour chaque groupe
de l'utilisateur** son attribut de périmètre et ses rôles, puis transmet le
résultat dans un claim du jeton. Le deployer vérifie et utilise ce claim pour
autoriser les requêtes sans interroger l'API Admin à chaque connexion ou
action. La simple union des rôles effectifs ne suffit pas : elle perd le lien
entre rôle et périmètre. L'héritage des groupes et l'expansion des rôles
composites restent à définir et à tester sur la version de Keycloak utilisée.

Seuls les groupes de droits reconnus dans le realm dédié sont pris en compte.
Périmètre absent, multiple, invalide ou non déclaré,
groupe inconnu, rôle inconnu ou données illisibles : ne pas accorder les
permissions concernées et signaler l'erreur à l'administration sans exposer de
données sensibles. Le traitement précis de l'héritage et des groupes imbriqués
reste à définir et ne doit pas créer de droits implicites.

Les droits globaux restent distincts : Pipelines et Traefik sont réservés à
l'administration ; les liens Coolify et confirmations nécessitent leurs droits
spécifiques. Leur attribution, indépendante des groupes périmétrés, reste à
préciser. Un accès `tous` doit être explicite ; les conditions de création
d'un groupe associé à ce périmètre spécial restent à définir.

### 6.4 Administration et ajout de droits

L'interface doit permettre à un administrateur disposant de `access.manage`
de créer à la demande les groupes génériques ou personnalisés, de gérer leurs
attributs et rôles (jamais leurs membres : décision, voir 6.2), dans Keycloak au
moyen du client de service dédié. Le droit `access.manage` est spécifique,
global et distinct des droits fonctionnels ; il n'est pas compris dans les
profils Lecteur et Opérateur et ne donne pas implicitement accès aux autres
sections. L'attribution des autres droits globaux reste à préciser.

Ce client est sensible : lui attribuer les droits nécessaires à ses opérations
dans le realm dédié, protéger ses identifiants, auditer les changements et
conserver les protections des clients système. Il n'est pas exigé de
compartimenter les groupes par application dans ce realm. L'API du deployer doit vérifier
les droits de l'administrateur avant chaque écriture, interdire les escalades
de privilèges et toute modification directe ou indirecte de ses propres
accès, y compris par modification d'un groupe dont il est membre, et
refuser les changements hors du domaine qu'il est habilité à administrer.
Les règles détaillées de délégation et de secours restent à définir avant
implémentation ; aucun droit d'administration Keycloak large ne doit être
supposé sûr du seul fait de l'existence d'un realm dédié.

Lorsqu'un administrateur utilise `access.manage`, le deployer vérifie ses
droits et restrictions, puis demande au client de service d'effectuer
l'opération Keycloak. Le compte technique agit pour l'application : ses
privilèges ne sont jamais directement conférés à l'utilisateur. Configurer les
droits Keycloak nécessaires à la gestion des groupes et des rôles dans le
realm dédié ; vérifier les API et l'absence de droits inutiles sur les autres
realms.

#### Synchronisation du catalogue de rôles au démarrage

Le deployer est la source de référence du catalogue des rôles de son client
Keycloak, y compris les permissions de la section 4, leurs noms techniques
stables et leurs descriptions destinées à l'administration. À chaque
démarrage, il synchronise ce catalogue dans le client du deployer du realm
dédié, au moyen de l'API Keycloak et d'un compte de service habilité :

- identifier et vérifier le realm et le client cibles avant toute écriture ;
- lire les rôles existants, créer les rôles du catalogue absents et mettre à
  jour les descriptions qui diffèrent ; une relance sans changement ne doit
  pas créer de doublons ;
- supprimer automatiquement tout rôle du **client deployer** absent du
  catalogue courant ; Keycloak retire alors aussi ses affectations aux
  groupes et utilisateurs et ses éventuelles relations de rôles composites.
  Journaliser le rôle et les conséquences de la suppression, sans secrets ;
- conserver les affectations de rôles aux groupes et aux utilisateurs lors
  d'une mise à jour de description ; ne pas recréer un rôle existant pour
  modifier sa description ;
- signaler explicitement l'état de synchronisation et toute erreur, sans
  exposer d'identifiants sensibles ; ne pas annoncer un succès partiel comme
  une synchronisation réussie. Prévoir une reprise sûre après une erreur ou
  deux démarrages simultanés ;
- ne pas toucher aux autres clients ni aux rôles de realm. Les changements
  éventuels de rôles composites ou de composition des profils génériques
  nécessitent une politique explicite et des tests de leurs effets sur les
  membres.

Un renommage est traité comme la suppression de l'ancien rôle et la création
du nouveau : les affectations ne sont pas automatiquement transférées. Un
changement de catalogue ou un retour à une version antérieure peut donc
supprimer des rôles et leurs affectations ; le déploiement doit anticiper cet
impact, y compris si plusieurs versions du deployer fonctionnent en même
temps. Le comportement de disponibilité du deployer si la synchronisation
échoue au démarrage reste à trancher ; l'erreur ne doit pas être masquée.

#### Tests renforcés de la synchronisation

La synchronisation modifie des droits et peut supprimer des affectations : sa
livraison exige une couverture dédiée aux cas nominaux et aux échecs, sans
appeler un realm de production dans les tests automatisés.

**Golden tests versionnés dans le dépôt**, comparés à des sorties
déterministes et relus lors de chaque changement :

- le catalogue complet des rôles du client deployer : noms techniques,
  descriptions et, lorsqu'ils seront définis, compositions des profils ;
- les plans de synchronisation pour un client vide, conforme ou en écart :
  créations, descriptions modifiées, rôles supprimés et rôle renommé ;
- les cas sans changement, clients ou rôles de realm voisins préservés, et
  les erreurs de cible ou de données. Le plan doit rendre les suppressions
  explicites, sans secret ni identifiants variables dans les snapshots.

Un golden ne prouve pas à lui seul que Keycloak a été modifié correctement :
compléter par des assertions sur l'état et les appels réels des doublures.
Ne jamais régénérer les goldens automatiquement en CI ; toute modification
attendue doit être relue, notamment les descriptions et suppressions de rôles.

**Tests unitaires et d'intégration** à couvrir :

1. Création des rôles manquants, mise à jour des seules descriptions,
   suppression des rôles obsolètes et de leurs affectations, renommage
   équivalant à suppression puis création ; préserver les affectations des
   rôles conservés, les autres clients et les rôles de realm.
2. Idempotence : un second démarrage sur un état synchronisé ne produit
   aucune écriture. Plusieurs profils ou groupes partageant un rôle ne
   modifient pas le résultat.
3. Catalogue et réponses invalides : doublons, nom ou description invalide,
   cible absente ou incorrecte, accès refusé, pagination incomplète ou lecture
   interrompue. Une lecture incomplète ou invalide ne doit jamais déclencher
   de suppression fondée sur un inventaire supposé complet.
4. Échecs et interruptions à chaque étape de lecture, création, modification
   ou suppression : état partiel et erreur signalés, jamais de faux succès ;
   reprise et nouvelle exécution sûres. Vérifier les journaux sans secrets.
5. Démarrages simultanés et versions différentes : vérifier le mécanisme de
   coordination retenu avant d'activer les suppressions ; une ancienne
   version ne doit pas effacer silencieusement les rôles d'une version plus
   récente. La stratégie et ses tests restent à définir avant implémentation.
6. Contrat HTTP avec un serveur Keycloak simulé : méthodes, pagination,
   authentification, droits insuffisants, erreurs réseau et réponses
   inattendues. Tester aussi sur une instance Keycloak de test de la version
   cible les effets réels d'une suppression sur les groupes, utilisateurs et
   composites, ainsi que l'impact sur les jetons renouvelés.

Les tests doivent vérifier les effets précis, pas seulement la présence d'un
snapshot ou un code de succès ; les cas destructifs sont isolés dans un realm
de test dédié.

### 6.5 Mapper personnalisé : droits dans le jeton

**Décision :** développer un mapper personnalisé Keycloak qui transmet pour
chaque groupe ses rôles et son périmètre dans un claim. Le deployer utilise
ce claim pour les droits à la connexion et à leur renouvellement. L'API Admin
reste nécessaire pour créer et gérer les groupes (définition seulement ; les membres sont lus, jamais écrits).

Exemple de forme indicative, à préciser dans le contrat versionné :

```json
{
  "deployer_acces": [
    { "groupe": "LOSC - Opérateurs", "perimetre": "losc",
      "roles": ["applications.read", "applications.operate"] },
    { "groupe": "RCL - Lecteurs", "perimetre": "rcl",
      "roles": ["applications.read"] }
  ]
}
```

Le nom du groupe est illustratif : une identité technique stable devra être
définie. Le mapper doit traiter chaque groupe séparément, sans produit croisé.
Un claim absent, malformé ou invalide ne doit pas produire de droits.

Vérification du code officiel de Keycloak **26.8.2**, sans essai sur une
instance :

- Le mapper standard
  [Group Membership](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/protocol/oidc/mappers/GroupMembershipMapper.java)
  transmet des noms ou chemins de groupes, pas leurs attributs ni leurs rôles.
- Le mapper standard
  [User Client Role](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/protocol/oidc/mappers/UserClientRoleMappingMapper.java)
  transmet des rôles effectifs ; il ne précise pas le groupe à l'origine de
  chaque rôle. Deux listes indépendantes de groupes et de rôles ne suffisent
  donc pas à reconstruire sans risque les couples périmètre/droit.
- Le mapper
  [User Attribute](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/protocol/oidc/mappers/UserAttributeMapper.java)
  peut agréger des valeurs d'un même attribut provenant des groupes, selon
  [la résolution des attributs](https://github.com/keycloak/keycloak/blob/26.8.2/server-spi-private/src/main/java/org/keycloak/models/utils/KeycloakModelUtils.java).
  Cependant, cela ne calcule pas automatiquement le couple à partir de
  l'attribut `perimetre` et des rôles du groupe : une possibilité serait de
  stocker dans chaque groupe une valeur déjà composée, par exemple
  `losc:applications.read`, puis de l'agréger dans le jeton. Cela duplique
  les affectations de rôles et exige une synchronisation fiable, des règles
  d'héritage maîtrisées et des protections contre les attributs utilisateur
  susceptibles d'ajouter des droits. Faisabilité et sécurité restent à tester.
- Un **mapper personnalisé** peut produire un claim structuré associant
  directement pour chaque groupe son périmètre et ses rôles. Keycloak fournit
  des interfaces d'extension et expose les attributs et rôles des groupes ;
  il faut développer, déployer et maintenir le provider, définir l'expansion
  des composites et l'héritage, puis tester le résultat sur la version réelle.
  Voir les
  [interfaces de rôles](https://github.com/keycloak/keycloak/blob/26.8.2/server-spi/src/main/java/org/keycloak/models/RoleMapperModel.java)
  et le [guide des providers](https://www.keycloak.org/docs/latest/server_development/index.html#_providers).
  Les scripts constituent une autre forme d'extension à étudier, pas une
  configuration standard garantie sans déploiement.

Définir un contrat de claim versionné et vérifier
signature, issuer, audience, expiration, type et contenu ; rejeter un claim
malformé ou inconnu. Garantir que le claim est recalculé au renouvellement,
limiter la taille du jeton et tester la propagation des changements. Un
instantané des droits expire au plus tard avec le jeton utilisateur concerné.
Les sessions actuelles et le mapper devront être adaptés et vérifiés de bout
en bout ; les vérifications ci-dessus ne constituent pas une preuve de
fonctionnement en production.

Ajouter une **permission au produit** exige une évolution du catalogue et des
contrôles serveur, des tests et une décision explicite sur son inclusion dans
les profils génériques. À l'inverse, créer un **groupe personnalisé** consiste
à choisir un nom, un périmètre et des permissions déjà disponibles : cela ne
crée pas une nouvelle capacité dans le code.

Pour une nouvelle stack principale, le périmètre découle de son nom dans
cloud-infra et les ressources sont résolues par leurs relations fiables ; il
faut créer les groupes d'accès nécessaires avec cet attribut de périmètre.
Les modifications d'accès ne sont pas nécessairement prises en compte par les
sessions déjà ouvertes : voir la section 7.

## 7. Mise en œuvre et sécurité attendues

- Appliquer l'autorisation **côté serveur**, avant lecture sensible et avant
  toute action ; masquer les menus et boutons n'est qu'une aide visuelle.
  Couvrir les accès directs par identifiant, la pagination, les recherches,
  les résultats, journaux, téléchargements, flux de suivi et routes de tâches.
- Pour les tâches asynchrones, contrôler l'impact à l'admission puis à nouveau
  avant toute action effective si les droits, la classification ou l'impact
  peuvent avoir changé. Empêcher l'accès à une tâche par simple connaissance
  de son identifiant. Définir les vérifications à chaque étape des tâches
  longues et le comportement si la révocation intervient en cours d'exécution.
- Filtrer avant calcul des compteurs, agrégats et pagination. Ne pas divulguer
  de ressource interdite par les messages, détails, journaux ou références
  croisées. Une ressource inaccessible par identifiant direct peut répondre
  `404` ; une fonctionnalité sans permission répond `403`, une session absente
  `401`.
- **Fraîcheur des droits** : pour l'instant, pas de mécanisme de révocation
  immédiate supplémentaire ; un changement est pris en compte au plus tard
  au terme de la durée de validité du jeton Keycloak utilisé pour cette
  autorisation, lors de son renouvellement ou d'une reconnexion. La solution
  doit préciser quel jeton utilisateur porte cette échéance et associer à
  chaque instantané de droits une expiration au plus tard égale à la sienne.
  Renouveler les droits à cette échéance à partir du claim recalculé dans le
  nouveau jeton ;
  renouveler le seul jeton sans actualiser les droits ne suffit pas. Le
  jeton du compte de service ne constitue pas le délai de révocation utilisateur.
  Aucun instantané expiré ne peut autoriser une requête.
- **Keycloak indisponible** : lorsqu'une connexion, un renouvellement ou une
  lecture nécessaire des droits échoue, afficher un message d'erreur explicite
  et refuser l'opération dépendante, sans considérer une liste vide comme une
  lecture réussie ni prolonger des droits expirés. Les droits déjà obtenus
  restent utilisables uniquement jusqu'à leur échéance si aucune lecture
  supplémentaire n'est nécessaire pour l'opération ; une action exigeant une
  vérification Keycloak doit échouer si celle-ci est impossible.
- La session actuelle dure jusqu'à huit heures et conserve l'identité et le
  rôle à la connexion : elle ne respecte pas encore cette contrainte si le
  jeton expire plus tôt. Modifier et tester la gestion de session et du
  renouvellement ; ne pas annoncer une révocation immédiate.
- Journaliser les changements de configuration et les actions sensibles
  autorisées ou refusées, avec identité, action et raison, sans secrets ni
  données hors périmètre dans les réponses utilisateur.

## 8. Migration et décommissionnement

1. Inventorier routes, tâches, objets et relations. Les opérations existantes,
   y compris globales, doivent être mises à jour pour déclarer leurs impacts
   et appliquer le nouveau modèle ; supprimer les anciens contrôles et chemins
   de compatibilité après bascule, sans supprimer une fonctionnalité globale
   explicitement conservée par la section 4.
2. Créer le **realm dédié** dans un environnement de validation. Créer le
   client OIDC de connexion et le ou les clients de service nécessaires, avec
   leurs mappers, rôles et privilèges minimaux. Développer, installer sur
   tous les membres du cluster Keycloak et tester le mapper personnalisé ;
   prévoir son maintien lors des mises à jour. Préparer les profils, les
   groupes et leurs attributs, vérifier les droits API nécessaires à la
   synchronisation du catalogue et à la gestion des groupes.
   Prévoir un compte d'administration de secours contrôlé.
3. Préparer les identités : soit créer les utilisateurs dans le nouveau realm,
   soit permettre leur authentification via un fournisseur d'identité relié
   au realm existant. Le choix reste à valider avec les modalités de transfert
   des comptes, MFA, récupération, désactivation et identifiants. Le sujet
   OIDC (`sub`) peut changer entre realms : établir une correspondance fiable
   validée, sans fusionner automatiquement des comptes sur la seule adresse
   e-mail. Ne pas migrer de mots de passe ou secrets dans le dépôt.
4. Préparer explicitement les affectations de groupes et droits globaux dans le
   nouveau realm. `deployer-admins` ne devient pas automatiquement administrateur
   global et n'accorde pas `tous`. Comparer les accès avant/après et tester
   les comptes, le refus hors périmètre, la gestion des groupes et le secours.
5. Préparer la **bascule du flux d'authentification** : configurer issuer et
   endpoints de découverte du nouveau realm, client ID, secret, URI de retour,
   mappers, validation issuer/audience et déconnexion. Reproduire et tester
   les exigences de ré-authentification et de step-up existantes avec le
   nouveau realm. Le client qui connecte l'utilisateur est distinct des
   clients d'accès aux autres realms pour la gestion de leurs applications :
   leur migration n'est pas implicite.
6. Planifier la coupure et arrêter ou terminer les tâches en cours. **Supprimer
   tout l'historique des exécutions lors de la bascule**, et non seulement
   les exécutions non rattachées. Inventorier à l'implémentation les
   enregistrements, résultats et journaux associés pour éviter des restes
   consultables, tout en préservant les données et journaux d'audit qui ne
   sont pas l'historique des exécutions. Informer les utilisateurs du
   caractère destructif ; ne pas réimporter cet historique dans le nouveau
   modèle. Définir séparément les sauvegardes, la rétention et la procédure de
   retour arrière : une restauration ne doit pas réexposer l'historique
   supprimé.
7. Basculer la configuration OIDC et le contrôle d'accès, invalider les
   anciennes sessions et demander une reconnexion. Vérifier la connexion, la
   déconnexion, les refus et les actions critiques ; ne pas conserver de voie
   de contournement par l'ancien modèle. Préparer le retour arrière, sans
   supposer que la suppression d'historique est réversible.

## 9. Critères d'acceptation

- Un utilisateur authentifié sans permission fonctionnelle accède à la
  documentation ; les autres fonctionnalités sont refusées. Sans
  authentification, la documentation est refusée.
- Avec les droits globaux d'administration et de conformité et tous les droits
  périmétrés affectés au seul périmètre `losc`, les pages
  périmétrées ne révèlent que les objets autorisés `losc` ; pipelines, Traefik,
  liens Coolify et confirmations suivent leurs droits globaux. Les données
  globales de ces pages peuvent couvrir d'autres périmètres.
- Un utilisateur avec les droits de lecture mais sans droit d'action ne peut
  ni écrire ni lancer une tâche correspondante, même par appel direct à l'API.
- Un utilisateur `losc` ne peut pas lire par identifiant, lien, recherche,
  export, résultat ou journal un objet appartenant uniquement à un autre
  périmètre ; les compteurs et diagrammes ne le révèlent pas non plus.
- Une ressource non résolue est invisible et inaccessible dans les sections
  périmétrées, même avec `tous`, et produit un warning de diagnostic ; les
  autres ressources autorisées restent accessibles.
- Sur une ressource partagée, la lecture est limitée à une vue partielle sûre,
  sinon refusée. Une action est refusée si son impact ne peut être établi ou
  dépasse les autorisations sur un des périmètres affectés.
- Un utilisateur sans droits Keycloak ne consulte pas cette section ; un
  utilisateur autorisé ne voit que les clients rattachés à son périmètre.
- Un profil administrateur sans affectation à `tous` ne contourne pas le filtre
  des sections périmétrées. Un opérateur `losc` et lecteur `autre` ne peut pas
  écrire sur `autre` ; le cumul ne crée aucun produit croisé.
- L'interface propose Lecteur et Opérateur ; un administrateur habilité peut
  créer un groupe personnalisé nommé en sélectionnant son périmètre et des
  permissions existantes. Il ne peut pas modifier indirectement ses propres
  accès, notamment en modifiant un groupe dont il est membre.
- Les groupes génériques et personnalisés sont créés à la demande ; leur
  création et la gestion de leur définition exigent `access.manage` ; l'affectation des personnes se fait dans Keycloak.
- Au démarrage, les rôles manquants du catalogue sont créés dans le client
  Keycloak du deployer et leurs descriptions mises à jour ; les affectations
  des rôles conservés sont préservées et une relance ne crée pas de doublons.
  Les rôles absents du catalogue sont supprimés avec leurs affectations, et
  l'opération est journalisée. Une erreur ou une synchronisation partielle est
  signalée explicitement.
- Les golden tests du catalogue et des plans ainsi que les tests unitaires,
  d'intégration et sur Keycloak de test décrits en section 6.4 passent avant
  livraison ; les tests vérifient explicitement suppressions, affectations,
  erreurs, idempotence et concurrence.
- Le périmètre et les rôles sont résolus ensemble pour chaque groupe ; un
  attribut absent ou invalide n'accorde aucun droit périmétré.
- Le mapper personnalisé produit dans un jeton vérifié les droits associés à
  chaque groupe et périmètre ; leur lecture ne nécessite pas l'API Admin.
  Tester les profils croisés, rôles composites, groupes imbriqués, erreurs et
  renouvellements sur l'instance Keycloak cible.
- Une ressource de la stack principale `losc`, y compris dans ses sous-stacks
  `api` ou `front`, est rattachée à `losc` lorsque les relations sont fiables ;
  `api` et `front` ne deviennent pas des périmètres. Un nom tel que
  `losc-site` ne correspond pas au périmètre `losc`.
- Avec la permission appropriée sur `losc`, l'utilisateur accède aux
  ressources autorisées de `project/losc/api` et `data2/losc/front`.
- À l'expiration du jeton retenu, des droits périmés ne permettent plus
  d'accès ; leur renouvellement actualise les groupes et leurs rôles et un
  échec Keycloak produit un message explicite. Les garde-fous renforcés
  Keycloak et cluster existants restent actifs.
- Après bascule, l'authentification utilise le nouveau realm, les anciennes
  sessions sont invalidées et tout l'historique précédent des exécutions est
  supprimé, y compris ses résultats et journaux associés.

## 10. Questions à trancher

1. Les relations recensées en section 5 couvrent-elles tous les objets et
   formats effectivement utilisés, notamment les sauvegardes découvertes et
   les clients non déclarés ? Quels diagnostics et mécanismes de
   rafraîchissement permettent de corriger les objets non résolus ?
2. Valider le mapper personnalisé sur Keycloak, notamment l'héritage et les
   composites. Quelle méthode de migration ou de fédération des utilisateurs
   choisir ?
3. Quel jeton utilisateur et quel mécanisme de renouvellement permettent de
   respecter la durée de validité retenue tout en relisant les droits ?
4. Comment traiter les sauvegardes contenant l'historique supprimé et organiser
   le retour arrière sans le réexposer ?
5. Quelle disponibilité prévoir si la synchronisation des rôles échoue au
   démarrage et comment éviter les suppressions dues à des versions du
   deployer simultanément différentes ?

### Décisions prises à l'implémentation (valeur la plus sûre : refus par défaut)

1. Objet non résolu, ambigu ou en conflit : exclu pour tout périmètre, visible
   seulement par un avertissement d'administration. Une opération globale
   (`tous`) est refusée si un nœud du catalogue est non résolu. Un dossier de
   serveur sans compose n'est pas un objet. Reste à brancher les relations
   `jobs.yaml`, `keycloak.yaml`, `clusters/*.yaml`, alias `ressources.yaml`.
2. Le mapper lit uniquement les appartenances directes aux groupes et les
   rôles de client directs (aucun composite ni héritage) ; groupe à la fois
   global et périmétré, ou plus de 64 groupes : écartés. Migration : voir
   `DROITS-BASCULE.md` (correspondance des `sub` validée, jamais par e-mail).
3. Les droits valent au plus jusqu'à l'`exp` du jeton d'identité, renouvelés
   par le jeton de renouvellement ; Keycloak indisponible = `503
   keycloak_indisponible`, jamais de droits prolongés ni de liste vide.
4. Sauvegardes de l'historique supprimé : à trancher avec l'utilisateur à la
   bascule (`DROITS-BASCULE.md`) ; aucun retour arrière ne restaure l'historique.
5. Échec de synchronisation au démarrage : le deployer démarre, l'état est
   exposé, la gestion des accès reste bloquée ; marqueur de version
   `deployer.catalogue.v1` : un deployer plus ancien ou plus récent ne supprime
   rien ; verrou de coordination obligatoire (verrou local fourni, verrou
   partagé à ajouter pour plusieurs instances).
6. Droits globaux : uniquement par groupes `perimetre: null` ou par les trois
   groupes universels par défaut (§6.1 bis), gérés dans Keycloak et non par
   l'interface ; l'interface ne gère que les groupes périmétrés
   (`Deployer | <périmètre> - <type>`) ; accorder `tous` exige de le détenir.
7. Une exécution d'impact global ou inconnu n'est visible qu'avec
   `admin.pipelines` ; route ou tâche non classée : refusée.
