# Gérer la conformité des liaisons Coolify

La page **Liens Coolify** permet de vérifier les relations entre les stacks du dépôt d'infrastructure et les ressources Coolify correspondantes.

## États possibles

Une stack peut être :

- **liée** : une ressource correspondante est configurée ;
- **manquante** : aucun lien n'est trouvé ;
- **incohérente** : le lien existe mais ne correspond pas à la stack ;
- **illisible** : la configuration locale ou distante ne peut pas être analysée ;
- **non vérifiable** : les informations Coolify nécessaires ne sont pas accessibles.

## Lier une stack

1. Choisissez la stack à corriger.
2. Cliquez sur **Choisir…** ou sur l'assistant de liaison.
3. Sélectionnez une ressource Coolify disponible.
4. Vérifiez l'aperçu du fichier proposé.
5. Ajoutez la modification au brouillon.

Une ressource déjà liée à une autre stack ne peut pas être sélectionnée.

## Créer une pull request

Les modifications sont conservées dans un brouillon séparé. Après validation :

- une branche `liens-coolify/...` est créée ;
- les fichiers `.coolify.yaml` concernés sont proposés dans un seul commit ;
- une pull request est ouverte vers la branche principale ;
- le dépôt n'est jamais modifié directement sur la branche principale.

## Vérifications à effectuer

Avant de confirmer :

- l'équipe Coolify correspond à la stack ;
- l'identifiant de ressource est exact ;
- le chemin du compose correspond au dossier de la stack ;
- aucune autre stack n'utilise déjà la ressource ;
- le contenu du fichier reste lisible et respecte son format.

Si le clone du dépôt est périmé, actualisez-le avant de créer la proposition.
