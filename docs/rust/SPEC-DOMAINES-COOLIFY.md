# Spécification : domaines Coolify et cohérence DNS Headscale

> **Statut : implémentée côté deployer (commits locaux), à valider sur cloud-infra réel avant la suppression des fichiers.** Cette évolution prépare la suppression
> des fichiers `endpoint.md` / `endpoints.md` de cloud-infra. Elle ne modifie
> pas Coolify, Headscale, les compose ou cloud-infra par elle-même.

## 1. Objectif et périmètre

Remplacer la lecture des fichiers Markdown d'endpoints par un inventaire
fiable des domaines configurés dans Coolify. Les domaines viennent de Coolify ;
les labels des services Compose associés permettent de déterminer les
middlewares Traefik applicables à chaque route, notamment `private-app` pour
identifier un accès restreint au VPN. Un domaine nécessitant le VPN doit en
outre être déclaré dans le DNS Headscale.

Le périmètre couvre tous les consommateurs de ces fichiers dans le deployer,
pas seulement la page Traefik. La lecture est seule : aucune modification de
Coolify, de Traefik, du DNS ou du dépôt d'infrastructure ne découle d'une
vérification. La suppression des fichiers dans cloud-infra est une opération
distincte, après validation de la migration.

## 2. Situation actuelle

- Le statut du diagramme utilise les `fqdn` Coolify lorsqu'ils sont présents,
  sinon les domaines des `endpoint.md` ; ses middlewares viennent actuellement
  de ces fichiers. Voir [`status.rs`](../../rust/web/src/status.rs) et
  [`endpoints.rs`](../../rust/web/src/endpoints.rs).
- La page Traefik découvre ses stacks et ses routes à partir des `endpoint.md`
  et calcule déjà un indicateur DNS Headscale. Elle lit
  `commun/headscale/ips-tailnet.yaml`, section `domaines` : voir
  [`traefik_repo.rs`](../../rust/web/src/traefik_repo.rs).
- L'adaptateur Coolify courant lit `fqdn` dans les listes de ressources ; son
  modèle indique que ce champ est absent pour les services et les bases. Il
  ne fournit pas aujourd'hui la correspondance domaine/service Compose :
  voir [`coolify_http.rs`](../../rust/adapters/src/coolify_http.rs).
- La résolution des sauvegardes déduit aussi des URL Databasus et Zerobyte
  depuis `endpoint.md` : voir
  [`resolve.rs`](../../rust/domain/src/backups/resolve.rs). Ce chemin ne peut
  pas être oublié lors de la suppression.
- La tâche `verification-coherence` utilise actuellement
  [`consistency.rs`](../../rust/domain/src/consistency.rs). L'indicateur DNS
  de la page Traefik ne constitue pas encore le contrôle demandé dans cette
  tâche.

## 3. Inventaire des domaines

### Source et identité

1. Utiliser les équipes Coolify configurées et les liaisons `.coolify.yaml`
   existantes pour identifier une ressource par **équipe, type et UUID**, et
   la rattacher à sa stack, y compris les liaisons d'un fichier parent.
   Une liaison absente, invalide ou ambiguë ne doit pas produire de
   correspondance supposée.
2. Lire les domaines configurés dans Coolify pour chaque type de ressource
   pertinent, y compris les applications et les services Compose. Exploiter
   l'identité du sous-service retournée par Coolify lorsqu'elle est disponible.
   Les bases et les ressources sans exposition restent prises en charge sans
   inventer de domaine.
3. La réponse de liste actuelle ne suffit pas nécessairement : vérifier les
   API de détail et le format réellement exposé par la version de Coolify
   utilisée. Si les domaines ou leur association au service ne sont pas
   accessibles avec les API et permissions disponibles, signaler la limite
   comme **non vérifiable**, et non comme une liste vide. Cette vérification
   est un prérequis à la bascule, pas une hypothèse de cette spécification.
4. Conserver pour chaque exposition sa provenance Coolify, l'équipe, la
   ressource et, si elle est certaine, le service Compose. Conserver URL,
   schéma, hôte, chemin et port explicitement fournis ; distinguer un port
   interne indiqué dans la configuration Coolify d'un éventuel port d'accès
   public. Ne pas les déduire d'un Markdown.
5. Gérer plusieurs domaines par ressource et par service, y compris plusieurs
   chemins pour un même hôte. Dédupliquer seulement les expositions
   réellement identiques dans leur contexte ; ne pas fusionner deux services
   ou routeurs différents au seul motif qu'ils partagent un domaine.

Un résultat Coolify explicitement complet et sans domaine signifie « aucun
domaine configuré » ; une réponse partielle, un champ non pris en charge, une
erreur d'accès ou une équipe indisponible signifie « non vérifiable ». Une
ressource inconnue ou non liée est identifiée séparément. Ne jamais présenter
un échec comme une absence d'exposition, ni recourir à `endpoint.md`,
`endpoints.md` ou `hub.yaml` pour compléter ou remplacer les domaines.

## 4. Association aux labels et classification de l'accès

- Lire les labels du service Compose **associé à l'exposition** en respectant
  les formes de labels admises par Compose, les fichiers et surcharges
  effectivement utilisés, et les variables résolues lorsqu'elles sont
  nécessaires. Identifier les routeurs et leurs listes de middlewares ainsi
  que le label Coolify de middleware s'il s'applique à cette route. Faire
  correspondre domaine, service et routeur avec des éléments explicites et
  non par le seul nom de la stack.
- Lorsque plusieurs routeurs existent, garder leurs middlewares séparés :
  une route privée ne rend pas privées toutes les routes du service ou de
  la stack. Si la correspondance ou la résolution est impossible, marquer
  l'accès **inconnu / non vérifiable**, sans attribuer arbitrairement un
  routeur ni classer la route publique.
- Appliquer les règles existantes de
  [`exposition.rs`](../../rust/domain/src/traefik/exposition.rs) : le nom
  `private-app`, avec ou sans suffixe de fournisseur (`@file`, par exemple),
  indique un accès restreint VPN. Sans ce middleware, une route dont les
  middlewares applicables sont connus est publique selon cette convention.
  Les axes réseau et authentification restent distincts et cumulables ; les
  middlewares inconnus restent visibles.
- Le compose du dépôt est une **configuration déclarée**, pas une preuve de
  l'état effectivement déployé. Afficher sa provenance et, si la révision ou
  la configuration déployée ne peut être vérifiée, ne pas prétendre avoir
  contrôlé le routage effectif. Les modifications non déployées, middlewares
  en chaîne ou définitions dynamiques qui empêchent une conclusion certaine
  doivent être signalés comme tels, sans conclusion de sécurité abusive.

Une route Coolify sans service associé avec certitude reste visible avec son
domaine et son accès inconnu. Ne pas afficher tous les middlewares de la stack
comme s'ils s'appliquaient à elle. Les configurations dynamiques Traefik
existantes restent consultables ; cette évolution n'affirme pas que tous les
routeurs dynamiques sont inventoriés par les domaines Coolify.

## 5. Contrôle de cohérence VPN / DNS Headscale

Ajouter à `verification-coherence` un constat pour **chaque domaine dont une
route est identifiée comme restreinte VPN** et dont l'hôte n'est pas déclaré
dans `commun/headscale/ips-tailnet.yaml`, section `domaines`. Émettre une
erreur `vpn-dns-headscale-manquant`, rattachée à la stack et contenant le
domaine, la ressource et le service ou routeur lorsque connus, ainsi que le
chemin du fichier à corriger. Une erreur de cohérence n'effectue aucune
correction automatique.

- Comparer les noms d'hôte exacts sans distinction de casse, après retrait du
  point DNS final éventuel ; ignorer schéma, chemin et port. Une inscription
  pour un autre sous-domaine n'est pas une correspondance. Plusieurs chemins
  sur le même hôte ne doivent pas multiplier inutilement le constat pour une
  même ressource/service ; des ressources distinctes gardent leur contexte.
- Un accès public n'impose pas de déclaration Headscale. Une authentification
  OIDC seule n'implique pas un VPN ; VPN et OIDC peuvent coexister. La présence
  dans Headscale ne prouve ni l'accessibilité effective ni la restriction
  réseau, et une entrée Headscale ne suffit pas à qualifier une route privée.
- Si le fichier ou la section est absent, illisible ou invalide, ou si le
  domaine, la liste des routes ou leur classification ne peut être établie,
  produire un état/constat **non vérifiable** explicite avec sa cause. Ne
  déclarer ni conformité ni absence certaine. Distinguer une liste de domaines
  valide mais vide d'une liste non lisible. Une panne d'une équipe Coolify ne
  doit pas masquer les résultats des autres.
- Le contrôle compare les déclarations, pas l'état DNS réellement servi :
  vérifier séparément que la section `domaines` est bien la source utilisée
  par la configuration Headscale du dépôt avant la mise en service. Les
  valeurs cibles/IP, le déploiement effectif et la résolution depuis un client
  VPN ne sont pas validés par cette règle.

Les constats suivent le mécanisme existant de rapport et de sévérité ; ils
doivent également apparaître dans les vues qui reprennent ces constats, sans
confondre « non vérifiable » et succès.

## 6. Surfaces, compatibilité et sauvegardes

- Alimenter page Traefik, détail du diagramme, API de statut et contrôle de
  cohérence depuis un modèle d'exposition partagé, avec provenance, état de
  lecture et accès par route. Conserver les autres fonctions de la page
  Traefik, notamment les fichiers dynamiques et la synchronisation.
- Adapter les contrats API et les types web : ne plus annoncer
  `endpoint.md` comme source, ne pas conserver un tableau global de
  middlewares qui ferait croire qu'ils s'appliquent à toutes les routes.
  Gérer les clients existants par une transition explicite ou une évolution
  coordonnée ; documenter les champs et états modifiés. Les sources,
  messages, fixtures, mocks et tests ne doivent plus dépendre des fichiers
  Markdown.
- Supprimer aussi la déduction d'URL depuis `endpoint.md` pour Databasus et
  Zerobyte. Préserver la priorité des URL explicites et les chemins de
  configuration existants. L'URL déduite doit provenir d'une exposition
  Coolify rattachée sans ambiguïté au service concerné ; aucune URL ne doit
  être choisie arbitrairement lorsqu'il y en a plusieurs. Si la résolution
  est impossible, signaler clairement la cause et utiliser uniquement les
  replis de configuration déjà explicitement prévus ; ne pas écrire une
  URL inventée ni lancer silencieusement une opération avec une mauvaise
  cible. Préserver les parcours locaux/offline par configuration explicite,
  sans imposer un accès Coolify implicite aux fonctions pures.
- Les données Coolify et les erreurs sont accessibles selon les droits
  existants. Ne jamais exposer de jetons, secrets, valeurs de variables
  d'environnement ou compose brut contenant des secrets dans les API,
  journaux et messages. La lecture Coolify reste côté serveur.

## 7. Fraîcheur et défaillances

Mutualiser les lectures identiques et respecter les mécanismes existants de
cache et de reprise en cas de limitation Coolify. Indiquer l'heure de lecture
et distinguer résultat courant, périmé, en attente et échec. Un ancien
résultat éventuellement conservé ne prouve pas une vérification actuelle ;
il ne doit pas alimenter silencieusement un contrôle présenté comme réussi.
Un rafraîchissement doit permettre de retrouver un état vérifiable après
retour de Coolify ou correction des fichiers.

## 8. Migration et critères d'acceptation

1. **Inventorier sur cloud-infra réel** les deux noms de fichiers, leurs
   consommateurs et les types de ressources/domaines concernés. Vérifier la
   source Headscale et les données Coolify nécessaires, notamment les
   services Compose, les labels effectifs, les permissions et la sémantique
   des ports. Ce dépôt n'étant pas disponible lors de la rédaction, ces
   vérifications restent ouvertes.
2. Implémenter et tester le nouveau modèle et tous ses consommateurs.
   Comparer les expositions attendues avec Coolify avant suppression ; les
   différences doivent être examinées, sans considérer les Markdown comme
   vérité. Traiter les domaines absents de Coolify et les associations
   impossibles avant de supprimer la documentation correspondante.
3. Valider que les sauvegardes fonctionnent avec les URL explicites ou
   résolues, y compris en mode local/offline, et qu'aucun consommateur actif
   ne lit encore les Markdown. Adapter documentation et exemples.
4. Déployer le deployer compatible, contrôler les résultats et seulement
   ensuite proposer séparément la suppression des fichiers dans cloud-infra.
   Prévoir un retour arrière du deployer et conserver les fichiers tant que
   les contrôles de migration ne passent pas.

Tests d'acceptation minimaux :

| Cas | Résultat attendu |
| --- | --- |
| Domaine Coolify, route `private-app@file`, hôte déclaré dans Headscale | Accès VPN ; contrôle DNS conforme. |
| Même route, hôte absent d'une liste Headscale valide | Erreur `vpn-dns-headscale-manquant` dans le rapport de cohérence. |
| Deux routes du même service, une publique et une privée | Classification et contrôle DNS par route, sans propagation du middleware. |
| VPN et `forwardAuth` sur une route | VPN et authentification affichés ; contrôle DNS appliqué. |
| Hôte déclaré en casse différente ou avec point final ; URL avec chemin et port | Correspondance exacte après normalisation de l'hôte. |
| Fichier DNS absent ou invalide ; Coolify indisponible ; association ambiguë | Non vérifiable avec cause, jamais conforme ni fausse absence. |
| Réponse Coolify complète sans domaine | Aucun domaine configuré, distinct d'une réponse incomplète. |
| Plusieurs équipes, une indisponible | Les résultats des autres équipes restent disponibles. |
| Plusieurs services/domaines et plusieurs URL candidates pour une sauvegarde | Association exacte ou ambiguïté explicite, jamais choix arbitraire. |
| Fichiers Markdown absents | Diagramme, Traefik, cohérence et sauvegardes ne les lisent plus. |

Ajouter des tests unitaires des associations et de la règle DNS, des tests
d'adaptateur avec réponses Coolify représentatives des types supportés, puis
des tests API/interface et de sauvegarde couvrant ces scénarios. Vérifier
les contrats existants et l'absence de fuite de secrets.

## 9. Décisions d'implémentation (valeurs les plus sûres retenues)

- **Modèle** : `rust/domain/src/domaines.rs` (exposition, accès par route, contrôle VPN/DNS, URL de service). Lecture Coolify : `HttpCoolify::domaines` (applications : `fqdn` ou `docker_compose_domains` ; services : détail `/api/v1/services/{uuid}` → `applications[]`, un sous-service par domaine ; bases : aucun). Un détail sans `applications` est « non vérifiable » (version Coolify non prise en charge), jamais « sans domaine ». **À vérifier sur l'instance réelle** (§8.1).
- **Port** : seul le port interne indiqué dans Coolify est conservé ; aucun port public n'est déduit.
- **Accès** : labels du seul compose que Coolify déploie (`compose.yaml`/`.yml`, pas d'override). Routeur explicite dont la règle `Host()` (et `Path*` éventuel) vise le domaine, sinon label `coolify.traefik.middlewares`, sinon aucun middleware (public). Variables `${X:-défaut}` résolues par leur défaut ; sans défaut, accès inconnu. Plusieurs routeurs aux middlewares différents, service non identifié, compose illisible, ressource non liée ou liaison ambiguë : accès **inconnu**. Application Coolify hors Compose : accès inconnu.
- **Fraîcheur** : cache de 20 s par équipe, jamais resservi après échec ; un échec rend l'équipe/ressource « non vérifiable » (pas de résultat périmé). Rafraîchissement = prochaine lecture.
- **Cohérence** : `vpn-dns-headscale-manquant` (erreur, par stack/service/hôte) et `vpn-dns-non-verifiable` (avertissement : équipe, ressource, accès inconnu ou fichier DNS illisible), étape « VPN et DNS Headscale ».
- **API** : `GET /api/diagram/status` (`exposures[].acces`, `domaines_lecture`, `domaines`) et `GET /api/traefik` (`depot.serveurs[].routes[]` : `acces`, `acces_cause`, `etat` = `url`/`aucun_domaine`/`non_verifiable`, `depot.domaines`, `depot.headscale`). Champ `middlewares` global de ressource supprimé ; `source` vaut toujours `coolify`. Mise à jour web et déployer livrées ensemble.
- **Sauvegardes** : l'URL explicite prime ; sinon exposition Coolify du service (origine `schéma://hôte`), ambiguïté signalée, jamais de choix arbitraire. Hors ligne : `urls: None` ; options `--coolify` des commandes `valider-sauvegardes`/`sync-sauvegardes`. La gateway utilise `ressources.yaml` (inchangé).
- **Reste à faire** : valider sur cloud-infra réel, comparer avec Coolify, puis proposer séparément la suppression des `endpoint.md`.
