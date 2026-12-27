# Backlog

## 10 premières priorités proposées

Ordre indicatif proposé selon le risque opérationnel, la sécurité et les blocages constatés. Il reste à valider avec les personnes concernées.

1. **P1 — Préserver les comptes de service Keycloak** : ne jamais modifier les comptes de service ni leurs rôles lorsqu'ils ne sont pas gérés par les fichiers YAML. Le plan ne doit notamment pas proposer de désactiver `serviceAccountsEnabled` si cet état est volontairement géré manuellement.
2. **P2 — Fiabiliser le rafraîchissement des clusters** : corriger la récupération de l'état réel et la déclencher au démarrage, périodiquement et quelques secondes après toute modification susceptible d'affecter le cluster.
3. **P3 — Corriger l'injection des variables masquées Coolify** : permettre l'écriture d'une nouvelle valeur masquée sans devoir modifier la variable une première fois manuellement.
4. **P4 — Limiter les informations exposées sur les clients systèmes Keycloak** : n'afficher que les informations infrastructurelles nécessaires, comme l'identifiant et le realm, sans révéler de secrets ni de configuration sensible.
5. **P5 — Renforcer l'authentification des actions critiques** : exiger une validation step-up via Keycloak (OTP ou WebAuthn), liée à l'utilisateur et à l'action, à usage unique et limitée dans le temps.
6. **P6 — Inventorier et contrôler les images Docker et leurs vulnérabilités** : centraliser les images et leurs versions, détecter les CVE avec une technologie open source et empêcher en CI le déploiement d'images vulnérables selon une politique configurable.
7. **P7 — Ajouter des droits par périmètre** : limiter la consultation et les actions d'un utilisateur aux stacks et ressources qui lui sont attribuées.
8. **P8 — Mettre en place la rotation sécurisée des clés Keycloak** : sélectionner les clients concernés, maintenir une période de transition pendant laquelle les anciens tokens restent valides et vérifier la bonne prise en compte des nouvelles clés.
9. **P9 — Rendre la gestion des orphelins précise et sélective** : indiquer où chaque orphelin a été trouvé et permettre de supprimer uniquement les éléments explicitement sélectionnés.
10. **P10 — Compléter les synthèses de pipeline** : identifier les pipelines sans synthèse et fournir un résumé utile pour chacun.

## Tâches candidates au traitement en parallèle

Travaux à faible dépendance avec les chantiers fonctionnels, pouvant avancer en parallèle lorsqu'ils sont isolés dans des fichiers ou périmètres distincts. Avant de les lancer, vérifier qu'ils ne modifient pas les mêmes fichiers, contrats ou comportements qu'un autre chantier actif ; sinon, les replanifier ou les découper.

- **Restructuration de la documentation pour les utilisateurs** : à partir de la documentation existante, construire une documentation destinée aux utilisateurs externes du déployer plutôt qu'aux développeurs du projet. Organiser son contenu autour des parcours d'utilisation, des fonctionnalités, des configurations et des exemples utiles ; clarifier les explications et retirer de cette documentation les notes de développement, décisions internes et références à Claude. Conserver les fichiers de spécifications existants. Cette tâche reste limitée au contenu documentaire ; l'intégration dans le déployer et les changements de comportement sont exclus. La découper en sections indépendantes si nécessaire pour limiter le contexte et les conflits avec les autres travaux.
- **Pages de documentation à partir de fichiers Markdown ou MDX** : créer dans le déployer des pages qui chargent et affichent les fichiers de documentation comme source unique de contenu. Réaliser cette intégration séparément de la rédaction, avec un périmètre et des fichiers distincts des autres chantiers ; coordonner les points partagés comme la navigation avant de commencer. Les composants interactifs restent optionnels.

## Identité, clients et autorisations

- **P1 — Préserver les comptes de service Keycloak** : lors de l'onboarding ou de la réconciliation, respecter l'état configuré manuellement des comptes de service qui ne sont plus décrits dans les fichiers YAML. Ne pas supprimer leurs rôles ni modifier leur activation. En particulier, éviter les plans proposant une modification non souhaitée de `serviceAccountsEnabled`.
- **P4 — Protéger les détails des clients systèmes** : dans l'interface des clients Keycloak, limiter les informations visibles pour les clients systèmes à leurs métadonnées infrastructurelles nécessaires (par exemple l'identifiant et le realm). Ne pas exposer les secrets ni les configurations sensibles.
- **P5 — Renforcer l'authentification des actions critiques** : afficher les détails de l'action puis demander une authentification step-up auprès de Keycloak (OTP ou WebAuthn). Vérifier côté serveur que la validation est liée à l'utilisateur et à l'action précise, qu'elle est suffisamment récente et à usage unique. Refuser l'action si la validation est annulée, échoue ou ne satisfait pas le niveau requis ; une nouvelle action nécessite une nouvelle validation.
- **P7 — Gérer les droits par périmètre** : attribuer des droits sur des stacks ou ressources précises. Un utilisateur autorisé sur la stack LOSC, par exemple, ne doit consulter que les informations et actions permises pour ce périmètre.
- **P8 — Faire tourner les clés des clients Keycloak** : permettre de sélectionner les clients concernés, de renouveler leurs clés de manière sécurisée et de conserver les anciens tokens pendant une période de transition.
- Ajouter des clients Keycloak depuis l'interface, pour des stacks déployées ou non. La modification doit être proposée dans une Pull Request ; après validation et fusion, le déployer doit pouvoir appliquer le changement depuis l'interface.
- Autoriser les clients Keycloak sans URL, notamment pour les clients utilisés uniquement pour des interactions Machine-to-Machine.

## Déploiements et exploitation

- **P2 — Fiabiliser le rafraîchissement de l'état des clusters** : investiguer pourquoi l'état affiché ne correspond pas à celui du cluster et corriger la collecte. Mettre à jour l'état automatiquement au démarrage du déployer, à intervalle régulier et quelques secondes après toute modification susceptible d'affecter le cluster. Le mécanisme doit tolérer les erreurs temporaires et rendre visible la date du dernier rafraîchissement réussi.
- **P10 — Compléter les synthèses de pipeline** : revoir les pipelines qui ne disposent pas de synthèse et fournir pour chacun un résumé compréhensible de son résultat.
- **P9 — Améliorer l'analyse et la suppression des orphelins** : préciser pour chaque orphelin l'outil concerné, le fichier ou l'emplacement, le contexte et la raison de la détection. Ajouter une suppression depuis l'interface, après sélection explicite de chaque élément ; ne pas supprimer tous les orphelins en une seule action implicite.
- Voir l'historique de déploiement d'une application sur une page dédiée : versions et dates de déploiement, état actuel, erreurs rencontrées, ressources associées et possibilité de revenir à une version précédente lorsque cela est sûr. Afficher également une timeline des événements liés au déploiement.
- Améliorer les liens vers Coolify afin qu'ils ouvrent directement la ressource concernée plutôt que la page d'accueil.

## Secrets et intégrations

- **P3 — Corriger l'injection des variables masquées Coolify** : lors de l'ajout d'un nouveau client avec injection, permettre au déployer d'écrire la valeur d'une variable d'environnement masquée sans demander une première modification manuelle. Investiguer notamment le cas où le plan signale une valeur masquée que Coolify ne permet pas de lire (droits `read:sensitive` du jeton ou variable affichée une seule fois).

## Conformité et vulnérabilités

- Revoir le design des pages de conformité.
- **P6 — Centraliser l'inventaire des images Docker** : recenser les images utilisées par les stacks et applications, leurs versions déployées et les versions plus récentes disponibles. Prévoir une configuration des règles de mise à jour par image, notamment pour éviter les montées de version majeure non souhaitées (par exemple PostgreSQL).
- **P6 — Détecter les CVE et contrôler les déploiements** : afficher les images vulnérables, s'appuyer sur une technologie open source et ajouter un contrôle CI empêchant le déploiement d'images présentant des vulnérabilités selon des règles configurables.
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

- Centraliser les informations destinées aux utilisateurs dans une documentation Markdown ou MDX intégrée au déployer, en conservant les fichiers de spécifications existants et en évitant les sources de vérité dupliquées.
- Envisager des composants interactifs ou des exemples dynamiques (MDX si nécessaire). Les outils d'aide à la création de fichiers YAML sont une amélioration ultérieure et optionnelle.
