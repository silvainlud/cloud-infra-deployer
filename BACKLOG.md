# Backlog

## Priorités proposées

Priorités restantes, dans un ordre indicatif selon le risque opérationnel, la sécurité et les blocages constatés. Les identifiants restent stables et ne sont pas renumérotés lorsqu'une priorité est terminée. Il reste à valider l'ordre avec les personnes concernées.

1. **P3 — Corriger l'injection des variables masquées Coolify** : permettre l'écriture d'une nouvelle valeur masquée sans devoir modifier la variable une première fois manuellement.
2. **P5 — Renforcer l'authentification des actions critiques** : exiger une validation step-up via Keycloak (OTP ou WebAuthn), liée à l'utilisateur et à l'action, à usage unique et limitée dans le temps.
3. **P6 — Inventorier et contrôler les images Docker et leurs vulnérabilités** : centraliser les images et leurs versions, détecter les CVE avec une technologie open source et empêcher en CI le déploiement d'images vulnérables selon une politique configurable.
4. **P7 — Ajouter des droits par périmètre** : limiter la consultation et les actions d'un utilisateur aux stacks et ressources qui lui sont attribuées.
5. **P8 — Mettre en place la rotation sécurisée des clés Keycloak** : sélectionner les clients concernés, maintenir une période de transition pendant laquelle les anciens tokens restent valides et vérifier la bonne prise en compte des nouvelles clés.
6. **P9 — Rendre la gestion des orphelins précise et sélective** : indiquer où chaque orphelin a été trouvé et permettre de supprimer uniquement les éléments explicitement sélectionnés.
7. **P10 — Compléter les synthèses de pipeline** : identifier les pipelines sans synthèse et fournir un résumé utile pour chacun.

## Priorités terminées

- **P1 — Préserver les comptes de service Keycloak — terminé et validé** : l'activation et les affectations de rôles restent manuelles. Le plan ignore `serviceAccountsEnabled`, l'adoption et la réconciliation conservent l'état relu, et un nouveau client ne voit pas son compte de service activé automatiquement, même avec le profil `service` (commit `3e4c947`). Tests réussis sur doublure et fonctionnement confirmé par l'utilisateur. La suppression explicitement sélectionnée d'une définition de rôle client peut retirer ce rôle à tous ses détenteurs, notamment aux comptes de service.
- **P2 — Fiabiliser le rafraîchissement des clusters — terminé et validé** : lecture au démarrage, toutes les 15 minutes et 5 secondes après une modification pertinente ; correction de l'alias Coolify `projet` / `PROJECT`, signalement des lectures périmées ou en échec et affichage de la date de mesure (commit `3cfd598`). Tests ciblés réussis et fonctionnement confirmé par l'utilisateur.
- **P4 — Limiter les informations exposées sur les clients systèmes Keycloak — terminé et validé** : l'inventaire, les cartes, les panneaux et l'API de fiche ne retournent pour les clients système que l'identifiant, le realm et la raison de protection. Le nom, l'UUID, les URLs, le protocole, l'état, les comptes de service, les redirections, rôles, mappers et configuration détaillée ne sont ni exposés ni lus. Suite Keycloak Rust réussie et type-check frontend réussi ; fonctionnement confirmé par l'utilisateur.

## Tâches candidates au traitement en parallèle

Travaux à faible dépendance avec les chantiers fonctionnels, pouvant avancer en parallèle lorsqu'ils sont isolés dans des fichiers ou périmètres distincts. Avant de les lancer, vérifier qu'ils ne modifient pas les mêmes fichiers, contrats ou comportements qu'un autre chantier actif ; sinon, les replanifier ou les découper.

- **Documentation utilisateur — première version livrée** : les parcours, les six GitHub Actions et les guides de configuration, notamment déploiement, sauvegardes, crons et clients Keycloak, sont disponibles dans [docs/utilisateurs](docs/utilisateurs/) (commits `c9cc4ed`, `d58fd25` et `d63a422`). Reste à compléter et relire la couverture des fonctionnalités et des parcours externes, en conservant les spécifications existantes.
- **Lecteur de documentation — première version livrée et validée** : les fichiers Markdown sont intégrés au déployer avec catalogue, recherche, logos, fil d'Ariane et sommaire hiérarchique suivant la section active, y compris sur mobile (commits `f434b3c` et `d63a422`). La documentation Markdown reste la source de contenu ; MDX et les composants interactifs restent optionnels.

## Identité, clients et autorisations

- **P5 — Renforcer l'authentification des actions critiques** : afficher les détails de l'action puis demander une authentification step-up auprès de Keycloak (OTP ou WebAuthn). Vérifier côté serveur que la validation est liée à l'utilisateur et à l'action précise, qu'elle est suffisamment récente et à usage unique. Refuser l'action si la validation est annulée, échoue ou ne satisfait pas le niveau requis ; une nouvelle action nécessite une nouvelle validation.
- **P7 — Gérer les droits par périmètre** : attribuer des droits sur des stacks ou ressources précises. Un utilisateur autorisé sur la stack LOSC, par exemple, ne doit consulter que les informations et actions permises pour ce périmètre.
- **P8 — Faire tourner les clés des clients Keycloak** : permettre de sélectionner les clients concernés, de renouveler leurs clés de manière sécurisée et de conserver les anciens tokens pendant une période de transition.
- **Amélioration du flux Keycloak** : retenir les pistes de l'audit du 30/12 (section « Améliorer le flux Keycloak lui-même »). Utiliser le flux officiel avec l'exécution Cookie en Alternative à la racine ; ne proposer que WebAuthn au niveau 2 ; définir un default ACR et un `acr_loa_map` ; contrôler `auth_time` et `sid` côté serveur ; réduire la surface d'enrôlement ; étendre le step-up à l'injection, à l'adoption et à la suppression. Envisager aussi l'ajout d'un plugin Keycloak (« run plugin ») pour certaines étapes du flux et, éventuellement, un niveau 3 d'authentification.
- Ajouter des clients Keycloak depuis l'interface, pour des stacks déployées ou non. La modification doit être proposée dans une Pull Request ; après validation et fusion, le déployer doit pouvoir appliquer le changement depuis l'interface.
- Autoriser les clients Keycloak sans URL, notamment pour les clients utilisés uniquement pour des interactions Machine-to-Machine.

## Déploiements et exploitation

- **P10 — Compléter les synthèses de pipeline** : revoir les pipelines qui ne disposent pas de synthèse et fournir pour chacun un résumé compréhensible de son résultat.
- **P9 — Améliorer l'analyse et la suppression des orphelins** : préciser pour chaque orphelin l'outil concerné, le fichier ou l'emplacement, le contexte et la raison de la détection. Ajouter une suppression depuis l'interface, après sélection explicite de chaque élément ; ne pas supprimer tous les orphelins en une seule action implicite.
- Voir l'historique de déploiement d'une application sur une page dédiée : versions et dates de déploiement, état actuel, erreurs rencontrées, ressources associées et possibilité de revenir à une version précédente lorsque cela est sûr. Afficher également une timeline des événements liés au déploiement.
- Améliorer les liens vers Coolify afin qu'ils ouvrent directement la ressource concernée plutôt que la page d'accueil.

## Secrets et intégrations

- **P3 — Corriger l'injection des variables masquées Coolify** : lors de l'ajout d'un nouveau client avec injection, permettre au déployer d'écrire la valeur d'une variable d'environnement masquée sans demander une première modification manuelle. Investiguer notamment le cas où le plan signale une valeur masquée que Coolify ne permet pas de lire (droits `read:sensitive` du jeton ou variable affichée une seule fois).

## Conformité et vulnérabilités

- Revoir le design des pages de conformité.
- **P6 — Centraliser l'inventaire des images Docker** : recenser les images utilisées par les stacks et applications, leurs versions déclarées dans les fichiers Compose et les versions plus récentes disponibles dans les registres accessibles. Prévoir une configuration des règles de mise à jour par image, notamment pour éviter les montées de version majeure non souhaitées (par exemple PostgreSQL). Attention on ne fait aucune mise à jour (pas de rédploiement ni de modification automatique des images ni de PR).
- **P6 — Détecter les CVE et contrôler les déploiements** : afficher les images vulnérables, s'appuyer sur une technologie open source et ajouter un contrôle CI empêchant le déploiement d'images présentant des vulnérabilités selon des règles configurables.
  - Fait (spec `docs/rust/IMAGES-DOCKER-EVOLUTION.md`) : inventaire en cache, versions avec âge minimal, analyse Trivy par worker, fiche de détail, assistant de pull request. Reste : contrôle CI bloquant les déploiements d'images vulnérables, image du worker dans le workflow de release.
- **Historique des vulnérabilités** : conserver, pour chaque CVE, les dates de première détection, de correction et de réapparition éventuelle, les images et applications concernées ainsi que le délai de résolution. Proposer une chronologie permettant de suivre l'évolution des vulnérabilités et leur traitement.
- Ajouter dans la navigation de conformité un indicateur du nombre de Pull Requests ouvertes spécifiquement pour corriger des CVE. La page correspondante doit permettre de consulter toutes les Pull Requests.
- **Exceptions documentées** : permettre d'accepter temporairement une image ou une vulnérabilité, avec une justification, un responsable et une date d'expiration.

## Interface et productivité

- Ajouter une recherche globale permettant de retrouver applications, stacks, secrets (sans en révéler les valeurs), clients, images Docker, orphelins et ressources Coolify.
- **Favoris et vues personnalisées** : permettre à chaque utilisateur de mettre en favoris les applications et stacks fréquemment consultées et d'enregistrer des vues avec leurs filtres et critères de tri.
- Revoir le wizard de liaison d'une ressource Coolify pour harmoniser son design avec le reste de l'interface et rendre le parcours plus intuitif.

## Notifications

- Étudier un système de notifications pertinentes et dédupliquées pour les échecs de déploiement, nouvelles CVE critiques, dérives, secrets bientôt expirés et indisponibilités de clusters.
- Commencer par les notifications par e-mail, tout en permettant d'ajouter d'autres canaux par la suite.
- Permettre à chaque utilisateur de choisir les canaux et les périmètres pour lesquels il souhaite recevoir des notifications.

## Documentation

- Compléter et relire la documentation utilisateur Markdown intégrée au déployer au fil des évolutions, en conservant les fichiers de spécifications existants et en évitant les sources de vérité dupliquées.
- Envisager des composants interactifs ou des exemples dynamiques (MDX si nécessaire). Les outils d'aide à la création de fichiers YAML sont une amélioration ultérieure et optionnelle.
