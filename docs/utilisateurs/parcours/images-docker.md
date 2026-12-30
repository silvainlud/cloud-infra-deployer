# Suivre les images Docker

La page **Images Docker** liste les images utilisées par vos stacks, indique si une version plus récente existe et signale les vulnérabilités connues. Elle ne déploie rien et ne modifie rien toute seule : la référence indiquée est celle des fichiers Compose, elle ne prouve pas que l'image active dans Coolify lui correspond.

## Lire la liste

Les images sont regroupées par stack, avec un logo selon l'image. Chaque ligne montre le service, l'image et sa version actuelle, une éventuelle version suggérée, l'état des analyses de vulnérabilités et un état global :

- **Mise à jour disponible** : une version plus récente répond aux règles de la page (flèche de téléchargement).
- **À jour**, **version trop récente** (publiée depuis trop peu de temps pour être proposée), **mise à jour bloquée** (hors de la règle d'évolution de l'image), **registre indisponible**, **non comparable** (tag libre, digest ou version pilotée par une variable) ou **registre exclu** (image hors Docker Hub et ghcr.io).
- Les avertissements apparaissent sous forme d'un pictogramme orange : survolez-le pour lire le détail.

La page s'affiche tout de suite avec les derniers résultats connus. Les recherches et les analyses se font en arrière-plan ; l'indicateur « traitements en cours » ouvre la liste des tâches actives, avec un lien vers chacune. Une erreur sur une image n'empêche pas d'afficher les autres.

Le bouton **Actualiser** (opérateur) relance toutes les images ; le bouton de chaque ligne ne relance que celle-ci.

## Règles par image : `docker-images.yaml`

Un fichier facultatif `docker-images.yaml`, à la racine du dépôt d'infrastructure, règle la suggestion image par image. Un champ inconnu, une valeur invalide ou un doublon est refusé avec son chemin.

```yaml
version: 1
defaults:
  min_age: 2d          # âge minimal d'un tag avant suggestion (m, h, d ; 0d = pas d'attente)
images:
  postgres:
    max_update: minor  # major | minor | patch | none
    min_age: 7d
  ghcr.io/immich-app/immich-server:
    max_update: patch
    scan: false        # désactive l'analyse de vulnérabilités
```

La clé est le dépôt d'image sans tag (`postgres` = `docker.io/library/postgres`). `max_update` borne la suggestion par rapport à la version déclarée : `major` (tout), `minor` (même majeure), `patch` (même majeure et mineure), `none` (pas de recherche). Sans `min_age`, 2 jours s'appliquent ; la page indique l'origine de la valeur (intégrée, `defaults` ou image).

## Choix de la version suggérée

Seules les versions de la **même variante** sont comparées (par exemple `-alpine`). La suggestion respecte la règle d'évolution de l'image (tout, même majeure, même mineure, ou aucune recherche) et un âge minimal de publication, 2 jours par défaut. Une version moins précise n'est jamais suggérée si une version plus précise de la même série existe. `latest` est « à jour par convention » : cela ne prouve pas qu'une version précise soit à jour. Un identifiant de commit (`sha-…`) n'est pas une version et n'est jamais comparé. Quand la date de publication d'une version est inconnue, la suggestion le signale au lieu de l'exclure.

## Tags pilotés par une variable

Pour une image écrite `app:${VERSION}`, la page cherche la valeur de la variable dans l'application deployer correspondante, sinon dans la ressource Coolify de la stack. Si elle n'est pas trouvée ou si elle est masquée, l'entrée est « non résolue » : aucune valeur sensible n'est jamais affichée.

## Vulnérabilités

La référence actuelle et la version suggérée sont analysées séparément. Chaque analyse indique sa méthode (liste des composants de l'image ou analyse de l'image) et, le cas échéant, pourquoi elle a dû se rabattre sur la seconde. Une image sans analyse possible affiche un pictogramme grisé.

## Fiche de détail

Cliquer sur le nom d'un service ouvre sa page : ressource concernée (serveur, stack, fichier, lien Coolify), version, âge minimal, vulnérabilités (par gravité, avec la version qui les corrige quand elle existe), versions disponibles et **historique Git** des changements de la référence. Les dates de l'historique sont celles des commits : elles ne prouvent ni un déploiement ni une mise en production. Un historique partiel est signalé.

## Préciser des versions (opérateur)

**Préciser des versions** ouvre un assistant, sur une page dédiée, pour les images en `latest` ou avec un tag numérique peu précis. Pour chaque image : une case pour activer la mise à jour (la ligne est grisée tant qu'elle est désactivée), la version suggérée pré-remplie, d'autres versions à choisir ou une version saisie à la main. L'aperçu montre le changement de ligne et le diff de chaque fichier ; une version trop récente ou hors règle demande une confirmation explicite. Une version absente du registre, d'une autre variante ou antérieure est refusée. Une seule pull request est créée à la publication ; elle n'est ni fusionnée ni déployée.

Si le bouton de publication reste inactif, la barre du bas explique pourquoi (image en erreur, confirmation à cocher, publication indisponible).
