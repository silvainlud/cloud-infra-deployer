# Évolution de la page Images Docker

> **Statut : implémentée** (commits locaux sur `main`). Les décisions prises à
> l'implémentation pour les points ouverts sont consignées en section 10. Le
> parcours utilisateur à jour est
> [images-docker.md](../utilisateurs/parcours/images-docker.md).

## 1. Objet et périmètre

Améliorer l'expérience de la page Images Docker : chargement progressif, cache,
relance ciblée, résolution des références, recherche de versions, analyse des
vulnérabilités, fiche de détail et assistant de création d'une pull request.

La page existante est décrite dans
[le parcours utilisateur Images Docker](../utilisateurs/parcours/images-docker.md).
Elle inventorie actuellement les déclarations Compose, compare certains tags
numériques et ne vérifie pas que l'image active dans Coolify correspond à la
référence déclarée. Son cache de registre est en mémoire.

L'inventaire et les scans restent **informatifs**. L'assistant décrit en
section 7 bis permet, sur sélection et confirmation explicites, de proposer des
modifications Compose dans une pull request ; il ne modifie pas directement la
branche cible ni les ressources Coolify et ne lance pas de déploiement. La
création de la pull request ne vaut pas fusion. Les éventuels automatismes du
dépôt après fusion sont distincts et ne sont pas déclenchés par l'assistant.
Le blocage en CI, les notifications et les actions automatiques, notamment
l'undeploy après découverte d'une vulnérabilité, sont hors périmètre.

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
- Exécuter automatiquement la recherche de versions et les scans selon la
  fréquence commune configurée dans le deployer, par défaut **24 heures**
  (section 3.1). La relance manuelle ciblée reste disponible entre deux
  exécutions.
- Éviter les traitements simultanés redondants pour une même donnée partagée.
  La coordination entre plusieurs instances et le comportement précis en cas
  d'indisponibilité de Redis restent à définir.

### 3.1 Configuration de la fréquence

La variable d'environnement du deployer `DEPLOYER_DOCKER_IMAGES_INTERVAL`
configure l'intervalle commun des recherches de versions et des scans
périodiques. Absente, elle vaut `24h`. Elle ne modifie ni les réglages de scan
par image ni la possibilité d'une relance manuelle.

Sa valeur est une durée explicite : un entier décimal suivi de `m`, `h` ou `d`
(minutes, heures ou jours), par exemple `30m`, `24h` ou `2d`. La durée doit
être strictement positive et représentable sans débordement. Une valeur vide,
négative, nulle, sans unité ou mal formée est invalide : signaler explicitement
l'erreur de configuration et ne pas démarrer silencieusement le traitement
périodique avec une valeur de repli.

## 4. Résolution des références

Conserver à l'affichage la référence déclarée dans Compose. Lorsque c'est
possible, afficher aussi la référence résolue et la source de sa résolution.
Une référence déclarée ou résolue ne constitue pas une preuve de l'image
effectivement active dans Coolify.

### 4.1 Tag `latest`

Considérer `latest`, y compris avec un préfixe ou suffixe de variante tel que
`alpine-latest` ou `latest-amd64`, comme **à jour par convention** pour l'état
de mise à jour, avec un avertissement invitant à déclarer une version précise.
Ne pas présenter cette convention comme une preuve qu'une version immuable est
à jour. Pour
alimenter l'assistant de pull request, rechercher néanmoins les tags numériques
si la politique et l'accès au registre le permettent ; l'état « à jour par
convention » ne doit pas masquer la possibilité de remplacer `latest`.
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
`1`, `1.2`, `v1.2.3`, `v1.106.6`, `alpine-v1.2.3` et `1.2.3-amd64`.
La limite de trois porte sur le **nombre de composants séparés par des points**,
pas sur le nombre de chiffres de chaque composant : `106` est un seul composant.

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

Comparer chaque composant selon sa valeur numérique, et non comme du texte :
`v1.106.6` est plus récent que `v1.99.6`.

À version numérique, précision et variante égales, préférer le tag qui conserve
la présence ou l'absence de `v` dans la déclaration actuelle. Pour une
déclaration `latest`, avec ou sans variante, préférer le tag sans `v`. Si seule
l'autre forme est disponible parmi les candidats éligibles, elle reste
proposable. Par exemple, pour `v1.2`, préférer `v1.3.4` à `1.3.4` lorsque les
deux sont éligibles ; pour `latest`, préférer `1.3.4` à `v1.3.4`. Ce départage
ne présume pas que les deux tags désignent une image ou un digest identique.

Ainsi, entre `16.2.9` et `16.3`, suggérer `16.2.9` : la précision est
prioritaire sur une version moins précise mais numériquement plus élevée.
Pour une déclaration numérique à moins de trois composants, avertir qu'elle
pourrait être plus précise lorsqu'un tag disponible de même variante prolonge
ses composants numériques : `1.2.7` pour `1.2`, ou `1.2` et `1.2.7` pour `1`.
Un tag `1.3.4` seul ne déclenche pas cet avertissement pour `1.2` : il s'agit
également d'une montée de version. La présence ou l'absence de `v` reste
tolérée. La disponibilité d'un tag plus précis ne garantit pas qu'il soit une
suggestion éligible : indiquer séparément une éventuelle restriction de
politique ou d'âge, ou un âge invérifiable.

### 5.3 Règles de mise à jour existantes

Conserver la configuration facultative `docker-images.yaml` et ses politiques
existantes `major`, `minor`, `patch` et `none`. La règle porte sur le dépôt
d'image, comme dans le comportement actuel ; sans règle explicite, la politique
existante continue de s'appliquer.

Afficher séparément :

- la meilleure version trouvée sans restriction de politique ni d'âge, avec
  son état d'éligibilité ;
- la suggestion autorisée par la politique et par le critère d'âge de l'image.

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

Les règles filtrent les suggestions et ne déclenchent aucune mise à jour
automatique. Le cas particulier de `latest`, sans version de référence
permettant toujours de vérifier la politique, est traité en section 7 bis.
Préserver les indications existantes lorsqu'un registre est indisponible, une
version non comparable ou une mise à jour bloquée par la politique.

### 5.4 Configuration du scan et âge minimal des versions

Étendre le fichier facultatif `docker-images.yaml`, en conservant la version 1
et la compatibilité avec les configurations existantes :

```yaml
version: 1
defaults:
  min_age: 2d
images:
  postgres:
    max_update: minor
    min_age: 7d
    scan: true
  mongo:
    max_update: minor
    scan: false
```

- `scan` est un booléen par image. S'il est absent, le scan est activé
  (`true`) ; `false` le désactive pour cette image, indépendamment de
  `max_update`.
- `defaults.min_age` est l'âge minimal global ; `images.<image>.min_age` le
  surcharge pour cette image. Si aucune valeur ne s'applique, le défaut est
  **`2d`**, y compris pour un fichier existant sans ces champs ou en l'absence
  de fichier.
- `min_age` est une durée explicite, chaîne composée d'un entier décimal suivi
  de `m`, `h` ou `d` : par exemple `30m`, `48h`, `2d`. `0d` désactive l'attente.
  Les durées négatives, vides, sans unité, mal formées ou non représentables
  sont invalides. Refuser les types incorrects, les valeurs inconnues et les
  champs inconnus avec une erreur de validation explicite ; ne pas ignorer
  silencieusement une configuration invalide ni la remplacer par les défauts.

L'âge est calculé à partir de la **date de publication du tag dans le registre**,
pas de la date de création de l'image ni de la première observation par le
deployer. Pour une durée non nulle, un tag dont l'âge connu est inférieur au
minimum est exclu des suggestions automatiques, y compris du préremplissage du
wizard. À la limite exacte, il est éligible. Si la date est indisponible ou
incertaine, le tag peut être proposé, mais un avertissement indique que son âge
est invérifiable ; ne pas lui attribuer une date supposée.

Afficher, lorsqu'elles sont disponibles, la date de publication, l'âge et le
minimum applicable, ainsi que le motif d'exclusion ou l'avertissement. La
meilleure version globale peut donc être affichée comme trop récente tandis
qu'une version plus ancienne est suggérée. Si aucune version éligible n'est
trouvée, le signaler au lieu d'inventer une suggestion. Une saisie manuelle
d'une version trop récente dans le wizard reste possible avec avertissement et
confirmation explicite (section 7 bis).

L'interface rend cette règle visible sans obliger à consulter la configuration :

- dans l'inventaire et sur la fiche, indiquer l'âge minimal applicable à chaque
  image, y compris lorsqu'il est désactivé, et préciser s'il provient du défaut
  global ou d'une surcharge de l'image ;
- lorsqu'une version est trop récente, montrer sa date de publication connue,
  le délai minimal et, si elle est calculable, la date à laquelle elle deviendra
  éligible. Expliquer pourquoi une autre version est suggérée ou pourquoi
  aucune ne l'est ;
- si la date est inconnue ou incertaine, indiquer clairement que l'âge n'a pas
  pu être vérifié, y compris lorsqu'une version est tout de même proposée ;
- dans le wizard, rappeler la règle et afficher ces informations à la sélection
  et au récapitulatif. Pour une saisie trop récente, rendre l'avertissement
  visible avant la confirmation explicite.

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
- Utiliser le réglage `scan` par image défini en section 5.4, indépendant de
  `max_update`. Le scan est **activé par défaut** et peut être désactivé
  explicitement.
- La relance unique de la section 2 effectue les recherches et scans autorisés.
  Une recherche désactivée par `max_update: none` n'empêche pas le scan si
  celui-ci est activé ; une suggestion indisponible ne doit pas empêcher le scan
  de la référence déclarée ou résolue lorsqu'il est possible.

Un scan porte sur la référence effectivement analysée et ne prouve pas quelle
image est active dans Coolify. Identifier le digest et la plateforme analysés ;
un tag mutable ne suffit pas à identifier le contenu. Si cette identification
n'est pas possible, signaler l'analyse comme impossible ou incomplète plutôt
que de réutiliser un résultat non vérifié.

### 6.1 Ordre d'analyse : SBOM puis image

Pour chaque image et plateforme à analyser :

1. Résoudre la référence vers son digest et rechercher un SBOM associé à ce
   contenu et à cette plateforme.
2. Si un SBOM exploitable est disponible, vérifier sa correspondance avec le
   digest et la plateforme, ainsi que sa provenance et son intégrité selon une
   politique de confiance à définir. L'analyser avec Trivy sans télécharger les
   couches de l'image uniquement pour produire cet inventaire.
3. Si aucun SBOM exploitable n'est trouvé, ou si sa correspondance, sa provenance
   ou son intégrité ne peuvent pas être vérifiées, ne pas l'utiliser. Indiquer
   le motif et tenter un scan Trivy de l'image identifiée par son digest.
4. Si l'analyse du SBOM échoue, signaler l'échec et tenter le scan de l'image.
   Si le scan de repli échoue aussi, afficher une erreur ou une analyse
   incomplète, jamais un résultat vide présenté comme réussi.

Un SBOM n'est pas lui-même un rapport de vulnérabilités : Trivy confronte ses
composants à une base de vulnérabilités. Sa couverture dépend de son contenu ;
Trivy signale que les SBOM produits par d'autres outils peuvent conduire à des
résultats imprécis. Ne pas supposer qu'un SBOM vérifié est exhaustif. L'interface
indique la méthode utilisée, le digest, la plateforme, la date d'analyse et
les limites ou avertissements connus ; la version et la date de la base de
vulnérabilités sont indiquées lorsqu'elles sont disponibles. La réanalyse
périodique tient compte des nouvelles données de vulnérabilité, même si le
digest n'a pas changé.

La recherche de SBOM, les formats et registres pris en charge, les critères de
confiance et les règles de sélection de plateforme restent à définir et vérifier
avant implémentation. En particulier, une architecture non identifiée ne doit
pas être présentée comme effectivement analysée.

### 6.2 Pipelines et traitement par lots

L'ordonnanceur suit un découpage **reader / processor / writer** :

- **Reader** : la pipeline parent reçoit ou construit la liste des références à
  analyser, en tenant compte de la sélection, des versions déclarées ou
  résolues et suggérées, ainsi que des réglages de scan. Elle résout les
  identités nécessaires et regroupe les travaux identiques lorsque leur digest,
  leur plateforme et leur contexte d'accès le permettent, tout en conservant
  leurs liens vers les ressources concernées.
- **Processor** : la parent découpe le travail en lots et soumet une pipeline
  enfant par image à analyser. Chaque enfant traite **une seule image pour une
  plateforme déterminée**, suivant l'ordre SBOM puis scan de repli en section
  6.1. La parent gère un pool d'exécution limitant le nombre d'enfants actifs
  simultanément ; cette limite ne multiplie pas implicitement les analyses dans
  chaque enfant. La taille des lots et leurs règles de reprise restent à
  préciser ; un lot n'est pas une pipeline enfant multi-images.
- **Writer** : au retour de chaque enfant, enregistrer son résultat dans le
  cache Redis non durable et le rendre visible progressivement pour les usages
  concernés. L'état de la parent agrège la progression et les échecs sans
  présenter une exécution partielle comme entièrement réussie.

L'entrée de concurrence de la pipeline parent est alimentée par une variable
d'environnement du deployer, dont le nom exact reste à définir ; **deux
enfants simultanées par défaut**. Valider une valeur entière strictement
positive et signaler explicitement toute valeur invalide. La sémantique exacte
de cette entrée, ses bornes et la coordination entre exécutions parent ou
instances concurrentes restent à définir : une limite locale ne doit pas être
présentée à tort comme une limite globale.

Une erreur d'un enfant ne bloque pas les autres images. Les tâches parent et
enfants exposent leur association, leur progression et leurs états dans les
mécanismes de tâches existants ; les références courante et suggérée restent
distinctes dans l'interface, même lorsqu'un résultat peut être mutualisé. La
relance ciblée limite le travail à la ressource demandée et ses références
applicables. La reprise après interruption, les délais, les nouvelles tentatives
et l'annulation restent à définir.

### 6.3 Exécution de Trivy et sécurité

Retenir un **worker dédié**, appelé par le deployer via une API HTTP
authentifiée, pour exécuter Trivy sur un SBOM ou une image. Cette API de worker
reste à concevoir : elle n'est pas supposée être l'API native de Trivy. Le mode
client/serveur natif de Trivy centralise notamment la base de vulnérabilités,
mais ne garantit pas à lui seul que toute acquisition et toute analyse des
images ont lieu sur le serveur.

Ne pas exposer ni monter de socket Docker auprès du deployer ou du worker pour
cette fonctionnalité ; ne pas lancer de conteneur arbitraire par requête.
L'API du worker accepte des opérations et paramètres strictement validés, sans
commande ou argument libre, et exécute Trivy avec des privilèges minimaux. Les
accès réseau, registres, stockage temporaire et ressources de calcul sont
limités au nécessaire. Authentifier et autoriser les appels, protéger les
communications en transit et ne pas exposer le worker publiquement.

Le worker doit pouvoir disposer de la base Trivy et, pour le scan de repli,
télécharger les couches nécessaires de l'image : prévoir capacité disque,
réseau, cache technique et nettoyage borné. Ce cache est distinct du cache
Redis des résultats ; son mode de stockage et sa persistance restent à définir.
Ne pas enregistrer d'identifiants de registre ni de SBOM sensibles dans les
traces ou résultats affichés. L'accès aux registres privés et la distribution
éventuelle de leurs secrets restent à concevoir.

Sources : [mode client/serveur Trivy](https://trivy.dev/latest/docs/references/modes/client-server/)
et [analyse de SBOM par Trivy](https://trivy.dev/latest/docs/target/sbom/).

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

## 7 bis. Assistant de pull request pour préciser les versions

### Candidats et sélection

Proposer un assistant permettant de préparer **une pull request unique** pour
remplacer des références `latest`, avec ou sans préfixe ou suffixe de variante,
par des tags numériques précis. Il permet
également d'inclure, au choix de l'utilisateur, les tags numériques insuffisamment
précis, par exemple `16` ou `16.2`, afin de les remplacer par une version
proposée plus précise. Les alias opaques tels que `stable` et les mises à jour
de tags déjà à trois composants ne font pas partie de cette sélection.

Présenter les composants regroupés par ressource, avec leur service, la
référence actuelle, la version proposée et les avertissements. L'utilisateur
choisit explicitement les composants à inclure dans la PR, peut modifier sa
sélection avant confirmation et peut inclure plusieurs ressources. Les
composants non sélectionnés ne sont pas modifiés, y compris lorsqu'ils partagent
un fichier Compose avec des composants sélectionnés.

### Choix des versions

- Pour un tag numérique insuffisamment précis, proposer une version compatible
  selon les règles de variantes, de précision, de non-régression et de politique
  de la section 5.
- Pour `latest`, préremplir un champ modifiable avec le meilleur tag numérique
  éligible de la même variante, en appliquant l'âge minimal et en privilégiant
  la précision comme en section 5. Pour `latest` seul, rechercher un tag sans préfixe ni suffixe ;
  pour `alpine-latest` ou `latest-amd64`, conserver respectivement `alpine-`
  ou `-amd64` autour de la version numérique. L'utilisateur confirme ou saisit
  la version souhaitée ; conserver le tag exact du registre dans la proposition.
- Appliquer la politique lorsqu'elle est vérifiable. Par exemple, pour
  `postgres:latest` avec `max_update: minor`, la version majeure de départ est
  inconnue : préremplir avec la meilleure version numérique de PostgreSQL
  éligible selon l'âge minimal, permettre la saisie manuelle et avertir que la
  restriction `minor` ne peut pas être vérifiée. Ne pas présenter cette version
  comme conforme à la politique ; la confirmation intervient en connaissance
  de cet avertissement.
- Si aucune version appropriée ne peut être obtenue, ou si la recherche est
  désactivée par `max_update: none`, le signaler explicitement et ne pas
  inventer de suggestion. Les conditions d'une éventuelle saisie manuelle sans
  vérification du registre restent à arbitrer.
- Si l'utilisateur saisit une version dont la date de publication connue est
  trop récente, afficher l'âge et le minimum applicable et demander une
  confirmation explicite avant publication. Si la date est indisponible ou
  incertaine, avertir que l'âge ne peut pas être vérifié. Ces avertissements
  apparaissent également dans le récapitulatif avant création de la PR.

Le comportement de modification des références pilotées par une variable reste
à définir : ne pas remplacer silencieusement une expression de variable par
une valeur littérale ni modifier une variable partagée sans décision explicite.

### Parcours de validation et publication

S'aligner sur le parcours de validation existant du deployer : sélection et
récapitulatif, aperçu du diff fichier par fichier, vérifications, création puis
résultat avec lien vers la PR. L'aperçu montre les références avant/après, les
ressources concernées et les avertissements, notamment les politiques non
vérifiables. Rien n'est publié avant confirmation explicite.

Préserver autant que possible la structure et les commentaires des fichiers
Compose ; ne modifier que les déclarations sélectionnées. Avant publication,
vérifier les droits, la disponibilité de la publication, la validité de la
sélection et l'applicabilité du diff à la révision cible. Si un fichier a changé
depuis l'aperçu ou si la modification ne peut pas être appliquée sûrement,
arrêter et demander une nouvelle vérification plutôt que d'écraser les
changements. Une erreur de publication doit être visible et ne doit pas être
présentée comme une PR créée.

La PR propose uniquement les changements sélectionnés. Sa création ne fusionne
pas la PR et ne déclenche pas directement de déploiement ; les éventuels
workflows du dépôt après fusion restent hors du contrôle de l'assistant.

## 8. Critères d'acceptation

1. Avec plusieurs services utilisant la même image, chacun possède son entrée et
   sa fiche ; la relance d'un service ne masque pas les résultats des autres.
2. Les données disponibles s'affichent avant la fin des recherches et scans ;
   une erreur de registre ou de scan sur une entrée n'empêche pas l'affichage
   des autres.
3. Si Redis contient un résultat, sa date et sa fraîcheur sont visibles. Après
   vidage du cache, la page indique l'absence de résultat et les traitements le
   reconstruisent progressivement.
4. `latest`, y compris `alpine-latest` et `latest-amd64`, est marqué à jour
   par convention et accompagné d'un avertissement ; une variable résolue
   indique sa source. Une ambiguïté est signalée et ne conduit pas à choisir
   arbitrairement une application.
5. `alpine-v1.2` accepte une suggestion `alpine-1.3.4` mais pas une variante
   différente. À variantes et politiques compatibles, `16.2.9` est préféré à
   `16.3`, sans suggérer de régression. `v1.106.6` est reconnu et comparé
   numériquement comme plus récent que `v1.99.6`.
6. La politique `minor` empêche une suggestion majeure pour PostgreSQL ;
   `none` supprime la recherche de mise à jour sans désactiver implicitement un
   scan activé.
7. Un seul bouton relance les deux types de vérification applicables. Les scans
   de la référence courante et de la suggestion sont distingués ; un échec ne
   s'affiche pas comme zéro vulnérabilité.
8. La fiche affiche les changements Compose trouvés dans Git et précise qu'ils
   ne prouvent pas un déploiement. Les limites de l'historique sont visibles.
9. L'inventaire et les scans ne créent pas de PR. L'assistant crée une PR
   uniquement après sélection et confirmation : son diff ne contient que les
   composants choisis, même lorsque plusieurs partagent un fichier.
10. Pour `postgres:latest` et `max_update: minor`, la meilleure version
    numérique éligible selon l'âge est préremplie et modifiable ;
    l'impossibilité de vérifier la politique est visible avant confirmation.
11. L'assistant peut inclure un tag `16.2` pour proposer un tag plus précis
    autorisé. Un tag opaque n'est pas inclus dans ces candidats ; une expression
    de variable n'est pas remplacée silencieusement par une valeur littérale.
    Pour `alpine-latest` ou `latest-amd64`, il propose une version numérique
    conservant la variante correspondante, sans choisir une autre variante.
12. Un fichier modifié depuis l'aperçu bloque la publication jusqu'à une
    nouvelle vérification. La création de la PR ne fusionne rien et ne lance
    directement ni déploiement ni autre action sur Coolify.
13. Aucun blocage CI, aucune notification ni aucun undeploy n'est déclenché par
    cette fonctionnalité.
14. Sans configuration d'âge, un tag publié depuis moins de 48 heures n'est pas
    suggéré automatiquement ; à 48 heures il est éligible. Une surcharge
    `min_age: 7d` s'applique uniquement à son image. Une date inconnue donne lieu
    à un avertissement sans exclusion automatique.
15. Une version trop récente peut être saisie dans le wizard uniquement avec un
    avertissement et une confirmation explicite. La version globale peut être
    affichée comme trop récente tandis que la suggestion respecte l'âge minimal.
16. `scan: false` désactive uniquement le scan de l'image concernée ; un fichier
    existant sans `scan` l'active par défaut. Les durées ou types invalides sont
    signalés ; une fréquence absente vaut `24h` et une fréquence invalide ne
    provoque pas de démarrage silencieux du traitement périodique.
17. L'inventaire, la fiche et le wizard indiquent l'âge minimal applicable et
    expliquent une exclusion pour âge ou une date invérifiable. Pour un tag trop
    récent dont la date est connue, la date d'éligibilité est affichée si elle
    est calculable.
18. Pour `v1.2`, à variante et éligibilité identiques, `v1.3.4` est préféré à
    `1.3.4` ; pour `latest`, `1.3.4` est préféré à `v1.3.4`. Une forme non
    préférée reste utilisable si elle est la seule éligible.
19. Pour `1.2`, la présence d'un tag compatible `1.2.7` déclenche
    l'avertissement de précision ; la seule présence de `1.3.4` ne le déclenche
    pas. Une éventuelle restriction d'âge ou de politique est indiquée
    séparément.
20. Un SBOM utilisable est analysé en priorité ; un SBOM absent, non vérifiable
    ou dont l'analyse échoue conduit à une tentative de scan de l'image, avec
    indication de la raison. Si les deux échouent, aucun résultat ne prétend à
    tort qu'il n'y a pas de vulnérabilité.
21. Avec cinq images distinctes et la limite par défaut de deux, la pipeline
    parent n'exécute jamais plus de deux enfants simultanément ; chaque enfant
    analyse une image. L'échec d'une enfant laisse les autres progresser et
    apparaît dans le bilan parent.
22. Le résultat indique le digest, la plateforme et la méthode d'analyse. Le
    worker refuse les appels non autorisés et n'a accès à aucune socket Docker.

## 9. Points ouverts avant implémentation

- Définir les objectifs mesurables de chargement, les durées de fraîcheur du
  cache et le comportement exact en cas de panne Redis, y compris au démarrage.
- Définir la coordination entre instances et parents concurrents, les bornes de
  concurrence et de durée, la taille des lots, les reprises et l'annulation,
  ainsi que la gestion des erreurs et des quotas des registres.
- Préciser le départage d'éventuels tags encore distincts après application de
  la préférence avec ou sans `v`, par exemple en présence de zéros initiaux.
- Vérifier la résolution des variables Compose et Coolify, les droits de
  lecture, les valeurs masquées et la protection des données sensibles.
- Définir le contrat HTTP et l'authentification du worker, le choix des
  plateformes, les sources et la confiance des SBOM, l'accès aux registres
  privés, les mises à jour de la base Trivy, le stockage et le nettoyage du
  cache technique.
- Vérifier quels registres exposent une date fiable de publication du tag et
  comment signaler les dates indisponibles ou incertaines, notamment pour les
  tags modifiables.
- Vérifier la disponibilité de l'historique Git dans le dépôt utilisé en
  production, notamment en cas de clone partiel ou d'historique tronqué, et
  définir le suivi des renommages ou suppressions de services.
- Définir les droits, la conservation éventuelle du brouillon et les modalités de
  publication du wizard, en réutilisant les mécanismes existants appropriés.
- Arbitrer la saisie manuelle d'un tag indisponible ou non vérifiable, les
  éventuels écarts aux politiques vérifiables et le traitement des références
  pilotées par variable, sans modification implicite d'une valeur partagée.

## 10. Décisions prises à l'implémentation

- **Plateforme analysée** : `linux/amd64` par défaut (`DEPLOYER_DOCKER_IMAGES_PLATFORM`).
- **Panne Redis** : l'inventaire affiche « cache indisponible » et aucun résultat ; au démarrage le deployer
  démarre sans Redis (connexion paresseuse). Sans `DEPLOYER_REDIS_URL`, un cache mémoire de processus est
  utilisé et signalé comme tel dans l'interface.
- **Concurrence** : `DEPLOYER_DOCKER_IMAGES_SCAN_CONCURRENCY` (2 par défaut, 32 au plus) ; la coordination entre
  instances repose sur des verrous de cache `SET NX PX` au mieux ; une exécution du parent déjà en cours n'est pas doublée.
- **Zéros initiaux** : à version numérique égale, le tag le plus court est retenu.
- **Dates de publication** : Docker Hub (`tag_last_pushed`, environ 1000 tags les plus récents) et Quay
  (`start_ts`) ; GHCR n'expose pas de date anonyme, l'âge minimal y est signalé « non vérifiable » sans exclure la version.
  Un tag modifiable a la date de son dernier push, pas de sa première publication.
- **SBOM** : `TRIVY_WORKER_SBOM_TRUST=off` par défaut (le SBOM n'est jamais utilisé : analyse de l'image) ;
  `subject-digest` utilise un SBOM référent après vérification du digest du sujet et du contenu, provenance non
  vérifiée et signalée. HTTP vers le worker uniquement en boucle locale ou avec `DEPLOYER_TRIVY_WORKER_ALLOW_HTTP`
  (réseau Headscale). Les registres privés ne sont pas pris en charge.
- **Variables** : une valeur masquée ou sensible renvoyée par Coolify est « non résolue » ; la valeur par défaut
  Compose (`${X:-d}`) n'est pas utilisée comme valeur résolue ; les variables partagées ne sont jamais lues.
- **Historique Git** : commande `git log --follow` lecture seule sur le clone lu ; un clone superficiel
  (git-sync en profondeur 1) ou un fichier renommé produit une limite affichée, jamais une erreur.
- **Assistant** : candidats = `latest` et tags numériques à moins de trois composants ; version trop récente ou
  hors `max_update` : confirmation explicite ; version absente du registre, variante différente ou régression :
  refus ; référence pilotée par une variable ou un digest : refus ; une seule PR sur une branche
  `images-docker/<horodatage>`, rôle opérateur, aucun brouillon conservé côté serveur.
- **Release** : l'image du worker (binaire musl + Trivy épinglé) est publiée par `release.yml` (`trivy-worker`) et construite en CI sur les PR ; `make images-up` lance Redis et le worker en local.
- **Non fait** : aucun test contre un Redis réel ni contre
  un Trivy réel (fakes uniquement) ; pas de test Playwright de la nouvelle page.
