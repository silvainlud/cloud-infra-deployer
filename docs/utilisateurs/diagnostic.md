# Diagnostic d'une opération

## Première vérification

1. Ouvrez le résumé du run GitHub.
2. Récupérez l'identifiant affiché dans le résumé.
3. Ouvrez la page *Exécutions* de l'interface si elle est disponible.
4. Comparez la dernière étape exécutée avec l'état attendu.
5. Corrigez la configuration ou relancez uniquement après avoir identifié la cause.

## Erreurs fréquentes

### Jeton OIDC refusé

Vérifiez :

- `permissions: id-token: write` ;
- l'environnement déclaré dans le job ;
- l'environnement autorisé pour la ressource ;
- la référence autorisée du dépôt ;
- l'audience OIDC, qui est normalement `deploy-gateway`.

### Alias ou ressource inconnue

Vérifiez l'orthographe exact de `ressource`. L'administrateur peut fournir la liste des alias disponibles.

### Déploiement toujours en cours

Attendez l'expiration du délai configuré. Consultez :

- l'état Coolify ;
- l'état de santé final ;
- le dernier healthcheck HTTP ;
- les éventuels rollbacks.

### 409, conflit ou opération déjà active

Une opération peut déjà être en cours sur la même ressource ou dans un périmètre commun. Attendez la fin de l'opération précédente ou consultez son identifiant.

### Erreur de pull request

Pour les crons ou la conformité :

- vérifiez les droits `contents: write` et `pull-requests: write` ;
- vérifiez que la branche de base est à jour ;
- vérifiez les paramètres du dépôt autorisant les GitHub Actions à créer une PR ;
- utilisez un PAT fin ou un jeton d'App si `GITHUB_TOKEN` ne déclenche pas la CI.

## Utiliser l'identifiant

Les détails techniques sont volontairement limités dans l'action GitHub. Recherchez l'identifiant de l'opération dans les journaux de la gateway pour obtenir :

- l'étape en cours ;
- le code ou la réponse externe ;
- la durée écoulée ;
- l'indice de reprise ;
- le service concerné.

Ne recherchez pas de secret dans les journaux : les jetons ne doivent pas y apparaître.

## Relancer une opération

Avant une relance :

- vérifiez que l'opération précédente est terminée ;
- vérifiez qu'une modification externe n'est pas en cours ;
- relisez les paramètres modifiés ;
- utilisez d'abord une prévisualisation ou une simulation si elle existe ;
- évitez de relancer plusieurs fois une opération sensible en parallèle.
