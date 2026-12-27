# Naviguer dans l'interface

## Zones principales

L'interface du deployer regroupe les fonctions suivant les catégories suivantes.

### Tableau de bord

Permet de retrouver rapidement :

- les ressources principales ;
- les dernières exécutions ;
- les opérations en cours ;
- les notifications et anomalies.

### Exécutions

Chaque exécution indique :

- son identifiant ;
- son type ;
- la ressource concernée ;
- l'état courant ;
- l'heure de lancement ;
- la durée ;
- le résultat disponible.

Cette page est le premier lieu à consulter après un échec remonté depuis GitHub Actions.

### Déploiements

Cette section permet de consulter les opérations liées aux applications et à leurs déploiements. Elle peut aussi fournir les liens vers Coolify ou vers les commits concernés.

### Sauvegardes

Permet de suivre la synchronisation des sauvegardes et de consulter les objets détectés comme créés, inchangés, mis à jour ou orphelins.

### Conformité

La conformité rassemble les actions qui doivent être proposées dans le dépôt d'infrastructure :

- les liaisons entre les stacks et les ressources Coolify ;
- les éléments à confirmer dans les diagrammes.

Ces changements passent par une pull request. Ils ne sont pas appliqués directement sur la branche principale.

### Confirmations

Permet de confirmer ou infirmer les flux marqués comme incertains dans la configuration réseau.

Une décision peut être :

- `confirmer` : la déclaration incertaine est retirée ;
- `infirmer` : le flux concerné est supprimé ;
- `attente` : aucune décision finale n'est prise.

### Keycloak

Permet de consulter l'état des clients gérés ou liés aux realms autorisés, selon les droits du compte connecté.

Les secrets ne sont pas affichés. Les clients système restent en lecture seule.

Pour déclarer ou lier un client, consultez [Configurer un client Keycloak](configuration/client-keycloak.md).

### Clusters

L'état des clusters est mesuré au démarrage, puis toutes les 15 minutes. Une nouvelle lecture est également programmée quelques secondes après
une opération susceptible de modifier l'infrastructure ou après une synchronisation du dépôt ayant modifié le clone (ou dont l'issue est incertaine).
Le bouton « Lire l'état » permet une lecture immédiate.
L'heure affichée correspond à la dernière mesure ; un état périmé est signalé et ne doit pas être interprété comme un état actuel. Les modifications
effectuées directement dans Coolify sont détectées lors de la prochaine lecture périodique ou manuelle.

## Droits

Les droits dépendent des groupes Keycloak attribués au compte.

- le rôle lecteur permet surtout de consulter ;
- le rôle opérateur permet d'exécuter les opérations autorisées ;
- certaines opérations demandent un rôle administrateur ;
- une confirmation forte ou une ré-authentification peut être demandée pour les actions critiques.

Si une action est désactivée, vérifiez d'abord le périmètre, le mode d'écriture et les groupes associés à votre compte.
