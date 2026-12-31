# Redémarrage de clusters par le deployer : spécification générique

> **Statut : spécification, aucun code.** Écrite le 26/12/2026, remplace `KEYCLOAK-REDEMARRAGE.md` (même jour) après la demande de généraliser :
> le mécanisme vaut pour **tout cluster** « de même principe » ; Keycloak en est la **première définition** (annexe A). Les points marqués
> **à vérifier** n'ont été constatés ni dans le code du deployer ni sur les serveurs. Les décisions déjà prises (droits, audit chaîné, mode d'écriture,
> ré-authentification) viennent de `KEYCLOAK-CLIENTS.md` et `KEYCLOAK-ACCES.md`.

## 1. Objet et principe

Un **cluster** est ici un ensemble de **membres** qui rendent ensemble un service, chacun porté par une ou plusieurs ressources Coolify, et qu'on doit
redémarrer ou redéployer **un membre à la fois** pour ne pas interrompre le service. Le principe commun :

1. vérifier que le cluster est **complet et sain** ;
2. traiter les membres **dans l'ordre, un par un** ;
3. après chaque membre, attendre qu'il soit **sain** et que le **cluster ait convergé** (le groupe est de nouveau complet) ;
4. **s'arrêter au premier problème**, sans toucher aux membres suivants ;
5. tout **tracer et auditer**, depuis l'interface seulement, avec des droits renforcés.

Aujourd'hui : le cluster **Keycloak** (2 membres, data2 et project), déployé par le workflow GitHub `deploy-keycloak.yml` (runner dédié
`[self-hosted, keycloak]`, déclenché à la main ou par push) ; ce workflow est remplacé par une tâche du deployer. Demain : tout autre cluster (réplique
PostgreSQL + proxy, grappe de nœuds applicatifs, etc.) s'ajoute **en déclarant une définition** dans le dépôt, sans nouvelle pipeline ni nouvel écran.

**Dans le périmètre** : la mécanique générique (définition, plan, exécution, arrêt, reprise, verrous, audit, interface) et la définition Keycloak.
**Hors périmètre** : arrêt complet coordonné d'un cluster, bascule d'un rôle primaire/réplique, drain d'un répartiteur de charge (voir §17), gestion des
clients Keycloak (`KEYCLOAK-CLIENTS.md`).

## 2. Décisions de principe

1. **Deux pipelines génériques**, pas une par cluster :
   - `cluster-lecture` : état d'un cluster (lecture seule, ouverte au rôle lecteur, parallélisable) ;
   - `cluster-redemarrage` : l'opération. Entrée `cluster` = nom d'une définition.
   Les constantes vont dans `deployer_domain::cluster`.
2. **Un cluster = une définition déclarative** dans le dépôt cloud-infra (§6), validée, jamais saisie dans l'interface. Pas de script, pas de commande libre :
   uniquement des **types de contrôle** prédéfinis (§7). Un nouveau cluster qui a besoin d'un type de contrôle inexistant demande une évolution du deployer,
   pas une porte dérobée dans le YAML.
3. **Interface, plus une Action GitHub pour le redémarrage seulement** : `cluster-lecture` et `cluster-redemarrage` sont d'audience interface (le routeur
   exposé à GitHub (8081) ne les connaît pas). Le redémarrage d'un cluster complet est aussi lançable par l'Action `actions/cluster` (§6.4), par une
   pipeline distincte d'audience GitHub (`cluster-redemarrage-github`). Aucun déclenchement par push.
4. **Droits déclarés par la définition**, bornés par le deployer (§4) : une définition peut **durcir** (rôle plus élevé, validation supplémentaire) mais
   jamais **assouplir** le plancher du deployer.
5. **Une opération d'écriture à la fois par cluster**, et des **familles d'exclusion** entre clusters et autres tâches (§9).
6. **Invariant central** : jamais plus de `max_indisponibles` membres hors service en même temps (1 par défaut), testé (§15).
7. **Pas de retour arrière automatique** : l'arrêt au premier échec laisse les autres membres intacts ; la remise en état est une décision de
   l'opérateur (§8).
8. **Dépendance circulaire reconnue** : un cluster peut être une dépendance du deployer lui-même (Keycloak l'authentifie). La définition le déclare et le
   deployer applique des garde-fous (§10).

## 3. Une seule action : redémarrer

Il n'y a qu'**une** action, `redemarrer`, et un seul mot dans l'interface. **Redémarrer un cluster redéploie ses ressources dans Coolify** : ce n'est pas
un simple reboot des conteneurs. Pour chaque ressource du membre (hors groupes optionnels non inclus), le deployer appelle l'endpoint de déploiement de Coolify
(`POST /api/v1/deploy?uuid=<uuid>&force=true`, repli sur GET si POST est refusé), jamais l'endpoint `restart` ; `force=true` reconstruit et recrée les
conteneurs. Le `deployment_uuid` renvoyé est **obligatoire** (sans lui, l'opération échoue : jamais de faux succès) et il est suivi jusqu'à son état final
(`finished` = succès ; `failed` ou `cancelled-by-user` = arrêt au premier échec, sans relance ; au-delà de `delais.coolify` = échec). L'aperçu, l'audit
(« redemarrer (redéploiement Coolify) … ») et les textes d'aide le disent. L'ancienne distinction (mode `redeployer`, commit visé, comparaison des commits)
reste retirée : aucune entrée `mode` (une ancienne valeur `redemarrer` ou `redeployer` reçue d'un client est ignorée) ; les anciennes tâches et lignes
d'audit restent lisibles. Les contrôles préalables (Automatic Deploy, déploiements en cours) et les contrôles de santé et de convergence après chaque membre
sont inchangés. La route `deploy` de Coolify 4.7.13 (méthode, forme de la réponse) est **à vérifier au premier essai réel** : le port (§12) la cache derrière
une seule méthode, dans `HttpCoolifyCluster`.

## 4. Déclenchement, droits, ré-authentification

Plancher du deployer (non modifiable par une définition) :

- **Réseau** : interface derrière le VPN Headscale (`deploy.project.silvain.eu`, domaine `private-app`), puis OIDC Keycloak ; aucune écoute GitHub sauf `cluster-redemarrage-github` (§6.4).
- **Rôle** : **administrateur** pour lancer (le rôle lecteur voit l'état seulement). Pour Keycloak, « administrateur » = `deployer-keycloak-admin` ; pour
  un autre cluster, le groupe est celui que la définition nomme (`droits.lancer: [groupe, …]`), **qui doit être inclus dans les groupes administrateurs du
  deployer ou dans une liste déclarée côté Coolify** (variable `DEPLOYER_CLUSTER_<NOM>_ADMIN_GROUPS`) : un nom de groupe écrit dans le dépôt ne suffit
  jamais à lui seul à accorder un droit.
- **Mode d'écriture** : `DEPLOYER_CLUSTER_MODE=off|lecture|ecriture` (défaut **`lecture`**), surchargeable par cluster
  `DEPLOYER_CLUSTER_<NOM>_MODE`, réglé dans Coolify, jamais dans le dépôt. En `lecture`, l'état et l'aperçu fonctionnent, le redémarrage est refusé
  (`403 mode_lecture`).
- **Ré-authentification récente** : session de moins de `DEPLOYER_REAUTH_MINUTES` (10, valeur existante `DEPLOYER_KEYCLOAK_REAUTH_MINUTES` reprise) ; sinon
  `403 validation_supplementaire_requise` et « Se reconnecter » (`/auth/login?reauth=1`).
- **Confirmation par saisie** : le mot `redemarrer`, revérifié par le serveur (entrée `confirmation`).
- **Anti-CSRF** `X-Requested-With: deployer`, cookie `HttpOnly`/`SameSite`.
- **Validation supplémentaire** (jamais un plafond bloquant) : au-delà de `seuils.operations_par_jour` (3 par défaut, par cluster) ou si une ressource
  « à impact » est incluse (§6.3), second écran récapitulatif et `confirmation_forte` exigée. Une définition peut abaisser les seuils, jamais les relever.
- **Une personne suffit** (décision du 26/12).

## 5. Entrées de la pipeline `cluster-redemarrage`

| Entrée | Type | Obligatoire | Sens |
|---|---|---|---|
| `cluster` | string | oui | nom d'une définition connue (sinon 422) |
| `membres` | array de string | non (tous) | restreint à certains membres (réparation, §7.4) |
| `groupes_optionnels` | array | non (`[]`) | clés des groupes optionnels à inclure (§6.3) ; aucun par défaut |
| `reprise_de` | string | non | tâche `interrupted`/`failed` dont on saute les membres terminés (§8.3) |
| `confirmation` | string | oui | mot à retaper |
| `confirmation_forte` | boolean | non | exigée au-delà des seuils |
| `apercu` | boolean | non | calcule le plan et les contrôles préalables sans rien écrire dans Coolify |

Entrées inconnues refusées (422), valeurs validées avant la ligne SQLite (`Pipeline::validate`), jamais de secret dans `params`. `cluster-lecture` prend
seulement `cluster`.

## 6. Définition d'un cluster

### 6.1 Où et comment

Un fichier par cluster : `src/project/deployer/config/clusters/<nom>.yaml` (dossier central du deployer, comme `ressources.yaml` et `keycloak.yaml`),
version 1, **champs inconnus refusés**, validé par une sous-commande `valider-clusters` et par `lint.yml`. Les ressources sont désignées **par stack du
catalogue** (`serveur/stack[/sous-stack]`), résolues en uuid par les liaisons `.coolify.yaml` : aucun uuid dans le fichier. Le nom du fichier est le nom du
cluster (`[a-z0-9-]{1,40}`).

### 6.2 Schéma (version 1)

```yaml
version: 1
cluster: <nom>                         # = nom du fichier
titre: <libellé affiché>
strategie: glissante                   # v1 : un membre à la fois ; « arret_complet » réservée (§17)
max_indisponibles: 1                   # membres simultanément hors service (>= 1, < nombre de membres)
droits: { lancer: [<groupe>], lire: [<groupe>] }   # durcissement seulement (§4)
dependance_du_deployer: false          # vrai si le cluster authentifie ou héberge le deployer (§10)
exclusions: [<famille>, …]             # familles d'exclusion partagées (§9)
github:                                # facultatif : workflows GitHub autorisés à lancer le redémarrage (§6.4)
  { depots: [<org/depot>], refs: [refs/heads/main], environnements: [<env>], workflows: [".github/workflows/x.yml@refs/heads/main"] }

membres:                               # l'ordre n'est PAS ici : il vient de `ordre`
  <id>:
    titre: <libellé>
    ressources:                        # ressources Coolify du membre, dans l'ordre d'action
      - { stack: <serveur/stack>, role: service }
      - { stack: <serveur/stack>, role: donnees, groupe: <groupe optionnel>, impact: ecriture }
    controles: [<contrôle>, …]         # états à obtenir, par type (§7)
ordre: [<id>, …]                       # ordre unique des membres, complet
groupes_optionnels:                    # facultatif : groupes de ressources exclus par défaut (§6.3)
  <groupe>: { titre: <libellé>, description: <texte court> }

groupe:                                # convergence du cluster (quorum, §7.3)
  controle: <contrôle>                 # évalué sur CHAQUE membre
delais: { coolify: 600, sante: 600, convergence: 300, stabilisation: 30, total: 3600 }
seuils: { operations_par_jour: 3 }
surveillance: { intervalle_min: 15, duree_min: 120 } # facultatif : valeurs par défaut ; duree_min: 0 désactive
compatibilite: { type: version, source: …, regle: meme_mineure }   # facultatif (§7.5)
```

### 6.3 Groupes optionnels et « impact »

Une définition peut déclarer des **groupes optionnels** nommés (`groupes_optionnels`), par exemple `database` (les bases de données des membres) ou
`redis`. Une ressource qui porte `groupe: <nom>` appartient à ce groupe (un seul groupe par ressource). **Par défaut, aucune ressource de groupe n'est
touchée** : l'opérateur choisit, à chaque opération manuelle, les groupes à inclure (entrée `groupes_optionnels`, étape « Groupes optionnels » de
l'assistant, §13). Les ressources des groupes inclus sont traitées **après** les ressources de base d'un même membre, dans l'ordre du fichier.

Validation de la définition : clé de groupe admise et titre requis ; chaque `groupe` d'une ressource est déclaré ; un groupe déclaré a au moins une
ressource ; chaque membre garde au moins une ressource hors groupe ; une stack n'apparaît qu'une fois (donc dans au plus un groupe). Le plan refuse un groupe
inconnu, ou sans ressource chez les membres sélectionnés (réparation d'un seul membre). Les groupes n'agissent pas sur les familles d'exclusion ni sur
`ordre` : les ressources restent celles du même membre, au même moment.

`impact: ecriture` (ou `service`), permis seulement sur une ressource de groupe, déclare qu'agir dessus **coupe une fonction du cluster** (ex. la base
primaire coupe les écritures) : l'assistant l'affiche, et la validation supplémentaire (§4) devient obligatoire dès qu'un groupe à impact est inclus.

L'assistant de l'interface et l'Action GitHub (§6.4) les proposent : **c'est à l'appelant de décider** s'ils sont nécessaires. Le groupe est consigné dans l'audit (« groupes optionnels : … »), le résultat de la tâche (`groupes_optionnels`), le bandeau « opération en
cours » de la page du cluster, et repris par « Reprendre ».

### 6.4 Action GitHub : redémarrer un cluster complet

L'Action composite `actions/cluster` (générique : paramètre `cluster`) est appelée par le workflow `deploy-keycloak.yml` de cloud-infra, **ciblé sur Keycloak**
(cluster fixé dans le fichier, aucune entrée `cluster`), sur un runner GitHub standard (`ubuntu-latest`, **sans runner dédié**). Il remplace l'ancien
`deploy-keycloak.yml` (déploiement par l'API Coolify sur runner auto-hébergé) : plus d'attente de « deux exécutions réelles », le retrait est acté.
Déclencheurs : `push` sur `main` (dossiers Keycloak, définition du cluster, workflow) = cluster complet, **aucun groupe optionnel**, pas d'aperçu ;
`workflow_dispatch` = groupe `database` au choix, aperçu. **Aucune confirmation à saisir** : lancer le workflow vaut confirmation (le push est la décision ;
le lancement manuel est protégé par l'environnement GitHub `production`) ; le workflow ciblé fixe `confirmer: true`, que l'Action (défaut `false`, Action
générique) et le serveur exigent toujours. L'Action crée la tâche `cluster-redemarrage-github` sur la gateway,
la suit jusqu'à sa fin, écrit le résumé et échoue si l'opération n'est pas un succès. Entrées : `cluster`, `groupes_optionnels` (liste, vide = aucun),
`confirmer`, `apercu`, `delai`. C'est le même service que l'interface : mêmes membres, même ordre, mêmes contrôles et mêmes conflits.

**Résumé fiable** (job summary et artefact `cluster-resume`, écrits à toute sortie, sans secret) : issue réelle parmi `reussi`, `apercu`, `echec`, `refuse`,
`mode_lecture` (« rien n'a été redémarré »), `indetermine` (délai dépassé : l'opération peut encore tourner, avertissement) et `non_lance` ; lien vers la
page du run du deployer, cluster, groupes inclus ou exclus, déclencheur et commit, durée, membres dans l'ordre (statut, version avant → après, durée),
étape en échec et cause. Jamais « réussi » sans une tâche terminée avec succès. En mode lecture, le push échoue (rouge) avec ce message.

Authentification : **jeton OIDC GitHub** comme les autres actions (aucun secret). Le jeton est comparé à la liste blanche exacte du bloc `github` de la
définition du cluster (`depots`, `refs`, `environnements`, `workflows` sous la forme `.github/workflows/x.yml@refs/heads/main`, sans joker) ; un cluster
sans bloc `github` n'est pas lançable depuis GitHub, et le refus ne dit rien de la liste. Garde-fous conservés : `DEPLOYER_CLUSTER_MODE=ecriture` (hors
aperçu) et **confirmation forte toujours exigée** (`confirmer: true` ; `confirmation_forte` côté API), à la place du mot à retaper et de la ré-authentification,
propres à l'interface. Non repris par l'Action : réparation d'un seul membre (`membres`) et reprise (`reprise_de`), réservées à l'interface.

## 7. Contrôles : types prédéfinis

Chaque contrôle renvoie une valeur de domaine `EtatControle::{Ok, Ko(cause), Inconnu(cause)}` (jamais une chaîne). `Inconnu` (sonde injoignable) est
traité comme `Ko` pour avancer, mais le rapport distingue « le membre est malade » de « le deployer ne peut pas le joindre ».

| Type | Paramètres | Sert à |
|---|---|---|
| `coolify_sante` | `ressource` (ou toutes celles du membre), `attendu` (défaut `running:healthy`) | santé Coolify ; `running:starting`/`unknown` tolérés `DEPLOY_SANTE_GRACE` (30 s) |
| `http` | `url`, `statut` (200), `json` (chemin → valeur attendue, facultatif) | readiness, réponse fonctionnelle |
| `metrique` | `url`, `nom`, `valeur` (nombre = égalité, ou `taille_groupe` = au moins le nombre de membres : un nœud temporaire en plus passe) | taille de groupe, retard de réplication exposé par une métrique |

Règles de sécurité des contrôles : **GET uniquement**, délai court, redirections non suivies, `url` validée (schéma `http(s)`, hôte dans les plages
tailnet `100.64.0.0/10` ou dans une liste déclarée côté Coolify `DEPLOYER_CLUSTER_SONDES_HOTES`), aucune interpolation de secret. Des types
supplémentaires (SQL en lecture seule, TCP) s'ajoutent au deployer par code et par revue (§17, question 6) ; la définition ne peut pas en inventer.

### 7.1 Santé d'un membre

Un membre est **sain** quand **tous** ses contrôles sont `Ok` ensemble (ressources `running:healthy` comprises).

### 7.2 Cluster complet

Le cluster est **complet** quand tous ses membres sont sains et que le contrôle de `groupe` est `Ok` sur chacun. Un cluster incomplet n'est pas redémarré
(§7.4).

### 7.3 Convergence (quorum)

`groupe.controle` exprime « chaque membre voit les autres » (typiquement `metrique` de taille de groupe égale au nombre de membres). Avec deux membres,
il n'y a pas de quorum au sens d'une majorité : la règle est « le groupe est de nouveau **complet** avant de toucher le membre suivant ». Si la définition
n'a pas de `groupe`, la convergence se réduit à « tous les contrôles Ok + stabilisation » et le rapport l'écrit en avertissement (« convergence non
mesurée »).

### 7.4 Réparer un membre défaillant

Si un membre est hors service au départ, la tâche n'agit pas sur l'ensemble : l'opérateur la lance avec `membres: [<membre en panne>]`. Les contrôles
préalables sont **limités** : les **autres** membres doivent être sains (ils portent le service) et l'on ne touche **jamais** le dernier membre sain pour
en réparer un autre. À la fin, le cluster doit être complet.

### 7.5 Compatibilité de version

`compatibilite` (facultatif) sert à **lire la version en marche** de chaque membre (`source` : contrôle `http` + chemin JSON), affichée sur les cartes et
comparée entre membres à la vérification finale. Le redémarrage ne change pas l'image : plus de comparaison avec la version cible du dépôt ni de refus
de montée de version (ils ne concernaient que l'ancien redéploiement).

## 8. Déroulement, échec, reprise

### 8.1 Étapes (une pipeline, des étapes détaillées)

Tracées avec `RunContext::step_with`, éléments de type `membre` et `ressource Coolify`, pour l'onglet Flow :

1. **Plan** : lecture et validation de la définition ; résolution des ressources en uuid ; ordre de la définition ; liste des actions. Refus si une ressource
   n'a pas de liaison Coolify.
2. **Exclusions** : tâche en conflit en cours (§9) ou déploiement Coolify en cours sur une des ressources (file de déploiements).
3. **État initial** (lecture seule, gardé au rapport) : statut Coolify et commit de chaque ressource, valeur de chaque contrôle, version.
4. **Contrôles préalables bloquants** : cluster complet (ou réparation, §7.4) ; file Coolify vide ; « Automatic Deploy »
   désactivé sur les ressources visées (champ `is_auto_deploy_enabled` de `GET /api/v1/<type>/<uuid>`, ou sous `settings` ; s'il est absent, nul ou inattendu, la valeur reste **inconnue** : avertissement non bloquant qui nomme la route et le champ, et renvoie à la vérification manuelle dans Coolify, Configuration > Advanced > Auto Deploy ; un 403 ou un 404 bloque avec son code HTTP); si une
   ressource « à impact » est incluse, contrôles supplémentaires déclarés par la définition (ex. dernière sauvegarde récente).
5. **Par membre, dans l'ordre, une sous-étape par phase** (le suivant ne commence qu'à la fin du précédent) : *action Coolify* (redéploiement, suivi
   du déploiement jusqu'à `finished`, délai `coolify`) → *santé* (`coolify_sante`, délai `sante`) → *contrôles du membre* → *convergence du groupe* (délai
   `convergence`) → *stabilisation* (pause `stabilisation`, puis relecture de la santé de **tous** les membres ; un membre qui retombe arrête la tâche).
6. **Vérification finale** : cluster complet, groupe convergé, mêmes versions (avertissement si elles diffèrent).
7. **Rapport** : résumé, durée par membre, commit/version avant et après, taille du groupe, constats ; résultat structuré
   `{cluster, membres:[{id, avant, apres, duree_s}], commit, groupe}`.

### 8.2 Règles d'arrêt

- Le **premier** échec d'une étape bloquante arrête la tâche : statut `failed`, constat d'erreur, **aucun membre suivant n'est touché**.
- **Une seule relance automatique**, pour un membre non revenu sain dans les délais : second redéploiement Coolify sur la **même** ressource, tracé
  « Nouvelle tentative ». Jamais de boucle. `delais.total` est un arrêt dur.
- À l'arrêt, le rapport dit l'état du cluster en clair (« membre A sain, non touché ; membre B en échec depuis 10:42 ; le service est porté par A ») avec le
  lien du déploiement Coolify ; l'interface propose « Reprendre ».
- **Aucun retour arrière automatique.** Un redémarrage ne change ni le commit ni l'image : rien à annuler.

### 8.3 Interruption et reprise

Si le service du deployer redémarre pendant la tâche, la règle générale s'applique : `interrupted` au démarrage (pas de point de reprise : le deployer ne
redéploie pas sa propre ressource ici) ; Coolify poursuit l'opération déjà demandée ; l'alerte « Alertes à traiter » du tableau de bord signale
« le cluster <nom> peut être dans un état intermédiaire ».

La **reprise** est idempotente : `reprise_de` désigne une tâche `interrupted` ou `failed` ; la nouvelle tâche relit son rapport, saute les membres dont la
phase « contrôles du membre » est terminée en succès, **rejoue les contrôles préalables sur l'état réel** (jamais sur l'état mémorisé) et continue au
premier membre non terminé. Une reprise est une tâche distincte, liée à la première dans ses entrées et son audit, avec les mêmes droits et la même
ré-authentification.

## 9. Verrous et exclusion

Mécanismes existants : `Pipeline::concurrency_key` (409 `deja_en_cours`), verrous par ressource de `DeploymentService`, verrou global `traefik`, verrou
`LOCK_BACKUPS`. Ajouts :

- **Clé d'exclusion par cluster** : `cluster:<nom>` (une opération d'écriture à la fois par cluster ; l'état et l'aperçu restent parallèles via
  `parallel_key`).
- **Familles d'exclusion** : la définition déclare `exclusions: [keycloak]` ; une famille est un nom partagé avec d'autres pipelines. Les pipelines
  d'écriture de clients Keycloak (`keycloak-application`, `-injection`, `-adoption`, `-suppression`, `-lien*`, clé `keycloak`) appartiennent à la famille
  `keycloak` : l'exclusion mutuelle avec le cluster Keycloak est donc automatique, **sans** les modifier au-delà de leur déclaration de famille.
- **Conflits déclarés** : extension minimale du trait `Pipeline` : `fn conflicts_with(&self, params: &Value) -> Vec<String>` (identifiants de pipelines ou
  `famille:<nom>`, vide par défaut). Le répartiteur (`RunService::submit`) refuse en `409 en_conflit` si une tâche en cours est dans la liste de la nouvelle
  **ou** si la nouvelle est dans la liste d'une tâche en cours (lecture des deux sens, pour ne pas modifier les pipelines Traefik et sauvegardes). Le message
  nomme la tâche en cause (lien `/runs/<id>`, ancienneté), comme le 409 des déploiements.
- Conflits **par défaut** de `cluster-redemarrage` : `traefik-*` (le répartiteur peut envoyer du trafic vers un membre en redémarrage) ; et
  `sauvegardes-synchronisation` **seulement** si un groupe optionnel « à impact » est inclus.
- **Autorisées** : `depot-synchronisation`, `crons-synchronisation`, `verification-coherence`, `deploiement*` (sans lien : les ressources de cluster ne sont
  pas dans `ressources.yaml`), toutes les lectures.
- **Interruption manuelle** d'une tâche bloquée : bouton existant de la page d'une exécution ; `Pipeline::on_finished` libère clé et familles.

### 9 bis. Surveillance après une opération réussie

Après un redémarrage **réussi** (jamais après un aperçu ni un échec), le deployer relit l'état du cluster tout de suite, puis
toutes les `surveillance.intervalle_min` minutes (15) pendant `surveillance.duree_min` minutes (120, soit 9 relectures ; `0` désactive). Choix :

- **Lecture seule** : même lecture que « Lire l'état » (Coolify + contrôles typés), donc aussi en mode `lecture` ; aucune écriture, **aucun redémarrage
  automatique** ; en cas d'échec, une alerte sur la page `/clusters/<nom>` et dans l'audit, la décision reste humaine.
- **Pas de conflit avec une écriture** : une relecture est sautée (« opération en cours ») tant qu'une opération tourne sur ce cluster, et une
  nouvelle opération d'écriture arrête la surveillance précédente ; la sienne la remplace à sa réussite.
- **Alerte** : la dernière relecture non sautée a un cluster non complet (membre malade, injoignable, convergence manquante). Elle disparaît à la
  relecture suivante réussie.
- **Audit** (`cluster.surveillance`, acteur `surveillance`) : début, passage en alerte, fin ; pas une entrée par relecture réussie.
- **Page** : section « Surveillance » (état, prochaine relecture, historique des 12 dernières relectures en cartes, causes) ; l'historique (200 au
  plus) est gardé en mémoire et perdu au redémarrage du deployer.

## 10. Quand le cluster est une dépendance du deployer

`dependance_du_deployer: true` (cas de Keycloak : le deployer s'y authentifie et lit son API Admin) active des garde-fous :

1. **Avant le lancement** : tout ce qui exige le cluster (connexion, ré-authentification récente) se fait avant ; la session du deployer est un cookie
   opaque côté serveur et reste valable pendant l'opération tant qu'elle n'expire pas. L'assistant le dit.
2. **Pas de coupure attendue** si le cluster est complet et que le répartiteur ne route pas vers le membre en cours de redémarrage ; sinon quelques
   secondes d'erreurs (**question 6**).
3. **Aucun contournement dans le deployer** : si tous les membres sont hors service et que la session a expiré, personne ne peut se connecter ; la remise en
   service se fait **directement dans Coolify**. La procédure (ordre, ressources) est ajoutée au README de chaque stack concernée ; `DEPLOYER_AUTH_DEV`
   reste réservé au développement local.
4. **Lectures dégradées** : les pages qui lisent le cluster (pour Keycloak : inventaire, plan, dérive) échouent proprement et affichent un bandeau
   « Redémarrage de <cluster> en cours depuis hh:mm ».
5. Un cluster `dependance_du_deployer` ne peut pas se lancer si la session n'a pas été ré-authentifiée récemment, **même si** le seuil de la définition est
   plus lâche (plancher du §4).

## 11. Sécurité

- **Surface Coolify minimale** : le port ne sait que redémarrer, déployer, lire l'état d'une ressource **désignée par une définition valide** ; l'uuid n'est
  jamais saisi par l'utilisateur. Jeton de l'équipe concernée (`COOLIFY_<NOM>_TOKEN`) ; l'action exige l'autorisation `deploy` en plus de `read:sensitive`
  et `write` déjà utilisés (**à vérifier** sur 4.7.13).
- **Aucun secret** dans entrées, traces, rapports, audit : erreurs Coolify réduites par `CoolifyError::summary()` ; tests de non-fuite avec valeurs
  sentinelles.
- **Définitions du dépôt = entrée non fiable** : modifiables par pull request. Parades : schéma strict, ressources vérifiées dans le projet Coolify
  attendu, hôtes de sondes bornés (§7), droits qui ne s'assouplissent pas (§4), **pas d'exécution de commande**.
- **Écriture désactivée par défaut** ; la fonction d'écriture ne prend qu'un `PlanRedemarrage` construit par le domaine à partir d'une définition valide et
  d'un état initial sain (impossible d'appeler Coolify avec un uuid arbitraire).
- **Menaces** (à ajouter à la table de `KEYCLOAK-CLIENTS.md`) :

  | Réf. | Menace | Parade |
  |---|---|---|
  | C1 | Session volée, redémarrages répétés (déni de service d'un cluster) | rôle administrateur, ré-authentification, confirmation par saisie, seuil quotidien avec validation supplémentaire, audit |
  | C2 | Définition modifiée pour viser une autre ressource ou élargir les droits | résolution par `.coolify.yaml`, groupes bornés côté Coolify, pull request de cloud-infra, schéma strict |
  | C3 | Opération concurrente (push Coolify, autre tâche) | file Coolify vérifiée, « Automatic Deploy » contrôlé, conflits et familles, commit comparé entre membres |
  | C4 | Cluster laissé incomplet sans que personne ne le sache | alerte du tableau de bord pour toute tâche `failed`/`interrupted`, carte d'état permanente, bandeau |
  | C5 | Sonde détournée comme SSRF par une définition | GET seul, hôtes bornés, pas de redirection, pas de secret interpolé |

## 12. Architecture (hexagonale, comme l'existant)

| Couche | Ajout | Emplacement (à créer) |
|---|---|---|
| `domain` | `cluster` : définition (`Cluster`, `Membre`, `Ressource`, validation stricte), états (`EtatControle`, `EtatMembre`, `Groupe`), règles pures (ordre, cluster complet, réparation, compatibilité de version, `PlanRedemarrage` et `plan()` qui refuse un cluster incomplet ou une définition invalide), constantes `PIPELINE_CLUSTER_LECTURE`, `PIPELINE_CLUSTER_REDEMARRAGE`. Aucun accès réseau ni disque. | `rust/domain/src/cluster/` |
| `application` | ports `CoolifyCluster` (`redemarrer` = redéployer, `statut_deploiement`, `statut_application`, `deploiements_en_cours`), `Controles` (évalue un contrôle typé), `DepotClusters` (lit les définitions et la liaison stack → uuid) ; `ClusterService` (plan, exécution, reprise) ; pipelines `ClusterReadPipeline` et `ClusterRestartPipeline` ; doublures en mémoire ; extension `conflicts_with` | `rust/application/src/cluster/` |
| `adapters` | `HttpCoolifyCluster` (réutilise le client de `HttpCoolifyDeployer`, ajoute le redéploiement `deploy` avec `force=true`) ; `HttpControles` (reqwest, GET, délais courts, sans redirection) ; lecture du dépôt par le lecteur existant (`keycloak_fs.rs`) ; audit chaîné | `rust/adapters/src/` |
| `web` | `GET /api/clusters`, `GET /api/clusters/{nom}` ; admission des deux pipelines (droits, mode, ré-authentification, confirmation, seuils) ; pages React (§13) | `rust/web/src/`, `web/` |

Le service reçoit `Clock` et les ports ; **aucune attente n'utilise le temps réel** (horloge injectée, `tokio::time::pause` dans les tests). Le nom de la
pipeline n'étant plus préfixé `keycloak-`, l'admission applique la règle « **toute pipeline `cluster-*` exige l'administrateur par défaut** »
(refus par défaut), `cluster-lecture` étant explicitement ouverte aux lecteurs.

## 13. Interface

Principes déjà fixés : pas de tableaux (cartes), assistants **en pleine page, jamais en modale**, fil d'Ariane uniquement dans le hero de chaque page,
icônes des ressources, `PageHero`, classes `ui-*`, thème sombre.

- **Page « Clusters »** (`/clusters`, section de la navbar) : **une carte par cluster** (nom, état global complet/dégradé/en opération, taille du groupe,
  dernière opération et son résultat avec lien, bandeau d'opération en cours).
- **Page d'un cluster** (`/clusters/<nom>`, fil d'Ariane Accueil > Clusters > <titre>) : carte du cluster (convergence, versions, commits déployés, liens
  Coolify), **une carte par membre** (icône de ressource, état de chaque contrôle, liens Coolify), bouton « Redémarrer » désactivé avec
  explication (mode `lecture`, cluster incomplet → « Réparer le membre <x> », conflit en cours). Pour Keycloak, la page est aussi accessible depuis la
  section Keycloak de la navbar.
- **Assistant** (`/clusters/<nom>/redemarrage`, pleine page) : 1. *Choix* (membres) ; 2. *Groupes optionnels* (étape pleine page, seulement si la définition en déclare : une carte par groupe avec ses ressources et son
  avertissement d'impact, tout exclu par défaut) ; 3. *Vérifications préalables* (aperçu en cartes vert/orange/rouge) ; 4. *Récapitulatif* (groupes inclus, ordre, durée estimée, impact attendu, second écran de validation
  supplémentaire si requis) ; 5. *Confirmation* (mot à retaper, « Se reconnecter » si la session n'est plus récente). Le lancement ouvre la page de la tâche.
- **Page de la tâche** : onglets existants **Synthèse** (carte par membre et par phase), **Flow** (React Flow : membres dans l'ordre, état en direct) et
  **Logs** ; bouton « Reprendre » sur une tâche `failed`/`interrupted`.
- **Tableau de bord** : carte « Clusters » (un état par cluster) et alerte C4.
- **Audit** : filtre « cluster » dans l'écran d'audit (administrateur seulement).
- Tout est piloté par la définition : un nouveau cluster apparaît sans nouvel écran.

## 14. Audit et journalisation

- **Journal chaîné append-only** (celui de `kc_audit`, rétention 2 ans, lecture par l'administrateur) généralisé : migration SQLite 14 qui ajoute
  `domaine` (`keycloak-client` pour l'existant, `cluster`), `ip` et `run_id` (nullables pour les anciennes lignes ; `ip` et `run_id` sont aussi le
  prérequis déjà noté dans `KEYCLOAK-CLIENTS.md`). Correspondance : `action` = `cluster.demarrage` / `cluster.membre` / `cluster.fin` ; `realm` = nom du
  cluster ; `client_id` = membre ou ressource ; `diff_redige` = « version 26.8.4 → 26.8.4, commit a1b2c3 → d4e5f6, groupe 2 → 2 » (aucun secret) ;
  `resultat` ; `plan` = identifiant de la tâche. (Option plus propre : renommer la table `audit` ; **question 14**.)
- Une ligne par **intention** (début), une par **membre** (tentative puis résultat), une de fin ; reprise liée par `reprise_de`.
- **Traces d'exécution** (90 jours) : début et fin de chaque phase, une trace par contrôle **raté** (cause), trace `debug` de chaque tour d'attente, une
  trace d'avancement toutes les 30 s pendant les longues attentes (« membre B : attente de running:healthy, 90 s / 600 s »).
- **Pas de notification externe** (cohérent avec l'indicateur de dérive) : l'échec se voit dans l'interface.

## 15. Tests

Tout s'écrit sur doublures d'abord ; rien n'est vérifié contre le vrai Coolify ni les vrais membres avant le mode `ecriture`.

- **Domaine** : validation de la définition (champs inconnus, membre sans ressource, `ordre` incomplet ou avec un membre inconnu, `max_indisponibles` hors
  bornes, URL de sonde hors plage, durcissement/assouplissement des droits) ; `plan()` (cluster incomplet refusé, réparation, groupes optionnels à la
  fin du membre, compatibilité de version) ; définitions **de deux clusters différents** (Keycloak et un faux cluster à trois membres) validées par la même
  suite, pour **prouver la généricité**.
- **Application** (`FakeCoolifyCluster` scriptée, `FakeControles` à scénarios horodatés, horloge simulée) : déroulement nominal dans les deux modes, avec et
  sans groupe optionnel, avec **2 et 3 membres** ; **invariant : jamais plus de `max_indisponibles` membres non sains à un instant** (intervalles enregistrés,
  test de propriété sur latences aléatoires) ; échecs à chaque phase (redéploiement refusé, déploiement `failed`, jamais sain, contrôle qui oscille, groupe qui ne
  converge pas, sonde injoignable distinguée de membre malade) ; une relance puis arrêt, **membre suivant jamais appelé après un échec** ; délai total ;
  interruption à chaque point puis reprise ; commits différents entre membres ; file Coolify non vide ; « Automatic Deploy » actif ; convergence non mesurée ;
  conflits dans les deux sens (famille `keycloak`, `traefik-*`, `sauvegardes-synchronisation` avec et sans groupe à impact).
- **Adaptateurs** : `HttpCoolifyCluster` et `HttpControles` contre un faux serveur HTTP (méthode des tests `keycloak_http*.rs`) : chemins, méthodes, formes de
  réponse de Coolify 4.7.13 (une fois relevées), délais, redirections non suivies, **non-fuite du jeton**.
- **Web** : admission (lecteur et opérateur refusés pour le redémarrage, administrateur accepté ; lecteur accepté en lecture ; groupe d'une définition non
  reconnu côté Coolify refusé), modes `off`/`lecture`, ré-authentification périmée, confirmation fausse, seuil quotidien, pipelines d'interface **absentes** de l'écoute
  GitHub (seule `cluster-redemarrage-github` y est lançable, liste blanche, mode, confirmation forte), `409 en_conflit`, chaîne d'audit vérifiée après une exécution complète et après un échec.
- **À jouer à la main** : premier redémarrage réel en `ecriture`, limité au membre **secondaire** du cluster Keycloak (`membres: [project]`,
  `redemarrer`, sans groupe optionnel) pendant que l'autre porte le service ; puis un cycle complet. Les tests Playwright ne sont pas relancés par cette spec
  (consigne de l'utilisateur).

## 16. Migration depuis le workflow GitHub Keycloak

Acté le 27/12 : le workflow `deploy-keycloak.yml` de cloud-infra **garde son nom** mais change de contenu (redémarrage du cluster par l'Action
`actions/cluster`, §6.4) ; plus de runner auto-hébergé, plus de secrets Coolify dans le dépôt.

1. Déployer le nouveau deployer (`DEPLOYER_CLUSTER_MODE=ecriture`), puis un aperçu (`workflow_dispatch`, « Aperçu ») et un premier redémarrage réel.
2. Retiré de cloud-infra (fait) : script `coolify-deploy.sh`, label `keycloak` d'`actionlint.yaml`, mentions des README et de `MIGRATION.md`. À retirer par
   l'opérateur : secrets `COOLIFY_KEYCLOAK_*_UUID` et secrets Coolify devenus inutiles du dépôt, runner auto-hébergé `keycloak` (PAT « Administration RW »
   à révoquer).
3. **Conséquence à accepter** : « Automatic Deploy » de Coolify reste désactivé ; un push redémarre le cluster (il ne redéploie pas une image ou un compose
   que Coolify n'aurait pas relu : en cas de doute, redéploiement manuel dans Coolify, hors deployer). Indicateur **« retard de déploiement »** par
   cluster (commit déployé ≠ dernier commit de `main` touchant les dossiers du cluster).

## 17. Questions ouvertes

Recommandation après chaque question ; rien n'est implémenté tant que les réponses 1, 2, 4, 6 et 14 manquent.

1. **Sens de « redémarrer »** : décidé le 27/12 — une seule action, un redémarrage qui redéploie les ressources dans Coolify (précisé le 31/12 : pas un simple reboot).
2. **Ordre des membres** : un seul ordre par cluster dans la définition (Keycloak : `project` d'abord, le secondaire).
3. **Ressources de données (bases) dans la première version** ? *Décidé : groupe optionnel `database` de Keycloak (primaire avec impact écriture, réplique sans), exclu par défaut.*
4. **Joignabilité** : le conteneur du deployer (project) joint-il les membres sur le tailnet (Keycloak : `100.64.0.14` et `100.64.0.12`, ports 8080 et 9000) ?
   Sinon, ACL Headscale à ajouter ; à défaut, seulement Coolify et l'URL publique, **sans** preuve par membre ni convergence. *Ouvrir les ACL.*
5. **Mesure de convergence pour Keycloak** : activer `KC_METRICS_ENABLED=true` dans les `stack.env` et lire la métrique Infinispan de taille de cluster
   (nom **à relever** sur 26.8), ou accepter « readiness + stabilisation » ? *Activer les métriques.*
6. **Répartiteur de charge** (Traefik de data2) : retire-t-il un membre qui ne répond plus ? Sinon, ajouter un `healthCheck` dans sa configuration
   dynamique (gérée par `traefik-synchronisation`) plutôt qu'un « drain » dans la pipeline. Faut-il des types de contrôle supplémentaires (SQL en lecture
   seule pour le retard de réplication) ? *Contrôle de santé dans Traefik ; SQL reporté avec les ressources optionnelles.*
7. **Rôle** : administrateur seul, ou `redemarrer` ouvert à l'opérateur pour les clusters sans impact ? *Administrateur seul.*
8. **Montée de version mineure** (Keycloak) : refuser (procédure manuelle) ou stratégie `arret_complet` (coupure assumée) ? *Refuser, ajouter après.*
9. **Retour arrière après un redéploiement manuel** : variable de version d'image (type `TAG_VERSION`) dans les `stack.env` pour réutiliser
   `deploiement-retour-arriere`, ou « annuler le commit puis relancer » ? *Variable de version.*
10. **Suppression du déploiement par push** (§16.4) et indicateur « retard de déploiement » : confirmé ? *Oui.*
11. **Délais par défaut** (stabilisation 30 s, santé 600 s, total 60 min ; `start_period` Keycloak 180 s) : à ajuster ?
12. **Ping de supervision** (Healthchecks.io) en fin de tâche ? *Aucune sortie externe en première version.*
13. **Sessions Keycloak** : confirmer `persistent-user-sessions` actif (défaut en 26) pour que le redémarrage ne déconnecte personne (**à vérifier**).
14. **Audit** : généraliser `kc_audit` par une colonne `domaine` (proposé) ou renommer la table en `audit` ? *Colonne `domaine`, renommage plus tard.*
15. **Un cluster à la fois, ou plusieurs ?** Deux clusters différents peuvent-ils être redémarrés en même temps (clé par cluster, donc oui) ? *Oui, sauf
    famille d'exclusion commune.*

## 18. Plan d'implémentation proposé

| Étape | Contenu | Prérequis |
|---|---|---|
| 0 | Migration SQLite 14 ; `conflicts_with` et familles dans le trait et le répartiteur ; schéma, validateur et sous-commande `valider-clusters` ; définition Keycloak | réponses 1, 2, 4, 14 |
| 1 | Pages « Clusters » et d'un cluster, pipeline `cluster-lecture` (doublures puis vraies sondes), bandeau et carte du tableau de bord | ACL (4), métriques (5) |
| 2 | `cluster-redemarrage` sur doublures complètes, tous les tests du §15 sauf l'essai réel, dont la suite à **deux clusters** | étape 0 |
| 3 | Assistant en pleine page, page de la tâche (cartes, Flow), audit, alertes | étape 2 |
| 4 | Relevé des routes réelles de Coolify 4.7.13, essai en `ecriture` sur le membre secondaire de Keycloak avec l'utilisateur | étapes 1 à 3, réponse 6 |
| 5 | Retrait du workflow, du runner et des secrets (§16) | deux exécutions réelles réussies |

## Annexe A. Définition du cluster Keycloak

D'après les stacks `src/data2/keycloak` et `src/project/keycloak` (README lus le 26/12) : deux ressources Coolify par membre (`database` : tailscale +
PostgreSQL ; `keycloak` : tailscale + Keycloak 26.8.x), primaire PostgreSQL sur data2, réplique et PgDog sur project, cache Infinispan en pile `jdbc-ping`
par défaut, readiness sur le port de gestion 9000 (`/health/ready`), domaine public `auth.silvain.eu`. Adresses tailnet de la note du 26/12 (data2
`100.64.0.14`, project `100.64.0.12`, HTTP) ; **joignabilité depuis le deployer à vérifier** (question 4).

```yaml
version: 1
cluster: keycloak
titre: Keycloak (auth.silvain.eu)
strategie: glissante
max_indisponibles: 1
droits: { lancer: [deployer-keycloak-admin], lire: [deployer-viewers] }
dependance_du_deployer: true
exclusions: [keycloak]
membres:
  data2:
    titre: data2
    ressources:
      - { stack: data2/keycloak/keycloak, role: service }
      # base PostgreSQL : groupe optionnel (§6.3), jamais touchée par défaut ; la primaire coupe les écritures
      - { stack: data2/keycloak/database, role: donnees, groupe: database, impact: ecriture }
    controles:
      - { type: coolify_sante }
      - { type: http, url: "http://100.64.0.14:9000/health/ready", statut: 200 }
      - { type: http, url: "http://100.64.0.14:8080/realms/master/.well-known/openid-configuration", statut: 200 }
  project:
    titre: project
    ressources:
      - { stack: project/keycloak/keycloak, role: service }
      # réplique PostgreSQL : sans impact déclaré
      - { stack: project/keycloak/database, role: donnees, groupe: database }
    controles:
      - { type: coolify_sante }
      - { type: http, url: "http://100.64.0.12:9000/health/ready", statut: 200 }
      - { type: http, url: "http://100.64.0.12:8080/realms/master/.well-known/openid-configuration", statut: 200 }
ordre: [project, data2]           # secondaire d'abord : le principal reste intact si le premier échoue
groupe:
  controle: { type: metrique, nom: "<métrique Infinispan de taille de cluster, à relever>", valeur: taille_groupe }
delais: { coolify: 600, sante: 600, convergence: 300, stabilisation: 30, total: 3600 }
seuils: { operations_par_jour: 3 }
compatibilite: { type: version, source: "/admin/serverinfo", regle: meme_mineure }
```

Particularités propres à Keycloak, déjà couvertes par le mécanisme générique : dépendance circulaire (§10) ; exclusion avec les écritures de clients (famille
`keycloak`, §9) ; ordre secondaire d'abord (§17, question 2) ; et, pour la remise en service manuelle, les
ressources dans l'ordre `data2/keycloak/database`, `data2/keycloak/keycloak`, `project/keycloak/database`, `project/keycloak/keycloak`.
