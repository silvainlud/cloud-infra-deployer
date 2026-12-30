# P5 — Étude : authentification renforcée des actions critiques

**Statut : raccordement applicatif réalisé ; validation sur le pilote Keycloak encore nécessaire avant production.** Le [guide Keycloak associé](GUIDE-KEYCLOAK-STEP-UP.md) décrit la configuration Keycloak **26.8.2** et les vérifications restant à faire.

Un diagnostic disponible en OIDC depuis la page Diagnostic teste le retour Keycloak sans variable d'activation. Son résultat ne permet pas de lancer d'action et ne prouve pas à lui seul qu'un facteur a été redemandé. Voir le [guide](GUIDE-KEYCLOAK-STEP-UP.md#5-diagnostic-step-up).

Le redémarrage réel capture la définition et les liaisons Coolify. L'admission et l'exécution les comparent à l'état courant avant toute action, puis utilisent les données vérifiées même si le dépôt change pendant l'exécution.

L'utilisateur précise que le realm de connexion délègue l'authentification à un **IdP OpenID Connect autre que Keycloak**, sans mot de passe local, et utilise le flux Browser personnalisé **`restrict`**. Il souhaite que le second facteur soit vérifié par le Keycloak du deployer. Après inscription d'un facteur local, il rapporte deux demandes successives réussies sur le flux pilote avec facteur redemandé et jeton accepté. Les autres cas, notamment le contrôle Restrict, restent à vérifier avant toute activation.

Le choix actuel est d'inscrire le facteur séparément dans Keycloak, puis de relancer une demande de validation. L'utilisateur rapporte avoir ajouté une branche `Deny access` avec un message et testé avec succès les cas avec et sans facteur ; la structure exacte de cette branche n'a pas été vérifiée indépendamment. L'inscription initiale est verrouillée côté realm : actions requises d'enrôlement désactivées hors fenêtre administrateur, sinon un compte au seul niveau 1 s'inscrirait son propre facteur et obtiendrait `acr=2`. Voir le [guide](GUIDE-KEYCLOAK-STEP-UP.md#inscription-du-facteur-hors-parcours-step-up).

Le répartiteur valide les paramètres avant création d'une intention, sans créer de tâche ; les aperçus et autres pipelines sont exclus. Le callback vérifie le jeton et le sujet. L'admission exige et consomme atomiquement l'intention liée à la session, aux paramètres et à l'instantané exacts. L'application du plan Keycloak revérifie son empreinte, sa péremption, la sélection et les données avant écriture. Une intention consommée ne peut être réutilisée, même si la tâche est ensuite refusée.

L'export partiel confirme que le flux du realm est `Restrict browser` et contient un contrôle obligatoire `restrict-client-auth-authenticator` à préserver. Le 2DA visible est dans la branche du formulaire local, alternative au redirecteur d'identité et au cookie ; il ne démontre pas un second facteur local après connexion fédérée. L'utilisateur indique que le client du deployer ne surcharge pas ce flux ; aucun client n'étant inclus dans l'export, ce point n'a pas été vérifié indépendamment.

## Objectif et limites

Avant chaque action critique, présenter son contenu, puis obtenir auprès de Keycloak une authentification renforcée (OTP ou WebAuthn). Le serveur ne doit accepter qu'une validation récente, liée à la session, à l'identité et à cette action précise, et consommable une seule fois. Une annulation ou une erreur refuse l'action. Les rôles, les modes d'écriture, les contrôles métier et les confirmations explicites existants restent nécessaires.

La validation porte sur l'action présentée par le deployer : Keycloak authentifie l'utilisateur, mais n'affiche pas nécessairement les détails de l'opération et ne signe pas une transaction contenant ces détails. Ce mécanisme n'est donc pas une signature de transaction résistante à un navigateur compromis ou à un attaquant contrôlant la session applicative. L'OTP reste exposé au phishing ; WebAuthn est préférable lorsque les équipements et la politique le permettent.

## État observé

- L'interface utilise une session serveur opaque, en mémoire, valable huit heures ; son cookie est `HttpOnly`, `SameSite=Lax` et `Secure` si l'URL de rappel est HTTPS ([auth.rs](../../rust/web/src/auth.rs), [routes.rs](../../rust/web/src/routes.rs)). Les sessions et les connexions en cours disparaissent au redémarrage et ne sont pas partagées entre instances.
- La connexion OIDC utilise le code d'autorisation avec PKCE S256, `state` et `nonce`. Le jeton d'identité est vérifié, mais la validation actuelle ne contrôle ni `acr` ni `auth_time` ([oidc.rs](../../rust/adapters/src/oidc.rs)).
- La « réauthentification » actuelle utilise `prompt=login` et `max_age=0` puis crée une nouvelle session. Les vérifications Keycloak et cluster se basent sur l'âge de cette session ; une connexion normale récente peut aussi satisfaire ce contrôle. Aucun second facteur, lien à l'action ou usage unique n'est démontré ([keycloak_api.rs](../../rust/web/src/keycloak_api.rs), [cluster_api.rs](../../rust/web/src/cluster_api.rs)).
- Les tâches de l'interface passent par `POST /api/tasks`, qui applique les contrôles propres aux pipelines Keycloak et cluster ([tasks_api.rs](../../rust/web/src/tasks_api.rs)). Les décisions et brouillons ont également des routes directes.
- L'écoute GitHub possède son propre routeur et son authentification OIDC GitHub ; certaines opérations comparables, notamment le redémarrage de cluster, existent aussi sous une pipeline distincte ([gateway.rs](../../rust/web/src/gateway.rs), [pipelines.rs](../../rust/application/src/cluster/pipelines.rs)). Le step-up humain de l'interface ne protège pas automatiquement ce canal.
- Le mode `DEPLOYER_AUTH_DEV=1` est une identité locale sans Keycloak. Il ne prouve aucun second facteur et ne doit jamais constituer un contournement en production.

## Périmètre initial validé

La liste suivante identifie les opérations serveur, pas seulement les boutons. Le choix de l'utilisateur concerne l'interface et les deux actions indiquées. Les contrôles existants des autres actions restent en place sans être présentés comme une protection step-up.

| Surface | Décision |
|---|---|
| `cluster-redemarrage` | Protéger l'exécution réelle ; laisser la lecture et l'aperçu sans step-up. Conserver les contrôles de droits et confirmations existants. |
| `keycloak-application` | Protéger l'application réelle d'une configuration Keycloak ; conserver plan, empreinte, sélection et confirmations. Vérifier les paramètres et les effets exacts lors de la réalisation. |
| Autres actions, notamment adoption, suppression et injection Keycloak, déploiements, PR et brouillons | Hors du périmètre initial du nouveau step-up ; les protections déjà en place restent inchangées. |
| GitHub Actions et autres accès non interactifs | Hors du step-up humain de l'interface ; protections et politique d'approbation propres à définir et vérifier séparément. Ne pas annoncer une couverture globale tant que ce canal reste ouvert. |

Les deux opérations retenues doivent être identifiées côté serveur, sans indicateur de criticité fourni par le navigateur ; une variante non prise en charge d'une opération protégée doit être refusée. Une simulation ne doit pas pouvoir être transformée en exécution avec la même validation. Toute extension du périmètre exige une décision explicite.

## Parcours et contrat proposés

1. L'utilisateur choisit l'opération. Le serveur vérifie ses droits et prépare une **intention immuable** : type, cible, paramètres effectifs, version de schéma et, pour un plan ou brouillon, révision ou empreinte du contenu exact. Les secrets ne sont ni affichés ni journalisés. Si une valeur sensible conditionne l'action, la liaison doit néanmoins couvrir sa valeur effective sans la divulguer ; éviter de stocker une empreinte exploitable de secrets faibles.
2. L'interface affiche ces détails et demande explicitement la validation. Le serveur crée une intention à identifiant aléatoire, liée à l'émetteur OIDC, au `sub`, à la session courante et à un état OIDC à usage unique, puis lance un nouveau parcours Keycloak pour cette intention. Décision : expiration technique après **5 minutes**, configurable côté deployer. Cette durée borne une intention abandonnée ; ce n'est pas une fenêtre autorisant plusieurs actions.
3. La requête OIDC demande un `acr` de niveau renforcé comme revendication essentielle. Utiliser une requête d'autorisation protégée contre la modification par le navigateur : **PAR** est recommandé, sous réserve de compatibilité et de tests avec la version déployée. Le flux Keycloak doit exiger le facteur à chaque demande de ce niveau, sans réutilisation SSO du second facteur. `prompt=login` ou `max_age=0` seuls ne démontrent pas le second facteur.
4. Au retour, le serveur consomme atomiquement l'état OIDC, échange le code avec PKCE et vérifie signature, émetteur configuré, audience et client autorisé selon OIDC, expiration, `nonce`, `sub`, `acr` exact attendu et cohérence de la session. Si une fraîcheur `auth_time` est exigée, contrôler sa présence et sa valeur : il ne faut pas supposer que ce champ prouve à lui seul l'heure du second facteur. Vérifier par intégration que la combinaison PAR, flux LoA et politique de durée impose effectivement un nouveau facteur à chaque intention.
5. Si les vérifications réussissent, rendre l'intention prête, sans octroyer de privilège général à la session. Avant le démarrage effectif, recontrôler le rôle et les règles métier, les délais, la session, l'intention et la version du contenu ; toute modification impose une nouvelle validation et un nouvel aperçu. Une révocation externe des groupes Keycloak durant la session nécessite une stratégie explicite de rafraîchissement ou de durée de validité : le rôle en mémoire actuel n'est pas une preuve de révocation instantanée.
6. Consommer l'autorisation **atomiquement avant l'admission de la tâche**, en même temps que l'enregistrement de la demande lorsque le stockage le permet. Deux requêtes concurrentes ne doivent jamais produire deux admissions. Un échec après consommation ne rend pas la validation réutilisable : afficher le résultat connu et exiger une nouvelle validation pour un nouvel essai. Définir précisément la reprise en cas de réponse réseau perdue et d'état d'admission inconnu ; ne pas relancer à l'aveugle.

La preuve n'est pas un jeton Keycloak transmis au front ni un simple booléen dans la requête. Le navigateur ne fournit qu'un identifiant opaque ; le serveur retrouve et contrôle l'intention qu'il a lui-même créée. Empêcher l'accès à une intention d'une autre session, même du même utilisateur.

## Stockage, disponibilité et exploitation

- Choisir un stockage partagé avec expiration et consommation atomique si plusieurs instances sont utilisées ; SQLite n'offre ces garanties entre instances que si elles utilisent réellement la même base et un déploiement compatible. Ne pas supposer qu'un fichier local par conteneur est partagé. Les sessions actuelles en mémoire imposent aussi une affinité de session ou une refonte partagée.
- Invalider les intentions lors de la déconnexion, d'une expiration, d'une annulation ou d'un changement d'identité ; nettoyage périodique et limites de nombre pour éviter l'accumulation. Keycloak ou le stockage indisponible : refus explicite, jamais de repli silencieux.
- Journaliser création, succès, refus, expiration, consommation et identifiant de tâche, avec sujet stable, type et cible non sensible ; jamais OTP, jetons, secrets, code OIDC ni paramètres confidentiels. Conserver une corrélation exploitable sans exposer de preuve réutilisable.
- Pour le développement, préférer des tests sur doubles OIDC ; tout mode de simulation doit être explicitement local, visible, désactivé et interdit en production. Une option permettant de désactiver silencieusement le contrôle en production n'est pas acceptable.

## Plan de réalisation après validation

1. Confirmer les contraintes de déploiement et la version Keycloak ; vérifier le comportement réel du flux OTP ou WebAuthn en préproduction.
2. Définir le modèle d'intention et son stockage, les transitions, le contrat d'erreurs et les garanties d'atomicité. Résoudre le cas des plans et brouillons modifiés après affichage.
3. Adapter le client OIDC et le retour step-up, sans remplacer la session courante par celle d'un autre compte ; conserver les contrôles des connexions ordinaires. Ajouter PAR si confirmé.
4. Ajouter un point d'admission serveur commun pour chaque opération retenue, sans modifier la protection des lectures ni des canaux non concernés. Adapter les écrans et le retour après authentification.
5. Tester, documenter l'exploitation, puis déployer progressivement en préproduction ; activer en production seulement après tests réels et décision explicite. Mettre à jour la documentation utilisateur lorsque le parcours existera.

## Critères d'acceptation

- Chaque exécution critique protégée demande une nouvelle authentification OTP ou WebAuthn, même après une validation précédente ; une connexion normale récente ne suffit pas.
- Sans preuve, avec une preuve expirée, déjà consommée, annulée, associée à un autre compte, une autre session, une autre cible, des paramètres modifiés ou une ancienne version de plan : aucune action n'est admise.
- Un jeton avec `acr` absent ou insuffisant, un `nonce`, un `state`, un émetteur ou une audience incorrects, ou un code rejoué est refusé. Tester la modification des paramètres d'autorisation dans le navigateur.
- Deux soumissions simultanées d'une même intention produisent au plus une tâche ; tester expiration, panne de stockage, redémarrage, déconnexion, panne Keycloak et réponse réseau perdue.
- Vérifier les accès directs à l'API, pas seulement les écrans ; préserver les droits et contrôles métier, les aperçus et les parcours non critiques. Tester avec deux comptes, plusieurs onglets et, si prévu, plusieurs instances.
- En préproduction, relever des preuves non sensibles des tests OTP et WebAuthn retenus, y compris absence de facteur, annulation et refus ; confirmer que le second facteur est réellement redemandé lors de deux actions successives.

## Décisions actées et points restant à préciser

- **Acté** : application de configuration Keycloak et redémarrage réel de cluster depuis l'interface ; OTP ou WebAuthn au choix ; une nouvelle validation pour chaque action ; expiration technique configurable de l'intention, cinq minutes par défaut ; Keycloak 26.8.2, une seule instance web et connexion fédérée sans mot de passe local selon l'utilisateur.
- **À préciser** : comportement des reprises ; realm de connexion, disponibilité effective de PAR et contraintes de fédération/SSO ; politique de récupération d'un facteur perdu, révocation des droits et procédure d'urgence hors application. Si le déploiement devient multi-instance, les sessions et intentions devront être partagées avant de garantir l'usage unique.

Voir le [guide de préparation Keycloak](GUIDE-KEYCLOAK-STEP-UP.md). Sources principales : [administration Keycloak : step-up](https://www.keycloak.org/docs/latest/server_admin/#_step-up-flow) et [OpenID Connect Core](https://openid.net/specs/openid-connect-core-1_0.html). Les versions `latest` peuvent évoluer : vérifier la documentation de la version effectivement déployée.
