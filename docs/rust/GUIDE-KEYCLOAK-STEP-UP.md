# Guide préparatoire Keycloak — step-up du deployer

## À retenir

**Ne modifiez pas votre configuration de production sans validation préalable.** Le deployer exige une intention step-up pour les deux actions ciblées, y compris via l'API. Sur le flux pilote actuel, l'utilisateur rapporte deux tests successifs réussis après inscription d'un facteur local ; le parcours complet des actions, les autres cas et le contrôle `Restrict` restent à vérifier.

La cible validée est une demande **OTP ou WebAuthn à chaque application d'une configuration Keycloak et à chaque redémarrage réel de cluster** depuis l'interface. L'authentification initiale reste fédérée ; le facteur supplémentaire sera vérifié par votre Keycloak.

## 1. Votre configuration actuelle

D'après l'export et vos précisions :

- votre version est Keycloak **26.8.2** ;
- le flux Browser du realm est **`Restrict browser`**, utilisé par le client du deployer sans surcharge, selon votre vérification ;
- votre connexion passe par un fournisseur d'identité externe **OpenID Connect**, sans mot de passe local ;
- le flux contient l'exécution obligatoire **Restrict user authentication on clients** (`restrict-client-auth-authenticator`), dont le rôle exact reste à vérifier et qu'il faudra préserver ;
- le 2FA visible dans l'export se trouve dans la branche du formulaire local, alternative au redirecteur d'identité et au cookie. Il ne prouve donc pas qu'un facteur est demandé après la connexion fédérée.

L'export ne contient pas les clients : l'absence de surcharge du flux n'a pas été vérifiée indépendamment.

Les captures fournies confirment cette organisation. Dans le sous-flux `Restrict Browser - Conditional 2DA`, **OTP Form** et **Recovery Authentication Code Form** sont en `Alternative`, tandis que **WebAuthn Authenticator** est en `Disabled`. Ces réglages concernent la branche du formulaire local ; ils ne constituent pas encore le parcours de validation voulu.

## 2. Avant tout essai

1. Prévoir un **realm ou une instance de préproduction représentative**, un client et des comptes de test, ainsi qu'un accès administrateur de secours et un retour arrière.
2. Identifier le client de connexion du deployer (`OIDC_CLIENT_ID`), distinct du compte de service `deployer-acces` décrit dans [KEYCLOAK-ACCES.md](KEYCLOAK-ACCES.md).
3. Vérifier l'émetteur `OIDC_ISSUER`, l'URI de rappel HTTPS exacte et le fonctionnement actuel de la connexion fédérée et des groupes.
4. Ne pas modifier le flux `Restrict browser` partagé, ses branchements, ni rendre PAR obligatoire sur un client existant avant d'avoir adapté et testé tous ses parcours de connexion.
5. Ne pas conserver de mots de passe, jetons, secrets OTP ou QR codes dans le dépôt ou dans les comptes rendus.

## 3. Facteurs prévus

Le choix est d'autoriser **OTP ou WebAuthn**, vérifié dans le Keycloak du deployer :

- **OTP** : examiner la politique dans **Authentication → Policies → OTP Policy** et la disponibilité de **Configure OTP** dans **Authentication → Required actions**.
- **WebAuthn** : examiner **Authentication → Policies → WebAuthn Policy**, le RP ID, les origines HTTPS et l'action d'enregistrement adaptée. La politique et l'exécution *passwordless* sont distinctes de WebAuthn utilisé comme facteur supplémentaire.

Ces vérifications ne suffisent pas à activer la protection. Les changements de politique ou d'enrôlement doivent d'abord être expérimentés sur les comptes pilotes. Prévoir une récupération contrôlée en cas de perte du facteur.

### Inscription du facteur hors parcours step-up

Le choix retenu est d'inscrire l'OTP ou l'authentificateur WebAuthn séparément dans Keycloak, selon la procédure autorisée par l'administrateur, puis de relancer le diagnostic ou la validation d'action. Le deployer ne déclenche pas l'inscription. Celle-ci ne doit jamais autoriser une action.

L'utilisateur peut gérer ses facteurs dans la console de compte Keycloak, si la politique du realm l'autorise. Après inscription, une **nouvelle demande protégée** de niveau 2 doit être lancée : l'application doit vérifier son jeton et le même sujet, puis appliquer les contrôles de session, d'intention et d'usage unique avant toute action. Elle doit refuser en cas d'échec ou d'annulation.

L'erreur générique observée lors du pilote ne permet pas de déduire avec certitude qu'un facteur manque : ne pas afficher ce diagnostic comme un fait, ni démarrer silencieusement une inscription pour toute erreur. Une option explicite permettant de gérer ses facteurs peut être proposée sans attribuer de cause. L'inscription du premier facteur est une opération sensible : définir avec l'administrateur Keycloak les exigences d'identité, de réauthentification, d'enrôlement et de récupération. Une nouvelle validation avec un facteur nouvellement inscrit ne corrige pas à elle seule une prise de contrôle de la session utilisée pour l'inscrire. Les exigences d'enrôlement sont décrites dans la sous-section suivante, qui est obligatoire avant production.

Avant déploiement, vérifier séparément OTP et WebAuthn, absence de facteur, annulation et erreur d'inscription, changement de compte, expiration, redemande effective du facteur après inscription, refus de réutilisation et comportement de `Restrict`. Les politiques d'inscription et de réauthentification doivent être validées sur le client et le realm pilotes sans modifier le flux partagé.

#### Verrouiller l'enrôlement du second facteur (obligatoire avant production)

**Faille à fermer.** Un compte qui n'a prouvé que le niveau 1 (connexion fédérée) ne doit jamais pouvoir enregistrer lui-même son OTP ou son authentificateur WebAuthn. Sinon, il s'inscrit un facteur sous son seul contrôle, puis le valide au niveau 2 et obtient `acr=2` : le second facteur ne prouve plus rien. Cette porte existe tant que les actions requises d'enrôlement sont activées dans le realm, par deux chemins :

1. **dans le flux** : si un authentificateur du niveau 2 est exécuté pour un utilisateur sans facteur et qu'aucune branche toujours exécutable ne passe avant lui, Keycloak peut ajouter l'action requise d'enrôlement et laisser la connexion se poursuivre ;
2. **hors flux** : toute demande d'autorisation portant `kc_action=CONFIGURE_TOTP` (ou l'action WebAuthn), envoyée à n'importe quel client du realm, y compris la console de compte, déclenche l'enrôlement après la seule authentification initiale. Les contrôles faits dans le sous-flux de niveau 2 ne s'appliquent pas à ce chemin.

Le flux de niveau 2 ne peut donc pas, à lui seul, fermer la porte : le contrôle doit se trouver dans le realm. Principe retenu : **l'enrôlement n'est possible qu'à la suite d'une décision de l'administrateur Keycloak, hors de la session du compte concerné** ; cette décision est la preuve préexistante.

Réglages à appliquer sur le realm de préproduction, puis de production après validation :

1. **Authentication → Required actions** : désactiver (*Enabled* à *Off*) et retirer de *Set as default action* : **Configure OTP**, **WebAuthn Register**, **WebAuthn Register Passwordless** et, si le flux local est conservé, **Recovery Authentication Codes**. Aucune de ces actions ne doit rester activable par l'utilisateur ou par un paramètre `kc_action`. Un authentificateur de niveau 2 qui voudrait déclencher un enrôlement échoue alors au lieu de réussir : le comportement attendu est un refus, à vérifier.
2. **Flux de niveau 2** : conserver l'alternative toujours exécutable `Deny access` dans le choix du facteur (§4.3), afin que l'absence de facteur aboutisse à un refus explicite. Cette branche est une seconde barrière ; le point 1 est la barrière principale. Ne pas la retirer parce que le point 1 est en place.
3. **Console de compte** : pour les comptes ordinaires, retirer le rôle `manage-account` des rôles par défaut du realm, ou restreindre la console de compte par la politique de clients du realm, afin que « Signing in » ne propose pas d'ajouter un facteur. Cette mesure complète le point 1 mais ne le remplace pas : `kc_action` fonctionne sans cette page.
4. **Procédure d'enrôlement par l'administrateur** (fenêtre courte, une personne à la fois) :
   1. identifier la personne par un moyen indépendant de sa session (en personne ou par un canal déjà fiable) ;
   2. activer l'action requise voulue (OTP ou WebAuthn) dans **Authentication → Required actions**, ou l'attribuer au seul compte concerné si la console le permet pour une action activée ;
   3. la personne se connecte et enregistre son facteur ; vérifier qu'il apparaît dans ses identifiants ;
   4. **désactiver de nouveau l'action requise immédiatement** ; consigner l'enrôlement (qui, quand, quel facteur) sans aucun secret ni QR code.

   Même règle pour le remplacement d'un facteur perdu : décision de l'administrateur, jamais auto-service avec la seule connexion fédérée.
5. **Événements** : activer les événements de realm `UPDATE_TOTP`, `REMOVE_TOTP`, `UPDATE_CREDENTIAL`, `REMOVE_CREDENTIAL` et `CUSTOM_REQUIRED_ACTION` (ajout de facteur) et les relire. Tout enrôlement hors fenêtre administrateur est un incident.

Limites : le contrôle repose sur la discipline de la fenêtre d'enrôlement et sur l'administrateur ; il n'existe pas ici de mécanisme natif « enrôlement seulement avec un niveau déjà prouvé ». Si les enrôlements deviennent fréquents, étudier une action requise personnalisée qui exige un jeton d'invitation émis par l'administrateur, plutôt que d'ouvrir l'enrôlement en libre-service.

Tests à passer sur le client pilote, avec un compte **sans** facteur et le seul niveau 1 :

- lancer le diagnostic : le niveau 2 est refusé, **aucun écran d'enrôlement n'est proposé** et aucun facteur n'est créé ;
- ouvrir directement l'URL d'autorisation du client pilote avec `kc_action=CONFIGURE_TOTP`, puis `kc_action=webauthn-register` : refus ou action ignorée, aucun facteur créé ;
- même essai depuis la console de compte (client `account-console`) ;
- relever dans les identifiants du compte qu'aucun facteur n'existe après chaque essai ;
- fenêtre d'enrôlement : un compte enrôlé par l'administrateur obtient `acr=2` avec son facteur, puis les trois essais précédents échouent de nouveau une fois l'action requise redésactivée.

Si un seul de ces essais crée un facteur ou aboutit à `acr=2`, arrêter : la porte est ouverte. Le comportement exact de Keycloak 26.8.2 face à une action requise désactivée n'est pas vérifié par ce dépôt ; c'est ce test qui fait foi, pas ce paragraphe.

#### Condition « user configured »

Keycloak 26.8.2 fournit **Condition - user configured** : elle permet à Keycloak de déterminer si les authentificateurs du même sous-flux sont configurés pour l'utilisateur. Avec **OTP Form** et **WebAuthn Authenticator** directement dans ce sous-flux et tous deux en **Alternative**, la condition est vraie si au moins un des deux est configuré. Elle ne recherche pas les authentificateurs placés dans un sous-flux enfant. Cette condition intégrée n'est pas configurable : elle ne demande donc pas d'alias de configuration, contrairement aux conditions LoA de ce guide.

Cette condition est utile pour exécuter une branche *si un facteur existe*, mais elle ne déclenche pas elle-même une inscription et ne fournit pas directement à l'application une réponse indiquant qu'aucun facteur n'est configuré. Dans cette version, elle n'offre pas non plus de réglage permettant d'inverser son résultat.

**Ne l'ajoutez pas simplement au niveau 2 du pilote actuel.** Un sous-flux conditionnel peut être ignoré si sa condition est fausse. Selon son placement, le contrôle du facteur pourrait être sauté et la logique d'attribution du niveau 2 rendue trompeuse. Il faut une branche d'échec ou d'inscription distincte, puis une nouvelle demande de niveau 2 ; aucune configuration de ce type n'est encore validée dans ce guide.

Références : [documentation des flux Keycloak 26.8.2](https://github.com/keycloak/keycloak/blob/26.8.2/docs/documentation/server_admin/topics/authentication/flows.adoc), [implémentation de la condition](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/authentication/authenticators/conditional/ConditionalUserConfiguredAuthenticator.java) et [configuration de la condition](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/authentication/authenticators/conditional/ConditionalUserConfiguredAuthenticatorFactory.java).

## 4. Concevoir le flux pilote pour votre fédération

> **Résultat du pilote :** après inscription d'un facteur local, l'utilisateur indique avoir effectué deux tests successifs avec SSO actif : le facteur a été redemandé et le jeton accepté à chaque fois. L'absence de facteur était donc une piste importante. Le flux actuel n'est toutefois pas validé pour la production : tester les autres scénarios et `Restrict`. Il n'est pas nécessaire de le reconstruire à ce stade. L'hypothèse alternative au §4.6 reste non testée.

### 4.1. Ce que vous pouvez faire maintenant

Préparer un **realm ou une instance de préproduction représentative** avec un client et des utilisateurs de test. L'IdP fédéré et le fournisseur qui implémente `restrict-client-auth-authenticator` doivent également y être disponibles. Ne changez ni le flux Browser du realm de production, ni le client de production.

Le schéma ci-dessous décrit le pilote préparé d'après votre export. Deux tests successifs ont été rapportés comme réussis après inscription d'un facteur, mais tous les cas de sécurité n'ont pas encore été vérifiés. Il ne constitue **pas une configuration validée pour la production**.

### 4.2. Principe du pilote actuel

1. **Niveau 1** : conserver votre sous-flux `Login` existant, qui établit l'identité par cookie, fournisseur d'identité ou une autre branche déjà configurée. L'utilisateur n'a pas besoin de créer un mot de passe local.
2. Conserver l'exécution obligatoire **Restrict user authentication on clients** et vérifier qu'elle fonctionne de la même façon.
3. **Niveau 2** : lorsque le niveau renforcé est requis, demander un facteur local au choix entre OTP et WebAuthn. Le facteur local ne remplace pas l'authentification fédérée.
4. Le deployer demandera ce niveau lors d'une action critique. L'attribution du niveau, la redemande du facteur et le retour vers l'application doivent être testés de bout en bout.

**Attention :** dans Keycloak, mélanger des éléments `Required` et `Alternative` au même niveau peut faire ignorer les alternatives. Les branches de connexion alternatives restent donc regroupées dans `Login` ; les deux facteurs alternatifs sont regroupés dans un sous-flux obligatoire distinct.

### 4.3. Arbre du pilote actuel

Cet arbre décrit le pilote initial testé avec un facteur déjà inscrit. Il ne contient pas de branche d'inscription. Depuis, l'utilisateur indique avoir ajouté une branche `Deny access` dans un sous-flux alternatif du choix du facteur et testé avec succès les cas avec et sans facteur ; son arborescence exacte et les facteurs testés n'ont pas été vérifiés indépendamment. Il faut relever son alias, son placement et ses exigences avant de la reproduire.

```text
deployer-restrict-step-up-pilote              [FLUX RACINE]
|
+-- Niveau 1 pilote                           [SOUS-FLUX : Conditional]
|   |
|   +-- Conditional - Level Of Authentication [CONDITION : Required]
|   |   +-- Alias : deployer-loa1-pilote
|   |   +-- Level of Authentication : 1
|   |   +-- Max Age : duree SSO retenue, en secondes
|   |
|   +-- Login-deployer-step-up-pilote          [SOUS-FLUX : Required]
|       +-- Cookie                            [EXECUTION : Alternative]
|       +-- Kerberos                          [EXECUTION : Disabled]
|       +-- X509                              [EXECUTION : Alternative]
|       +-- Identity Provider Redirector      [EXECUTION : Alternative]
|       +-- Restrict-Organization-step-up     [SOUS-FLUX : Alternative]
|       +-- Restrict-browser-forms-step-up    [SOUS-FLUX : Alternative]
|       +-- autres elements existants         [conserver leurs reglages]
|
+-- Restrict user authentication on clients   [EXECUTION : Required]
|
+-- Niveau 2 pilote                           [SOUS-FLUX : Conditional]
    |
    +-- Conditional - Level Of Authentication [CONDITION : Required]
    |   +-- Alias : deployer-loa2-pilote
    |   +-- Level of Authentication : 2
    |   +-- Max Age : 0 seconde
    |
    +-- Choix du second facteur               [SOUS-FLUX : Required]
        +-- OTP Form                          [EXECUTION : Alternative]
        +-- WebAuthn Authenticator            [EXECUTION : Alternative]
```

Le détail interne des sous-flux existants est abrégé. Le formulaire local reste une branche existante de `Login` : **ne pas le remplacer par une nouvelle connexion par mot de passe** et ne pas supprimer les autres alternatives dans le cadre du pilote. Le code de récupération n'est pas ajouté comme troisième alternative au nouveau niveau 2 : son éventuelle utilisation exige une décision distincte.

#### Parcours cible avec configuration d'un facteur

Le schéma suivant illustre le parcours **entre le deployer et Keycloak**. Ce n'est pas un arbre de configuration Keycloak prêt à reproduire.

```text
Utilisateur authentifie dans le deployer
|
+-- Lance une action critique ou le diagnostic
    |
    +-- Demande distincte de niveau 2 a Keycloak
        |
        +-- Flux pilote ci-dessus : Niveau 1 + Restrict + Niveau 2
            |
            +-- Facteur configure et correctement valide
            |   +-- Retour OIDC et verification par le deployer
            |       +-- Diagnostic : resultat uniquement, aucune autorisation
            |       +-- Action : controles d'intention et usage unique
            |
            +-- Validation impossible, refusee ou annulee
                +-- Aucune autorisation
                +-- Ne pas conclure automatiquement a l'absence de facteur
                +-- Configurer OTP ou WebAuthn separement dans Keycloak
                    |
                    +-- Inscription ou annulation dans Keycloak
                    +-- Aucune autorisation issue de l'inscription
                    +-- Relancer une nouvelle demande OIDC de niveau 2
                        +-- Nouvelle validation effective du facteur
                        +-- Verification du retour par le deployer
```

La condition **Condition - user configured** peut reconnaître, côté Keycloak, qu'au moins un des authentificateurs OTP ou WebAuthn directement présents dans son sous-flux est configuré. Elle n'assure cependant ni la branche « aucun facteur » ni le retour à l'application : **elle n'est donc pas ajoutée dans l'arbre actuel**. En particulier, la placer de manière à rendre facultative la validation du facteur pourrait permettre un succès du niveau 2 sans facteur. Une solution qui l'utiliserait doit d'abord garantir explicitement l'échec en l'absence de facteur et être testée en préproduction.

Après inscription, la nouvelle demande doit utiliser un nouvel état, nonce et PKCE, puis vérifier le niveau demandé ainsi que l'identité et la session initiales. L'annulation, l'expiration, un changement d'identité ou une erreur doivent refuser le parcours. Le diagnostic reste indépendant des autorisations d'action ; aucune des deux actions critiques n'est encore protégée.

### 4.4. Préparation du pilote actuel

1. Dans le realm **de préproduction**, relever le client pilote, le fournisseur d'identité, les réglages et l'ordre du flux `Restrict browser`. Vérifier que l'exécution `Restrict user authentication on clients` et ses éventuelles dépendances sont disponibles dans cet environnement.
2. Dans **Authentication → Flows**, ouvrir le flux existant `Restrict browser`, puis utiliser **Action → Duplicate** ou l'action de copie proposée par la console. Dans le formulaire :
   - **Name / Alias** : `deployer-restrict-step-up-pilote` ;
   - **Description**, si ce champ est proposé : `Pilote deployer : connexion federée existante et validation OTP ou WebAuthn pour les actions critiques. Ne pas utiliser en production.`

   Enregistrer la copie. Si le formulaire de copie ne propose pas de description, enregistrer le nom puis utiliser l'action **Edit** du flux copié pour ajouter la description si la console le permet. Ne pas créer un flux vide à la place de la copie. Vérifier que ses sous-flux, leurs configurations, l'ordre, les exigences et le contrôle `Restrict` ont bien été copiés. Selon la console, les sous-flux copiés peuvent recevoir d'autres noms : le schéma utilise les noms d'origine pour faciliter la comparaison.
3. Dans la **copie uniquement**, créer le sous-flux `Niveau 1 pilote` à la racine avec **Add sub-flow** :
   - **Name / Alias** : `Niveau 1 pilote` ;
   - **Description**, si proposée : `Connexion existante par cookie ou fournisseur d'identité fédéré avant validation renforcée.` ;
   - **Flow type**, si proposé : `Basic flow`.

   Enregistrer et régler ce sous-flux sur **Conditional**. Organiser ensuite une copie du sous-flux `Login` dans ce nouveau parent et la régler sur **Required**. Les alias des flux et sous-flux doivent être uniques dans le realm : ne pas réutiliser `Login` s'il existe déjà. Si vous devez créer ou renommer le sous-flux dans le pilote, choisir par exemple **Name / Alias** `Login-deployer-step-up-pilote` ; si cet alias existe déjà, choisir un autre nom unique. Ne pas renommer ni supprimer le `Login` du flux actif.

   Si la console ne permet pas de déplacer le sous-flux de la copie, reconstruire sa structure **uniquement dans le pilote**, en donnant également des alias uniques aux sous-flux imbriqués et en conservant toutes les configurations existantes. Ne pas supposer qu'un déplacement ou une reconstruction conserve les configurations ; comparer la structure et les réglages avant tout essai. Si vous ne pouvez pas les reproduire, arrêter et demander de l'aide avant d'associer le pilote à un client.

   **Alias proposés en cas de reconstruction** : les noms de l'arbre d'origine existent déjà dans votre realm et ne peuvent pas être réutilisés pour créer de nouveaux sous-flux. Les noms ci-dessous ne sont que des exemples ; si l'un existe déjà, lui ajouter un suffixe différent.

   | Sous-flux d'origine | Alias à utiliser pour une nouvelle copie pilote |
   |---|---|
   | `Login` | `Login-deployer-step-up-pilote` |
   | `Restrict Organization` | `Restrict-Organization-step-up` |
   | `Restrict Browser - Conditional Organization` | `Restrict-Conditional-Organization-step-up` |
   | `Restrict browser forms` | `Restrict-browser-forms-step-up` |
   | `Restrict Browser - Conditional 2DA` | `Restrict-Conditional-2DA-step-up` |

   Garder chaque nouveau sous-flux sous le **même parent logique** et avec la même exigence que dans l'original : changer son alias ne reproduit pas automatiquement ses enfants, leurs configurations ou leur comportement. Si la duplication a déjà créé un sous-flux avec un alias différent, le conserver plutôt que de le recréer. Ne pas modifier les originaux.
4. Dans `Niveau 1 pilote`, avant `Login`, ajouter une condition **Conditional - Level Of Authentication**, réglée sur **Required**. Dans son engrenage, renseigner l'alias obligatoire `deployer-loa1-pilote`, le niveau `1` et un *Max Age* cohérent avec la durée SSO de la préproduction. Par exemple, `36000` signifie dix heures, mais ne doit être utilisé que si cette durée est adaptée au realm pilote.
5. Après le niveau 1, conserver **Restrict user authentication on clients** en **Required**, avec sa configuration initiale. Vérifier son fonctionnement sur un client autorisé et sur un client refusé avant et après copie.
6. Après ce contrôle, ajouter un sous-flux à la racine avec **Name / Alias** `Niveau 2 pilote`, **Description** `Validation supplémentaire locale pour une action critique.` si proposée, et **Flow type** `Basic flow` si proposé. L'enregistrer et le régler sur **Conditional**. Y ajouter la condition **Conditional - Level Of Authentication** en **Required**, avec l'alias obligatoire `deployer-loa2-pilote`, le niveau `2` et *Max Age* `0` seconde.
7. Dans `Niveau 2 pilote`, après sa condition, ajouter le sous-flux avec **Name / Alias** `Choix du second facteur`, **Description** `Validation locale par OTP ou WebAuthn.` si proposée, et **Flow type** `Basic flow` si proposé. L'enregistrer et le régler sur **Required**. À l'intérieur, ajouter **OTP Form** et **WebAuthn Authenticator**, tous deux en **Alternative**. Ne pas ajouter de branche qui puisse réussir sans facteur.
8. Vérifier toutes les indentations et exigences de la copie. Si la configuration des conditions demande un alias, les deux alias ci-dessus doivent être **non vides et distincts**. Ne pas toucher à l'alias `LoA 1` déjà présent ailleurs dans votre export.
9. Dans **Clients → client pilote → Advanced → Authentication flow overrides**, sélectionner la copie comme **Browser Flow**, si cette option est disponible sur votre version. Ne pas utiliser **Bind flow → Browser Flow** au niveau du realm partagé. Vérifier que seul le client pilote est concerné ; sinon, n'effectuer l'essai que dans un realm ou une instance de test dédié.
10. Configurer et inscrire les facteurs de test comme au §3. Un compte sans facteur ne doit pas obtenir le niveau 2 ; si Keycloak propose un enrôlement au cours du test, ne pas considérer l'enrôlement comme une preuve de nouvelle validation tant que ce comportement n'a pas été examiné.

### 4.5. Pourquoi ces tests sont indispensables

Dans le code de Keycloak 26.8.2, une demande de niveau supérieur peut conduire l'authentificateur de cookie à poursuivre le flux plutôt qu'à accepter le cookie seul. Selon la configuration du redirecteur, **une nouvelle redirection vers l'IdP peut donc être nécessaire** ; un passage direct au facteur local n'est pas garanti.

Les captures fournies montrent les valeurs suivantes : condition niveau 1, alias `deployer-loa1-pilote`, LoA `1`, Max Age `36000` secondes ; condition niveau 2, alias `deployer-loa2-pilote`, LoA `2`, Max Age `0` seconde. Ces valeurs correspondent à l'exemple du pilote si une durée SSO de dix heures convient pour le niveau 1. Les captures n'établissent ni l'enregistrement des réglages, ni le bon fonctionnement du flux.

Le même code utilise le succès du sous-flux conditionnel pour attribuer son niveau. Une mauvaise structure ou une alternative qui réussit sans facteur pourrait donc attribuer un niveau trompeur. Le *Max Age* `0` du niveau 2 sert à ne pas enregistrer ce niveau pour les authentifications futures, mais ne constitue pas à lui seul une preuve que les branches fonctionnent correctement.

Tester la connexion initiale sans `acr` renforcé, la demande de niveau 2 après connexion fédérée, deux demandes successives avec cookie SSO, les deux facteurs séparément, leur sélection lorsqu'ils sont tous deux inscrits, et l'absence de facteur. Tester aussi le refus par `Restrict`, les erreurs et l'annulation. Le jeton du **client pilote** doit être vérifié par un outil de test fiable sans le partager ni le conserver dans un ticket. Si un jeton portant le niveau 2 est émis sans nouveau facteur, si le contrôle `Restrict` est contourné ou si un autre client est affecté, arrêter le pilote.

Un simple *Post Login Flow* après retour de l'IdP ne démontre pas la redemande du facteur à chaque action si le cookie SSO évite ce retour. Le flux ne sera retenu qu'après validation effective du parcours, y compris le lien entre le jeton et l'intention d'action côté deployer.

### 4.6. Révision du pilote après échec du test

**Statut : hypothèse alternative non testée, pas correction nécessaire démontrée.** Après l'échec initial, l'utilisateur a inscrit un facteur local puis rapporté deux tests successifs réussis avec SSO actif sur le pilote actuel. Les logs de l'échec ne démontrent pas la cause exacte ; déplacer Cookie n'est pas nécessaire pour poursuivre ces essais.

L'exemple officiel Keycloak 26.8.2 place **Cookie avant les niveaux conditionnels**, dans une alternative distincte du sous-flux contenant les niveaux. Une demande de niveau supérieur peut conduire l'authentificateur Cookie à conserver l'identité tout en poursuivant le flux pour obtenir un facteur supplémentaire. Dans le schéma initial de ce guide, Cookie était à l'intérieur du sous-flux conditionnel de niveau 1 ; celui-ci peut être sauté lorsque le niveau 1 est réutilisable. Il faut donc vérifier cette interaction plutôt que supposer que le certificat ou le compte est en cause.

Schéma **candidat révisé**, à comparer aux contraintes du fournisseur `Restrict` et à tester exclusivement sur un client et un environnement isolés :

```text
deployer-restrict-step-up-v2                     [FLUX RACINE]
|
+-- Authentification-step-up-v2                  [SOUS-FLUX : Required]
|   |
|   +-- Cookie                                   [EXECUTION : Alternative]
|   |
|   +-- Niveaux-step-up-v2                       [SOUS-FLUX : Alternative]
|       |
|       +-- Niveau-1-step-up-v2                  [SOUS-FLUX : Conditional]
|       |   +-- Conditional - Level Of Authentication [Required]
|       |   |   +-- Alias unique : deployer-loa1-step-up-v2
|       |   |   +-- Level : 1 ; Max Age : duree SSO retenue
|       |   +-- Login-step-up-v2                 [SOUS-FLUX : Required]
|       |       +-- branches de connexion initiale existantes,
|       |           sans le Cookie deja place ci-dessus
|       |           (X509, redirecteur IdP, organization et forms :
|       |           ordre, exigences et configurations conserves)
|       |
|       +-- Niveau-2-step-up-v2                  [SOUS-FLUX : Conditional]
|           +-- Conditional - Level Of Authentication [Required]
|           |   +-- Alias unique : deployer-loa2-step-up-v2
|           |   +-- Level : 2 ; Max Age : 0
|           +-- Choix-facteur-step-up-v2         [SOUS-FLUX : Required]
|               +-- OTP Form                     [EXECUTION : Alternative]
|               +-- WebAuthn Authenticator      [EXECUTION : Alternative]
|
+-- Restrict user authentication on clients      [EXECUTION : Required]
```

Le parent `Authentification-step-up-v2` conserve les deux alternatives `Cookie` et `Niveaux-step-up-v2` au même niveau, tout en permettant de garder le contrôle `Restrict` obligatoire à la racine. Celui-ci est ici exécuté après le sous-flux d'authentification ; **l'équivalence avec le flux personnalisé d'origine et ses éventuelles dépendances n'est pas démontrée**. Ne pas adopter ce schéma si le contrôle ne s'exécute pas correctement pour chaque chemin.

Ne pas construire cette variante tant qu'une raison de l'essayer n'a pas été établie. Si elle devient nécessaire, relever la configuration du client pilote et préparer son retour arrière ; ne pas changer le flux Browser du realm partagé ni le client de production. Préparer une **nouvelle copie pilote**, avec des alias uniques dans le realm ; ne pas toucher à l'original ni reconstruire X509 en supprimant ses vérifications. Si la console ne permet pas de reproduire les configurations, arrêter plutôt que deviner. Vérifier également l'alias et la configuration du redirecteur IdP, les configurations et enfants des sous-flux, ainsi que l'inscription des facteurs du compte pilote.

Sur ce client isolé uniquement, tester d'abord la connexion normale et `Restrict`, puis le bouton de diagnostic : deux demandes successives avec SSO actif doivent chacune afficher et vérifier un facteur local. Tester sans cookie, OTP seul, WebAuthn seul, absence de facteur, annulation et refus `Restrict`. Un ACR 2 sans nouveau facteur, un utilisateur différent ou un `Restrict` contourné impose l'arrêt du pilote. Le diagnostic ne prouve pas le bon fonctionnement du parcours des actions : tester celui-ci séparément.

## 5. Diagnostic step-up

Ce bouton teste le parcours OIDC du **client pilote**, sans lancer d'action, sans modifier Keycloak et sans accorder d'autorisation pour une action critique. Il ne rend pas le step-up obligatoire dans le deployer.

1. Utiliser une instance deployer de préproduction connectée en OIDC au client pilote, avec le flux candidat associé **uniquement à ce client**, après comparaison de la copie avec le flux original (§4.4). La connexion fédérée normale doit déjà fonctionner. Ne pas modifier le flux Browser du realm partagé.
2. Le diagnostic est disponible sans variable d'activation lorsque l'authentification OIDC est configurée. En mode développement sans OIDC, le bouton est désactivé.
3. La valeur demandée est `DEPLOYER_STEP_UP_ACR=2` par défaut. Si votre client pilote utilise une autre valeur ACR, la définir explicitement et vérifier sa correspondance avec le niveau 2 dans Keycloak. `DEPLOYER_STEP_UP_TTL_SECONDS` limite la durée du diagnostic à 300 secondes par défaut (entier de 1 à 3600).
4. Se connecter avec le compte pilote, ouvrir **Diagnostic** par la clé à molette au-dessus de la révision du dépôt, puis cliquer sur **Tester le step-up Keycloak**. Terminer le parcours chez Keycloak avec le même compte. Le résultat apparaît sur la page Diagnostic au retour.
5. Cliquer une deuxième fois avec la session SSO toujours active : vérifier **visuellement que le second facteur est redemandé à chaque fois**. Tester aussi OTP et WebAuthn séparément, l'annulation, un compte sans facteur et les cas de refus décrits au §4.5.

Un résultat accepté indique que le jeton et le niveau ACR attendus ont été vérifiés pour le même compte et la même session ; il **ne prouve pas** à lui seul que Keycloak a effectivement demandé un nouveau facteur. Si le facteur n'apparaît pas, si `Restrict` est contourné, ou si un autre client est affecté, arrêter le pilote. Si la préparation échoue, vérifier la découverte OIDC et la disponibilité de PAR auprès de l'administrateur Keycloak, puis consulter les journaux du deployer sans partager de jetons, codes ou secrets. Si le résultat a expiré ou a déjà été consulté, recommencer le test.

### Message sur la page d'erreur Keycloak

Si Keycloak conserve le navigateur sur sa page d'erreur, le deployer ne peut pas afficher son propre message. Pour le pilote, une indication générale peut être ajoutée à la traduction Keycloak. Elle ne modifie ni le flux ni l'erreur et ne détecte pas l'absence de facteur.

Sur un **realm de préproduction isolé**, la console Keycloak 26.8.2 permet, si l'internationalisation est activée, d'utiliser **Realm Settings → Localization → Realm overrides**, de sélectionner le français, puis **Add translation** :

- Clé : `invalidUserMessage`
- Valeur : `La connexion ou la validation a échoué. Si vous tentiez une validation renforcée, vérifiez que votre compte dispose d'un facteur OTP ou WebAuthn configuré. Sinon, ou si le problème persiste, contactez votre administrateur.`

Cette surcharge concerne **tout le realm**, pas seulement le client pilote ni le step-up. Ne pas l'appliquer à un realm partagé sans accord ; relever toute valeur existante avant modification pour pouvoir la restaurer. La page **Effective message bundles** permet de vérifier la valeur effective pour le thème et le français. Tester ensuite une erreur de connexion ordinaire et le parcours de step-up, puis supprimer la surcharge ou restaurer la valeur précédente pour revenir en arrière.

**Limite importante :** dans les traductions françaises fournies par Keycloak 26.8.2, `invalidUserMessage` et `accountTemporarilyDisabledMessage` affichent tous deux « Nom d'utilisateur ou mot de passe invalide ». Le texte observé ne permet donc pas d'identifier à lui seul la clé réellement utilisée. Si la surcharge ne change pas la page, identifier le code et la clé correspondant au chemin concerné avant toute autre modification ; ne pas supposer que le compte manque de facteur ni modifier aveuglément le message d'un compte verrouillé. Vérifier également le thème actif et la langue effective.

La modification de traduction ne crée pas de bouton d'inscription et n'autorise aucune action. Le choix du premier facteur et sa procédure d'enrôlement restent soumis à la politique de sécurité du realm.

### Cas du développement local

Le mode de développement local ne simule pas Keycloak : le diagnostic exige les trois variables `OIDC_ISSUER`, `OIDC_CLIENT_ID` et `OIDC_REDIRECT_URL`.

Pour tester avec un client pilote de préproduction, renseigner dans `.env.local` les trois variables OIDC et, pour un client confidentiel, `OIDC_CLIENT_SECRET`, en suivant les noms du modèle [`.env.local.example`](../../.env.local.example). Ne pas partager le secret. L'URI de retour doit être accessible au navigateur et enregistrée exactement dans les URI de redirection valides du client pilote : par exemple `http://localhost:8080/auth/callback` si le navigateur accède au deployer local sur ce port. Si le navigateur est distant, vérifier que ce `localhost` pointe bien vers le port transféré. Utiliser uniquement une URI locale approuvée pour le client pilote, pas le client de production.

Redémarrer après configuration OIDC. Les variables déjà exportées dans le terminal priment sur `.env.local`, même si elles sont vides. `make rust-run` définit `DEPLOYER_AUTH_DEV=1`, mais le code privilégie OIDC quand les trois variables sont renseignées. Après connexion, le bouton est disponible sur la page Diagnostic. À défaut de client pilote et de compte de test, ne pas tenter ce parcours sur le realm partagé.

## 6. Paramètres à définir et vérifier lors de l'implémentation

- **Niveau d'authentification** : le deployer demandera un `acr` renforcé et vérifiera le jeton reçu. Sa valeur et sa correspondance avec le parcours fédéré restent à valider sur l'instance réelle. Un `acr` seul ne prouve pas qu'un nouveau facteur a été demandé.
- **Réutilisation du niveau** : le flux candidat utilise un *Max Age* de `0` pour la condition LoA 2. Son effet dans votre parcours fédéré reste à démontrer en préproduction ; ne pas l'ajouter au flux de production avant validation.
- **PAR** : la requête d'autorisation protégée empêche sa modification par le navigateur. Vérifier sa disponibilité et sa compatibilité avec Keycloak 26.8.2 lors des tests.
- **Durée de l'intention** : cinq minutes par défaut, configurables de 1 à 3 600 secondes par `DEPLOYER_STEP_UP_TTL_SECONDS`, pour le diagnostic et les actions.

### Parcours des actions

Pour un cluster, après l'aperçu et le récapitulatif, l'étape **Confirmation** affiche les membres, les ressources et leurs liaisons préparées. **Valider avec Keycloak** ouvre le fournisseur d'identité ; au retour, dans cette même étape, il faut saisir `redemarrer` puis cliquer sur **Lancer le redémarrage**. Le mot est vérifié lors de la soumission finale, pas lors de la préparation de l'intention. Le retour doit concerner le même sujet et les mêmes groupes que la session ; si les groupes ont changé, reconnectez-vous puis recommencez. L'API refuse une demande directe sans intention valide. Un changement des paramètres ou de l'instantané oblige à recommencer ; le plan Keycloak est aussi contrôlé avant écriture. En cas de perte de réponse de soumission, consulter l'historique avant de recommencer.

Pour un plan Keycloak, l'étape **Confirmation** de l'assistant affiche les lignes et l'empreinte préparées. Après **Valider avec Keycloak**, le retour reprend cette étape : saisir les huit premiers caractères de l'empreinte, puis cliquer sur **Appliquer le plan**. Les variables sélectionnées restent affichées dans l'étape de résultat et leur injection est déclenchée séparément après une application réussie. Elle reste hors du périmètre step-up. Les aperçus de cluster restent possibles sans step-up. Sans OIDC, les deux écritures ciblées sont indisponibles, y compris en mode développement. Sessions et intentions sont en mémoire : un redémarrage les invalide ; une seule instance web est requise.

## 7. Tests requis avant mise en production

Une fois le parcours implémenté et un flux pilote défini :

1. Vérifier la connexion normale fédérée, les groupes et le contrôle `restrict`, sans perturber les autres clients.
2. Vérifier que les détails de l'action sont affichés, puis que deux actions distinctes demandent chacune un nouveau facteur, même avec le SSO actif.
3. Tester OTP seul, WebAuthn seul, les deux facteurs et aucun facteur. L'annulation, l'échec, l'absence de facteur ou un niveau `acr` insuffisant doivent refuser l'action.
4. Tester une autre identité ou session, une intention expirée ou rejouée, un changement de cible ou de plan, ainsi que deux soumissions simultanées : aucune validation ne doit permettre une action différente ni deux admissions.
5. Tester l'enrôlement : un compte sans facteur et au seul niveau 1 ne doit pouvoir créer ni OTP ni WebAuthn, ni dans le flux, ni par `kc_action`, ni par la console de compte (voir « Verrouiller l'enrôlement du second facteur »).
6. Tester une panne Keycloak, une perte de réponse réseau et une déconnexion. Contrôler les événements et l'audit sans consigner de secrets ou de jetons.

## 8. Mise en service et retour arrière

Après validation du flux et du code en préproduction, déployer avec un pilote isolé et un plan de retour arrière. En cas d'incident, suspendre les actions critiques et utiliser la procédure d'urgence approuvée ; ne pas désactiver silencieusement le contrôle applicatif. Une configuration Keycloak seule ne protège pas le deployer.

## Références

- [Étude P5](ETUDE-STEP-UP.md).
- [Guide d'administration Keycloak : step-up](https://www.keycloak.org/docs/latest/server_admin/#_step-up-flow).
- Code Keycloak 26.8.2 : [authentificateur de cookie](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/authentication/authenticators/browser/CookieAuthenticator.java), [condition LoA](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/authentication/authenticators/conditional/ConditionalLoaAuthenticator.java) et [traitement des flux](https://github.com/keycloak/keycloak/blob/26.8.2/services/src/main/java/org/keycloak/authentication/DefaultAuthenticationFlow.java).
- [OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html).
- [RFC 9126 : Pushed Authorization Requests](https://www.rfc-editor.org/rfc/rfc9126).

La documentation `latest` peut différer de celle de la version effectivement installée.
