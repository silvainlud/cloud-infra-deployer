# Bascule vers les droits par périmètre : procédure et préparation

> **Statut : procédure préparée, aucune étape exécutée.** Rien dans ce document n'a été appliqué : pas de realm créé, pas de
> bascule, pas de suppression d'historique. Chaque étape destructive ou visible des utilisateurs exige une validation explicite.

Cette procédure applique `DROITS-PERIMETRES.md` §8. Le code est livré **inactif** (`DEPLOYER_DROITS_MODELE` absent = modèle
historique) : déployer cette version ne change rien tant que la variable n'est pas positionnée. Voir aussi `DROITS-INVENTAIRE.md`.

## Prérequis avant de basculer

1. Toutes les routes et tâches **à classer** de `DROITS-INVENTAIRE.md` sont migrées (sinon, elles sont refusées après bascule).
2. Le mapper `keycloak-extension` est validé sur Keycloak 26.8.2 (liste de validation de son README) et installé sur **tous** les
   membres du cluster Keycloak.
3. Adaptateur d'administration Keycloak (rôles, définition des groupes ; les membres se gèrent dans Keycloak) et page de gestion des accès livrés, ou groupes créés à la main.
4. Décisions de l'utilisateur ci-dessous prises.

## Décisions qui restent à l'utilisateur

- **Fédération ou création des utilisateurs** dans le realm dédié (§8 étape 3). Le `sub` OIDC change entre realms : établir une
  correspondance validée, sans fusion par e-mail. Aucun mot de passe ni secret dans le dépôt.
- **Durée du jeton d'identité** (= délai maximal de prise en compte d'un retrait de droit).
- **Droits globaux** (pipelines, Traefik, liens Coolify, confirmations, gestion des accès) : attribués à la main dans Keycloak par des
  groupes `deployer_global` ; non délégués à l'interface (décision de sécurité provisoire, spec §10).
- **Sauvegardes contenant l'historique des exécutions** (spec §10 q.4) : politique de rétention et de retour arrière.
- Compte d'administration de secours.

## Flux de step-up et de ré-authentification

À reproduire dans le realm dédié par configuration standard (aucun authenticator personnalisé) : voir `DROITS-REALM-GUIDE.md` §10 bis (avec le schéma complet du flux) et `GUIDE-KEYCLOAK-STEP-UP.md`. Prérequis de bascule : les routes `/api/step-up*` et les tâches critiques doivent être rouvertes côté code (elles sont refusées en modèle `perimetres`), sinon plus aucun plan Keycloak ni redémarrage réel de cluster n'est possible après la bascule.

## Séquence

1. **Validation (aucun effet en production)** : realm de test, client de connexion `deployer` (confidentiel, PKCE S256, mapper
   `deployer-access-mapper`), client de service dédié à l'administration des groupes (privilèges minimaux sur ce seul realm),
   rôles : créés par la synchronisation du catalogue au démarrage (`deployer_application::access_sync`), pas à la main.
2. **Comparer les accès avant/après** : pour chaque personne, droits actuels (`deployer-viewers`, `deployer-admins`,
   `deployer-keycloak*`) → groupes périmétrés équivalents. `deployer-admins` ne devient ni administrateur global ni `tous`.
3. **Rejeu à blanc** : démarrer une instance de test avec `DEPLOYER_DROITS_MODELE=perimetres` contre le realm de test ; vérifier
   connexion, déconnexion, refus hors périmètre, objets non résolus (warnings), indisponibilité de Keycloak (`503` explicite).
4. **Coupure planifiée** (validation explicite requise) : prévenir les utilisateurs ; arrêter ou terminer les tâches en cours ;
   **supprimer tout l'historique des exécutions** (tables `runs`, `run_events` et tout résultat/journal associé, hors journaux d'audit
   des domaines) ; **non réversible** — faire d'abord la sauvegarde convenue, et ne jamais la restaurer sur l'instance après coupure
   sans re-supprimer l'historique. Inventorier les restes consultables (résultats de pipelines mémorisés, caches) avant.
5. **Bascule** : changer les variables OIDC (émetteur, client, secret, URI de retour) vers le nouveau realm et positionner
   `DEPLOYER_DROITS_MODELE=perimetres` ; les anciennes sessions sont perdues au redémarrage (sessions en mémoire) : reconnexion requise.
   Reproduire les ré-authentifications/step-up avec le nouveau realm avant d'ouvrir.
6. **Retrait de l'ancien modèle** (dans un commit séparé, après validation) : supprimer `Role`, `Policy`, `Authed`, le chemin
   `AccessModel::Historique`, `Session.role`, les variables `DEPLOYER_*_GROUPS`, `legacy_ok` et les arguments `legacy: Action`.
7. **Retour arrière** : remettre l'ancien realm et retirer `DEPLOYER_DROITS_MODELE` ; l'historique supprimé n'est **pas** restauré.

## Mise à jour d'un nom de stack

Renommer une stack principale dans cloud-infra change son périmètre : les groupes portant l'ancien nom perdent leurs ressources
(l'objet devient non résolu s'il n'est plus rattaché). Procédure : renommer le dossier, mettre à jour l'attribut `perimetre` des
groupes concernés (page de gestion des accès), vérifier les warnings `objet non résolu`. Aucun renommage automatique des attributs.


## Groupes par défaut et synchronisation avant la bascule

- Le deployer crée dans le realm dédié `Deployer | Viewer`, `Deployer | Operator` et `Deployer | Administrator` (groupes universels, sans membre) après les rôles :
  voir `DROITS-PERIMETRES.md` §6.1 bis et `DROITS-REALM-GUIDE.md` §6, §7, §10.
- `DEPLOYER_DROITS_SYNC_SEULE=true` + `KEYCLOAK_DROITS_ISSUER` (explicite) permettent de les créer **avant** la bascule ; à la bascule, retirer `KEYCLOAK_DROITS_ISSUER`
  (il doit être identique à `OIDC_ISSUER`) puis poser `DEPLOYER_DROITS_MODELE=perimetres`.
- Correspondance des accès actuels : `deployer-admins` → `Deployer | Operator` ou `Deployer | Administrator` selon la personne (décision humaine, jamais automatique) ;
  `deployer-viewers` → `Deployer | Viewer`.
- Le jar de l'extension Keycloak doit être **reconstruit et redéployé** sur tous les nœuds avant d'utiliser ces groupes (nouvel attribut `deployer_universel`) : un ancien jar
  ignore le groupe, donc personne n'y aurait de droit.
