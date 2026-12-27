# Confirmer les éléments incertains

La page **Confirmations** permet de décider sur les flux réseau marqués `à confirmer` dans la configuration cloud-infra.

## Accéder à la page

Ouvrez *Conformité → Confirmations*. Les décisions disponibles concernent les flux du fichier `diagrammes/reseau.yaml`.

## Décider d'un flux

Pour chaque élément, choisissez :

- **Confirmer** : retirer la mention `a_confirmer: true` du flux ;
- **Infirmer** : supprimer le flux ;
- **Attendre** : conserver l'élément pour une décision ultérieure.

Une décision ne modifie pas directement le dépôt. Elle est enregistrée comme brouillon dans le deployer.

## Prévisualiser

Avant de publier :

1. ouvrez le récapitulatif ;
2. consultez les différences proposées ;
3. vérifiez que seuls les éléments attendus sont concernés ;
4. contrôlez l'accès à GitHub.

## Proposer une pull request

Après validation du brouillon, le deployer crée une branche dédiée `confirmations/AAAA-MM-JJ-HHMMSS` contenant un seul commit.

La branche cible reste inchangée. Si le fichier a changé depuis sa lecture, l'opération refuse la publication afin d'éviter d'écraser une modification externe.

## Après la fusion

Lorsque la pull request est fusionnée :

- les éléments concernés disparaissent du brouillon obsolète ;
- les décisions déjà appliquées ne sont plus présentées comme à modifier ;
- les diagrammes générés doivent être régénérés avec la commande du dépôt cloud-infra si nécessaire.

La page ne modifie pas directement les fichiers ou les diagrammes générés.
