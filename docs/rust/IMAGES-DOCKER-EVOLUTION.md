# Évolution de la page Images Docker

> **Statut : spécification de travail, non implémentée.** Les décisions ci-dessous
> ont été précisées avec l'utilisateur ; les points à arbitrer ou à vérifier sont
> regroupés à la fin du document.

## 1. Objet et périmètre

Améliorer l'expérience de la page Images Docker : chargement progressif, cache,
relance ciblée, résolution des références, recherche de versions, analyse des
vulnérabilités et fiche de détail par ressource ou service.

La page existante est décrite dans
[le parcours utilisateur Images Docker](../utilisateurs/parcours/images-docker.md).
Elle inventorie actuellement les déclarations Compose, compare certains tags
numériques et ne vérifie pas que l'image active dans Coolify correspond à la
référence déclarée. Son cache de registre est en mémoire.

La fonctionnalité reste **informative et en lecture seule** à l'égard de
l'infrastructure : elle ne modifie pas les fichiers Compose, les images ou les
ressources Coolify, ne crée pas de pull request et ne lance pas de déploiement.
Le blocage en CI, les notifications et les actions automatiques, notamment
l'undeploy après découverte d'une vulnérabilité, sont hors périmètre. Ils
pourront faire l'objet d'évolutions distinctes.

## 2. Inventaire et chargement

- Une entrée représente une **utilisation par ressource ou service**, même si
  plusieurs entrées partagent une référence d'image. Chacune donne accès à sa
  propre fiche de détail et à une relance ciblée.
- Afficher progressivement les entrées et les résultats déjà disponibles, sans
  attendre la fin de toutes les recherches et analyses. Compléter chaque entrée
  au fur et à mesure ; l'échec d'une entrée ne bloque pas les autres.
- Pour chaque traitement, distinguer au minimum attente, en cours, résultat
  disponible, résultat périmé et erreur. Afficher la date du résultat et, en
  cas d'échec, une indication compréhensible ; un ancien résultat conservé ne
  doit pas être présenté comme une vérification réussie récente.
- La relance d'une entrée déclenche **une seule action utilisateur** qui relance
  à la fois la recherche de versions et les scans applicables. Il n'y a pas de
  bouton distinct pour chacun. Les autres entrées restent visibles.
- Mutualiser les traitements identiques lorsque la référence et le contexte le
  permettent, sans mélanger les usages ni leurs résultats.

## 3. Cache et exécution périodique

- Utiliser **Redis comme cache non durable**. Tant que les résultats sont en
  cache, les afficher immédiatement avec leur date et leur état de fraîcheur.
- Après perte ou vidage du cache, reconstruire progressivement les résultats.
  Leur disponibilité immédiate après un redémarrage de Redis n'est pas
  garantie.
- Un échec de réactualisation ne supprime pas le dernier résultat encore présent
  dans le cache : afficher à la fois ce résultat, son ancienneté et l'erreur.
  Un cache vide ou indisponible ne doit pas être présenté comme un résultat
  valide.
- Exécuter automatiquement la recherche de versions et les scans toutes les
  **24 heures par défaut**, avec une fréquence configurable. La relance manuelle
  ciblée reste disponible entre deux exécutions.
- Éviter les traitements simultanés redondants pour une même donnée partagée.
  La coordination entre plusieurs instances et le comportement précis en cas
  d'indisponibilité de Redis restent à définir.

## 4. Résolution des références

Conserver à l'affichage la référence déclarée dans Compose. Lorsque c'est
possible, afficher aussi la référence résolue et la source de sa résolution.
Une référence déclarée ou résolue ne constitue pas une preuve de l'image
effectivement active dans Coolify.

### 4.1 Tag `latest`

Considérer `latest` comme **à jour par convention** pour l'état de mise à jour,
avec un avertissement invitant à déclarer une version précise. Ne pas présenter
cette convention comme une preuve qu'une version immuable est à jour.
L'éventuel scan reste régi par les règles de la section 6.

### 4.2 Tag piloté par une variable d'environnement

Pour une référence dont le tag dépend d'une variable :

1. Si la variable peut être reliée **sans ambiguïté** à une application
   déployée par le deployer, résoudre la version depuis cette application et
   indiquer que la version est « gérée par le deployer ».
2. Sinon, rechercher la valeur de la variable dans le contexte Coolify de la
   ressource et l'utiliser si elle est disponible. Indiquer Coolify comme source.
3. Si aucune valeur exploitable n'est disponible, afficher un avertissement et
   ignorer la référence pour la comparaison de versions, sans inventer de
   valeur.

Si plusieurs applications gérées par le deployer peuvent correspondre, signaler
l'ambiguïté, ne pas choisir arbitrairement et essayer la valeur Coolify. Les
variables masquées, inaccessibles ou non résolues ne doivent pas être
considérées comme résolues.

Les valeurs sensibles ne doivent pas être exposées dans les journaux ni
divulguées inutilement dans l'interface ou le cache. Les règles précises de
lecture et d'affichage des variables Coolify restent à vérifier.

## 5. Recherche et comparaison des versions

### 5.1 Tags reconnus et variantes

Reconnaître les versions numériques d'un à trois composants, avec ou sans `v`
devant la partie numérique et avec d'éventuels préfixe et suffixe. Exemples :
`1`, `1.2`, `v1.2.3`, `alpine-v1.2.3` et `1.2.3-amd64`.

Comparer les tags d'une même variante : conserver exactement le préfixe et le
suffixe autres que le `v` initial de la partie version. La présence de ce `v`
est une tolérance, avec ou sans préfixe et suffixe. Par exemple,
`alpine-v1.2` peut être comparé à `alpine-1.3.4`, mais pas à une autre variante.
Afficher le tag exact publié par le registre, sans le réécrire.

Un tag opaque ou dont la structure ne permet pas une comparaison fiable est
signalé comme non comparable. Ne pas déduire une mise à jour certaine d'un tag
impossible à interpréter. Les références par digest et autres cas particuliers
nécessitent également un traitement explicite ; ne pas les présenter comme des
tags numériques comparables par défaut.

### 5.2 Choix de la version et précision

Parmi les mises à jour comparables et autorisées :

1. privilégier le tag qui possède le plus de composants numériques, jusqu'à
   trois ;
2. à précision égale, privilégier la version numérique la plus élevée ;
3. ne jamais suggérer une régression par rapport à la version déclarée ou
   résolue.

Ainsi, entre `16.2.9` et `16.3`, suggérer `16.2.9` : la précision est
prioritaire sur une version moins précise mais numériquement plus élevée.
Lorsqu'un tag compatible plus précis est disponible, avertir que la déclaration
pourrait être plus précise pour faciliter la reconstruction de l'infrastructure.
Le critère exact permettant de rattacher ce tag plus précis à la déclaration
reste à préciser.

### 5.3 Règles de mise à jour existantes

Conserver la configuration facultative `docker-images.yaml` et ses politiques
existantes `major`, `minor`, `patch` et `none`. La règle porte sur le dépôt
d'image, comme dans le comportement actuel ; sans règle explicite, la politique
existante continue de s'appliquer.

Afficher séparément :

- la meilleure version trouvée sans restriction de politique ;
- la suggestion autorisée par la politique de l'image.

Exemple de configuration existante :

```yaml
version: 1
images:
  postgres:
    max_update: minor
  mongo:
    max_update: minor
```

Pour `postgres:16.2`, une version globale en `17.x.y` peut être affichée,
mais `max_update: minor` limite la suggestion au meilleur tag autorisé en
`16.x.y`, s'il est disponible. Avec `max_update: none`, ne pas rechercher de
mise à jour ; le scan est réglé indépendamment.

Les règles filtrent les suggestions et ne déclenchent aucune mise à jour.
Préserver les indications existantes lorsqu'un registre est indisponible, une
version non comparable ou une mise à jour bloquée par la politique.

## 6. Analyse des vulnérabilités

- Utiliser **Trivy**, moteur open source, pour analyser les images.
- Analyser la référence déclarée ou résolue et, lorsqu'elle est disponible et
  différente, la version suggérée. Présenter distinctement les résultats et
  identifier précisément la référence analysée.
- Pour chaque analyse, afficher la date, les niveaux de sévérité, le nombre de
  vulnérabilités et le détail des failles identifiées.
- Distinguer une analyse réussie sans vulnérabilité détectée d'une analyse en
  attente, périmée, incomplète ou en échec. L'absence de résultat n'est jamais
  une preuve d'absence de vulnérabilité.
- Ajouter dans la configuration par image un réglage de scan indépendant de
  `max_update`. Le scan est **activé par défaut** et peut être désactivé
  explicitement. La forme exacte de ce réglage reste à définir en conservant la
  compatibilité avec les fichiers existants.
- La relance unique de la section 2 effectue les recherches et scans autorisés.
  Une recherche désactivée par `max_update: none` n'empêche pas le scan si
  celui-ci est activé ; une suggestion indisponible ne doit pas empêcher le scan
  de la référence déclarée ou résolue lorsqu'il est possible.

Un scan porte sur la référence effectivement analysée et ne prouve pas quelle
image est active dans Coolify. Les modalités d'accès aux registres, plateformes
et images inaccessibles, ainsi que l'identification exacte de l'image analysée,
restent à préciser.

## 7. Fiche de détail et historique

Au clic sur une entrée, afficher une fiche liée à cette ressource ou à ce
service :

- son identité et les informations de la ressource disponibles ;
- la référence Compose et, le cas échéant, la référence résolue et sa source ;
- les versions trouvées, la politique applicable, la suggestion et les
  avertissements ;
- les résultats de scan, leur date, leur état et les vulnérabilités ;
- l'historique des changements de référence d'image dans Compose.

L'historique est issu de **l'historique Git disponible du dépôt
d'infrastructure**. Afficher l'ancienne et la nouvelle référence, la date et
l'identifiant du commit lorsque ces informations sont disponibles. Indiquer
clairement les limites lorsque l'historique est incomplet ou inaccessible.

Une date de modification Git n'est **pas** une date de déploiement confirmé.
L'historique des déploiements réels n'est pas inclus dans cette première étape.

## 8. Critères d'acceptation

1. Avec plusieurs services utilisant la même image, chacun possède son entrée et
   sa fiche ; la relance d'un service ne masque pas les résultats des autres.
2. Les données disponibles s'affichent avant la fin des recherches et scans ;
   une erreur de registre ou de scan sur une entrée n'empêche pas l'affichage
   des autres.
3. Si Redis contient un résultat, sa date et sa fraîcheur sont visibles. Après
   vidage du cache, la page indique l'absence de résultat et les traitements le
   reconstruisent progressivement.
4. `latest` est marqué à jour par convention et accompagné d'un avertissement ;
   une variable résolue indique sa source. Une ambiguïté est signalée et ne
   conduit pas à choisir arbitrairement une application.
5. `alpine-v1.2` accepte une suggestion `alpine-1.3.4` mais pas une variante
   différente. À variantes et politiques compatibles, `16.2.9` est préféré à
   `16.3`, sans suggérer de régression.
6. La politique `minor` empêche une suggestion majeure pour PostgreSQL ;
   `none` supprime la recherche de mise à jour sans désactiver implicitement un
   scan activé.
7. Un seul bouton relance les deux types de vérification applicables. Les scans
   de la référence courante et de la suggestion sont distingués ; un échec ne
   s'affiche pas comme zéro vulnérabilité.
8. La fiche affiche les changements Compose trouvés dans Git et précise qu'ils
   ne prouvent pas un déploiement. Les limites de l'historique sont visibles.
9. Aucun changement de fichier Compose, aucune PR, aucun déploiement, blocage
   CI, notification ou undeploy n'est déclenché par cette fonctionnalité.

## 9. Points ouverts avant implémentation

- Définir les objectifs mesurables de chargement, les durées de fraîcheur du
  cache et le comportement exact en cas de panne Redis, y compris au démarrage.
- Définir la coordination entre instances, les limites de concurrence et de
  durée, ainsi que la gestion des erreurs et des quotas des registres.
- Préciser le départage de tags à version et précision égales, notamment avec et
  sans `v`, et le critère de l'avertissement de précision.
- Vérifier la résolution des variables Compose et Coolify, les droits de
  lecture, les valeurs masquées et la protection des données sensibles.
- Définir l'intégration et l'exploitation de Trivy : accès aux registres et
  plateformes, identification de l'image analysée, mises à jour de la base de
  vulnérabilités et signalement des analyses partielles ou impossibles.
- Définir la forme et la validation du réglage de scan dans
  `docker-images.yaml`, ainsi que les valeurs de configuration de la fréquence.
- Vérifier la disponibilité de l'historique Git dans le dépôt utilisé en
  production, notamment en cas de clone partiel ou d'historique tronqué, et
  définir le suivi des renommages ou suppressions de services.
