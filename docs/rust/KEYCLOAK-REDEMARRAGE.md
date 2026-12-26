# Redémarrage du cluster Keycloak par le deployer : spécification

> **Statut : spécification, aucun code.** Écrite le 26/12/2026. Document de conception à valider avant toute implémentation ; les points marqués
> **à vérifier** n'ont pas été constatés (ni dans le code du deployer, ni sur les serveurs). Les décisions déjà prises par l'utilisateur sont
> reprises de `KEYCLOAK-CLIENTS.md` et `KEYCLOAK-ACCES.md` (même modèle de droits, d'audit et de mode d'écriture).

## 1. Objet et périmètre

Le cluster Keycloak (`auth.silvain.eu`) tourne sur **deux nœuds**, un par serveur, chacun en **deux ressources Coolify** :

| Nœud | Ressource | Contenu | Dossier cloud-infra |
|---|---|---|---|
| data2 | `database` | `tailscale-database`, PostgreSQL **primaire** | `src/data2/keycloak/database` |
| data2 | `keycloak` | `tailscale-keycloak`, `keycloak` (26.8.x) | `src/data2/keycloak/keycloak` |
| project | `database` | `tailscale-database`, **réplique** PostgreSQL, PgDog | `src/project/keycloak/database` |
| project | `keycloak` | `tailscale-keycloak`, `keycloak` | `src/project/keycloak/keycloak` |

Jusqu'ici, le déploiement séquencé de ces quatre ressources est le workflow GitHub `deploy-keycloak.yml` (runner auto-hébergé dédié
`[self-hosted, keycloak]`, déclenché à la main ou par un push sur `main`, script `scripts/coolify-deploy.sh`, ordre data2/database → data2/keycloak →
project/database → project/keycloak, attente de `running:healthy` entre chaque étape).

**Cette spécification remplace ce workflow par une tâche du deployer** : une nouvelle pipeline, lançable **depuis l'interface seulement**, visible
comme toute exécution (traces, étapes, onglet Flow, historique SQLite), protégée par les droits Keycloak du deployer, auditée.

**Dans le périmètre** : redémarrer ou redéployer les nœuds Keycloak l'un après l'autre sans interrompre le service, vérifier la santé et la
formation du cluster avant, entre et après, s'arrêter proprement au premier problème, permettre la reprise, journaliser.

**Hors périmètre** (voir §17 pour ce qui reste à trancher) : mise à jour de version mineure de Keycloak avec arrêt complet du cluster, bascule de
la primaire PostgreSQL, drain du répartiteur de charge, gestion des clients Keycloak (déjà couverte par `KEYCLOAK-CLIENTS.md`).

## 2. Décisions de principe

1. **Une pipeline d'écriture + une pipeline de lecture**, comme les pipelines `keycloak-*` existantes (`PIPELINE_LECTURE`, `PIPELINE_PLAN`, `PIPELINE_APPLICATION`) :
   - `keycloak-cluster-lecture` : état du cluster (lecture seule, ouverte au rôle lecteur, parallélisable) ;
   - `keycloak-cluster-redemarrage` : l'opération.
   Les constantes vont dans `deployer_domain::keycloak`, avec les autres identifiants de pipelines.
2. **Interface seulement** (`Audience::Interface`, valeur par défaut du trait `Pipeline`) : le routeur exposé à GitHub (8081) ne la connaît pas, comme
   pour toutes les pipelines Keycloak. Aucune action GitHub, aucun déclenchement par push.
3. **Un nom en `keycloak-*` hérite du refus par défaut** : l'admission refuse une pipeline `keycloak-*` à quiconque n'est pas administrateur Keycloak
   tant qu'elle n'est pas explicitement ouverte à un rôle plus bas. `keycloak-cluster-lecture` est ouverte aux lecteurs (`open_to_viewers`), l'autre non.
4. **Une seule opération Keycloak d'écriture à la fois** : même clé d'exclusion `keycloak` que les pipelines d'écriture de clients (§9).
5. **Jamais deux nœuds hors service en même temps** : c'est l'invariant central, testé (§15), qui prime sur la rapidité.
6. **Pas de retour arrière automatique** : l'arrêt au premier échec laisse l'autre nœud intact ; la remise en état est une décision de l'opérateur (§8).
7. **L'opération n'a pas de dépendance cachée sur Keycloak une fois lancée** : le deployer s'authentifie lui-même via Keycloak (§10) ; tout ce qui exige
   Keycloak (connexion, ré-authentification) a lieu **avant** le lancement.

## 3. Ce que « redémarrer » veut dire : deux modes

Le mot est ambigu ; la tâche porte une entrée `mode` :

| Mode | Action Coolify | Usage |
|---|---|---|
| `redemarrer` (défaut) | redémarrage des conteneurs de la ressource (API Coolify `restart`), **sans** reconstruction ni nouveau commit | recharger un truststore, un provider, une variable d'environnement, sortir d'un état dégradé |
| `redeployer` | déploiement de la ressource (`POST /api/v1/deploy?uuid=…`, comme `scripts/coolify-deploy.sh`) : récupère le dernier commit de `main`, recrée les conteneurs | appliquer un changement du dépôt (`commun/keycloak/**`, compose, `stack.env`) |

Le déroulement (§6 à §8) est identique ; seuls l'appel à Coolify, l'ordre des nœuds et quelques contrôles changent. La route `restart` de Coolify 4.7.13
(méthode, forme de la réponse, suivi par un `deployment_uuid` ou non) est **à vérifier** : le port (§12) la cache derrière une seule méthode.

## 4. Déclenchement, droits et ré-authentification

- **Réseau** : l'interface n'est joignable que par le VPN Headscale (`deploy.project.silvain.eu`, domaine `private-app`), puis OIDC Keycloak. Aucune écoute
  GitHub n'enregistre cette pipeline.
- **Rôle requis** : **administrateur Keycloak** (groupe `deployer-keycloak-admin`, `DEPLOYER_KEYCLOAK_ADMIN_GROUPS`) pour lancer le redémarrage. Le lecteur
  (`deployer-viewers`) voit l'état du cluster, pas l'audit détaillé. (Autoriser l'opérateur Keycloak pour le seul mode `redemarrer` est une question : §17.)
- **Mode d'écriture dédié** : `DEPLOYER_KEYCLOAK_CLUSTER_MODE=off|lecture|ecriture`, **défaut `lecture`**, réglé dans Coolify et jamais dans le dépôt. En
  `lecture`, la page et la pipeline de lecture fonctionnent, le redémarrage est refusé avec une explication (`403 mode_lecture`). Variable distincte de
  `DEPLOYER_KEYCLOAK_MODE` (qui garde les clients) : on peut écrire des clients sans pouvoir redémarrer, et inversement.
- **Ré-authentification récente** : l'admission exige une session de moins de `DEPLOYER_KEYCLOAK_REAUTH_MINUTES` (10 par défaut) ; sinon
  `403 validation_supplementaire_requise` et le bouton « Se reconnecter » (`/auth/login?reauth=1`, qui force `prompt=login&max_age=0`). Mécanisme existant
  réutilisé tel quel. La ré-authentification passe par Keycloak : **elle se fait avant le lancement**, pendant que le cluster est sain (§10).
- **Confirmation par saisie** : l'assistant demande de taper le mot `redemarrer` ou `redeployer` (selon le mode) ; le serveur revérifie la valeur
  (entrée `confirmation`), comme la suppression de client qui demande le `client_id`.
- **En-tête anti-CSRF** `X-Requested-With: deployer` et cookie `HttpOnly`/`SameSite`, comme les autres actions.
- **Validation supplémentaire** (jamais un plafond bloquant) : au-delà de **3 redémarrages en 24 h**, ou dès que `bases: true`, l'assistant ajoute un second
  écran récapitulatif et le serveur exige `confirmation_forte` (`403 validation_supplementaire_requise` sinon). Seuils réglables dans le fichier central, qui
  ne peuvent qu'ajouter des validations.
- **Une personne suffit** (décision du 26/12) : pas de double validation.

## 5. Entrées de la pipeline

| Entrée | Type | Obligatoire | Sens |
|---|---|---|---|
| `mode` | string | non (`redemarrer`) | `redemarrer` ou `redeployer` (§3) |
| `noeuds` | array de string | non (tous) | identifiants de nœuds du cluster (`data2`, `project`) ; sert à réparer un seul nœud (§7.3) |
| `bases` | boolean | non (`false`) | inclut les ressources `database` : voir §6.4, coupure d'écriture possible |
| `reprise_de` | string | non | identifiant d'une tâche `interrupted` ou `failed` dont on saute les nœuds déjà terminés (§8.3) |
| `confirmation` | string | oui | mot à retaper |
| `confirmation_forte` | boolean | non | exigée au-delà des seuils |
| `apercu` | boolean | non | vrai : calcule le plan (ordre, durées estimées, contrôles préalables) sans rien écrire dans Coolify |

Entrées inconnues refusées (422), valeurs validées avant la ligne SQLite (`Pipeline::validate`), jamais de secret dans `params`.

## 6. Topologie et déroulement

### 6.1 Où est décrit le cluster

Un fichier du dépôt cloud-infra, `src/project/deployer/config/keycloak-cluster.yaml` (version 1, champs inconnus refusés), à côté du `keycloak.yaml`
central : le dépôt reste la source de vérité de la topologie, jamais l'interface. Il désigne les ressources **par stack**, résolues en uuid Coolify par les
liaisons `.coolify.yaml` existantes (aucun uuid dans le fichier) :

```yaml
version: 1
cluster: keycloak
noeuds:
  data2:
    keycloak: data2/keycloak/keycloak       # stack du catalogue (src/data2/keycloak/keycloak)
    base:     data2/keycloak/database       # primaire
    sondes:
      sante:   http://100.64.0.14:9000/health/ready
      realm:   http://100.64.0.14:8080/realms/master/.well-known/openid-configuration
  project:
    keycloak: project/keycloak/keycloak
    base:     project/keycloak/database     # réplique + PgDog
    sondes:
      sante:   http://100.64.0.12:9000/health/ready
      realm:   http://100.64.0.12:8080/realms/master/.well-known/openid-configuration
ordre:
  redemarrer: [project, data2]    # secondaire d'abord : le principal reste intact si le premier échoue
  redeployer: [data2, project]    # ordre historique du workflow (principal d'abord)
delais:                           # secondes ; valeurs par défaut ci-dessous
  coolify: 600                    # fin du redémarrage / déploiement côté Coolify
  sante: 600                      # running:healthy puis readiness du nœud (start_period Keycloak : 180 s)
  quorum: 300                     # taille du cluster d'attente
  stabilisation: 30               # pause après le retour à la normale d'un nœud, avant de toucher l'autre
  total: 3600                     # plafond de la tâche
seuils:
  redemarrages_par_jour: 3
```

Les adresses tailnet viennent de la note du 26/12 (data2 `100.64.0.14`, project `100.64.0.12`, HTTP) ; **le deployer (nœud `project`) doit pouvoir les
joindre, y compris le port de gestion 9000** : ACL Headscale et routage du conteneur du deployer **à vérifier** (§17, question 4). Le fichier est validé
par une sous-commande `valider-cluster-keycloak` et par `lint.yml`, comme `ressources.yaml`.

### 6.2 Étapes de la pipeline

Les étapes sont tracées comme celles de `deploiement` (`RunContext::step_with`, éléments de type `nœud Keycloak`, `ressource Coolify`), pour que l'onglet
Flow les dessine. Une seule pipeline, des étapes détaillées :

1. **Prise de position** : lecture du fichier de topologie ; résolution des ressources en uuid (liaisons `.coolify.yaml`) ; plan d'exécution (ordre, nœuds,
   ressources). Échec si une ressource n'est pas liée (`aucune liaison Coolify pour data2/keycloak/keycloak`).
2. **Exclusions** : refus s'il existe une tâche en cours en conflit (§9) ou un déploiement Coolify en cours sur une des ressources (lecture de la file de
   déploiements de Coolify). Le verrou de la tâche est posé par le répartiteur (clé `keycloak`).
3. **État initial** (lecture seule, sert aussi de pièce au rapport) : pour chaque ressource, statut Coolify (`running:healthy` attendu) et commit déployé ;
   pour chaque nœud, readiness HTTP, version de Keycloak (`/admin/serverinfo` via le client d'accès existant, sinon l'image du compose du dépôt), taille du
   cluster d'après chaque nœud. Les valeurs sont gardées dans le rapport pour la comparaison finale.
4. **Contrôles préalables bloquants** :
   - tous les nœuds visés sont sains et le cluster est **complet** (taille 2 vue par chaque nœud) ; sinon refus, sauf réparation d'un nœud défaillant (§7.3) ;
   - mode `redeployer` : le clone du dépôt est synchronisé avec `origin/main` (tâche `depot-synchronisation` lue en lecture seule) et le **commit visé**
     est consigné ; si la version d'image de Keycloak change de **version mineure** entre l'image en marche et le compose du dépôt, la tâche **refuse** le
     déploiement progressif (§7.4) ;
   - la file Coolify est vide pour ces ressources ; le « Automatic Deploy » de Coolify est désactivé sur les quatre ressources (sinon un push redéploie en
     parallèle ; champ de l'API **à vérifier**) ;
   - avec `bases: true` : la dernière sauvegarde Databasus de la base Keycloak date de moins de 24 h (lecture du port de sauvegardes, **à confirmer**).
5. **Par nœud, dans l'ordre** (une étape par sous-phase, le suivant ne commence qu'après la fin du précédent) :
   1. *Redémarrage de `<nœud>` / `keycloak`* : appel Coolify (restart ou deploy), suivi du déploiement jusqu'à `finished` (délai `coolify`).
   2. *Santé Coolify* : `running:healthy` (délai `sante`) ; les états `running:starting`/`unknown` sont tolérés pendant `DEPLOY_SANTE_GRACE` (30 s), comme
      pour `deploiement`.
   3. *Readiness du nœud* : la sonde `sante` répond `UP` sur le port de gestion (`/health/ready`).
   4. *Quorum du cache* : les **deux** nœuds voient un cluster de taille 2 (§7.2).
   5. *Vérification fonctionnelle* : la sonde `realm` répond 200 avec un JSON valide (le nœud sert bien le realm maître : ce contrôle prouve la connexion à la
      base, que la readiness seule ne garantit pas toujours).
   6. *Stabilisation* : pause `stabilisation`, puis relecture de la santé des deux nœuds ; un nœud qui retombe arrête la tâche.
6. **Bases** (seulement si `bases: true`) : voir §6.4.
7. **Vérification finale** : les deux nœuds sont sains, le quorum est complet, l'URL publique `https://auth.silvain.eu/realms/master/.well-known/openid-configuration`
   répond, la lecture Keycloak (`keycloak-lecture`, en interne) compte les mêmes realms qu'au départ. En `redeployer`, les deux nœuds ont déployé **le même
   commit** (sinon avertissement fort : un push est survenu pendant l'opération).
8. **Rapport** : résumé (durée par nœud, commit avant/après, version avant/après, taille de cluster), constats, résultat structuré
   `{mode, noeuds:[{id, avant, apres, duree_s}], commit, cluster:{taille, version}}`.

### 6.3 Pourquoi cet ordre

- `redemarrer` : **project d'abord**. Le nœud `project` est le secondaire ; si son redémarrage échoue, le principal (data2, qui porte la base primaire et le
  Traefik de data2) n'a pas bougé. Le service reste porté par data2.
- `redeployer` : **data2 d'abord**, comme le workflow actuel, parce qu'une évolution de configuration doit toucher le principal avant le secondaire. À
  confirmer : la symétrie (secondaire d'abord) est défendable aussi (§17, question 2).

### 6.4 Les bases

Les ressources `database` ne sont **pas** redémarrées par défaut (comme `sauter_bases` à vrai dans le workflow actuel). Avec `bases: true` :

- Redémarrer la **primaire** (data2/database) coupe les **écritures** de tout le cluster (les deux Keycloak se reconnectent seuls, `restart: always`) ; la
  lecture des sessions et des jetons déjà émis continue. C'est une coupure partielle, annoncée par l'assistant, exigeant la validation supplémentaire (§4).
- Ordre en `redemarrer` avec bases : `project/database` (réplique + PgDog) → `project/keycloak` → `data2/database` → `data2/keycloak`. La réplique d'abord :
  sans effet pour l'écriture ; la primaire en dernier, quand le secondaire est déjà revenu.
- Contrôles supplémentaires : retard de réplication nul avant de toucher la primaire (sonde SQL en lecture seule : **à vérifier** qu'elle est possible
  depuis le deployer, §17 question 6), tâche `sauvegardes-synchronisation` en conflit (§9).

## 7. Santé, readiness et quorum

### 7.1 Critères de santé d'un nœud

Un nœud est **sain** lorsque les quatre conditions sont vraies **ensemble** : ressource Coolify `running:healthy` ; readiness `UP` ; sonde `realm` 200 ;
taille de cluster vue égale à celle attendue. Le résultat de chaque sonde est une valeur de domaine (`EtatSonde::{Ok, Ko(cause), Inconnu}`), jamais une
chaîne ; `Inconnu` (sonde injoignable) est traité comme `Ko` pour avancer, mais le rapport distingue « le nœud est malade » de « le deployer ne peut pas
le joindre » (cause différente, remède différent).

### 7.2 Quorum du cache

Keycloak 26 utilise Infinispan (pile `jdbc-ping` par défaut ; `stack.env` ne charge pas `cache-ispn-jdbc-ping.xml`). « Quorum » signifie ici : **chaque nœud
voit l'autre** (taille de cluster 2), c'est-à-dire que les caches distribués ont fini leur rééquilibrage. Avec deux nœuds il n'y a pas de quorum au sens
d'une majorité ; la règle retenue est « 2 sur 2 attendu avant de toucher l'autre nœud ». Mesure proposée : métrique Infinispan de la taille de cluster sur
`:9000/metrics` (nécessite `KC_METRICS_ENABLED=true` dans les deux `stack.env`, et **le nom exact de la métrique est à vérifier** sur 26.8) ; repli : lire
la trace de membres JGroups dans les journaux Docker, qui n'est pas accessible au deployer. **Si aucune mesure fiable n'existe, la spec dégrade** : le contrôle
devient « readiness UP + pause de stabilisation », et le rapport l'écrit en avertissement (« quorum non mesuré »). C'est la question 5 du §17.

### 7.3 Réparer un nœud défaillant

Si un nœud est hors service au départ (cluster incomplet), la tâche n'est pas lancée sur l'ensemble : l'opérateur peut la lancer avec `noeuds: [<nœud en
panne>]`. Les contrôles bloquants du §6.2.4 sont alors **limités** : l'autre nœud doit être sain (c'est lui qui porte le service) ; la taille de cluster
attendue à la fin est 2. On ne redémarre **jamais** le seul nœud sain pour en réparer un autre.

### 7.4 Montée de version de Keycloak

Keycloak ne garantit pas un fonctionnement en cluster entre deux versions mineures différentes (mises à jour progressives réservées aux correctifs ;
**à vérifier** pour 26.8 : fonction « rolling updates » et son périmètre). En `redeployer`, si l'étape 4 détecte un écart de version mineure (image du
compose du dépôt contre version lue sur le nœud en marche), la tâche **refuse** avec un message qui renvoie vers la procédure manuelle d'arrêt complet
(§17, question 8). Les correctifs (même mineure) passent.

## 8. Échec, arrêt, reprise

### 8.1 Règles d'arrêt

- Le **premier** échec d'une étape bloquante arrête la tâche : statut `failed`, constat d'erreur, **aucun nœud suivant n'est touché**.
- Une seule **relance automatique** est autorisée, et seulement pour un nœud qui n'est pas revenu sain dans les délais : un second appel Coolify
  (`restart`) sur la **même** ressource, tracé comme étape « Nouvelle tentative ». Pas de relance en boucle. Le délai global (`total`) est un arrêt dur.
- À l'arrêt, le rapport dit en clair l'état du cluster : « data2 sain (non touché), project en échec depuis 10:42 ; le service est porté par data2 »,
  avec le lien vers le déploiement Coolify et, dans l'interface, le bouton « Reprendre ».
- **Aucun retour arrière automatique.** En `redemarrer` il n'y a rien à annuler. En `redeployer`, l'autre nœud (non touché) sert encore l'ancienne version ;
  revenir à l'ancienne version, c'est annuler le commit dans cloud-infra puis relancer la tâche (le déploiement de Keycloak n'a pas de variable
  `TAG_VERSION` à restaurer comme `deploiement-retour-arriere`, **question 9 du §17**).

### 8.2 Interruption par le deployer lui-même

Si le service du deployer redémarre pendant la tâche, la règle générale s'applique : la tâche passe à `interrupted` au démarrage (sans point de reprise, car
le deployer ne redéploie pas sa propre ressource ici). Coolify continue de son côté l'opération déjà demandée. Une carte « Alertes à traiter » du tableau de
bord signale l'interruption (mécanisme existant des 24 dernières heures) avec le texte : « le cluster Keycloak peut être dans un état intermédiaire ».

### 8.3 Reprise

La reprise est **idempotente** : l'entrée `reprise_de` désigne une tâche `interrupted` ou `failed` ; la nouvelle tâche relit son rapport (`steps`), saute
les nœuds dont la sous-phase « Vérification fonctionnelle » est terminée en succès, **rejoue les contrôles préalables** sur l'état réel (jamais sur l'état
mémorisé) et continue au premier nœud non terminé. Une reprise est une nouvelle tâche, distincte, liée à la première (`reprise_de` dans ses entrées et
dans son audit). Elle exige les mêmes droits et la même ré-authentification que la tâche d'origine.

## 9. Verrous et exclusion avec les autres tâches

Mécanismes existants : la clé d'exclusion de `Pipeline::concurrency_key` (409 `deja_en_cours`), les verrous par ressource de `DeploymentService`, le
verrou global `traefik` à bail, le verrou inter-processus `LOCK_BACKUPS`. La nouvelle tâche les réutilise et ajoute **un seul** concept : la déclaration de
conflits entre pipelines.

| Autre tâche | Relation | Mécanisme |
|---|---|---|
| `keycloak-application`, `keycloak-injection`, `keycloak-adoption`, `keycloak-suppression`, `keycloak-lien*` | **exclusion mutuelle** | même `concurrency_key` `"keycloak"` : 409 dans les deux sens |
| `keycloak-lecture`, `keycloak-plan`, `keycloak-cluster-lecture` | parallèles autorisées | clés uniques (`parallel_key`) ; leurs échecs pendant l'opération sont attendus (la page l'affiche) |
| `deploiement`, `deploiement-retour-arriere`, `deblocage-ressource` | sans lien | les ressources Keycloak ne sont pas dans `ressources.yaml` ; si elles y entraient un jour, elles passeraient par le verrou de ressource |
| `traefik-synchronisation`, `traefik-proxy`, `traefik-restauration` | **conflit** | le Traefik de data2 répartit la charge vers les deux nœuds : modifier sa configuration pendant un redémarrage peut retirer le seul nœud sain |
| `sauvegardes-synchronisation` | conflit **seulement avec `bases: true`** | reconfigure Databasus/Zerobyte sur les bases Keycloak |
| `depot-synchronisation`, `crons-synchronisation`, `verification-coherence` | autorisées | lecture ou sans effet sur Keycloak |

**Extension minimale du trait `Pipeline`** : `fn conflicts_with(&self, params: &Value) -> Vec<String>` (identifiants de pipelines, vide par défaut). Le
répartiteur (`RunService::submit`) refuse en `409 en_conflit` si une tâche en cours est dans la liste de la nouvelle **ou** si la nouvelle est dans la
liste d'une tâche en cours (symétrie : il faut que `traefik-*` déclare aussi le conflit, ou que le répartiteur lise les deux sens ; la seconde option évite de
modifier les pipelines Traefik). Le message nomme la tâche en cause (lien `/runs/<id>`) et son ancienneté, comme le 409 des déploiements.

Le « débloquer » manuel (`deblocage-ressource`) n'est pas étendu : une tâche d'exclusion bloquée se règle par l'interruption de la tâche (bouton existant
de la page d'une exécution), qui libère la clé `keycloak` (`Pipeline::on_finished`).

## 10. Le deployer dépend de Keycloak

Le deployer s'authentifie par Keycloak (OIDC code + PKCE ; groupes dans l'ID token) et lit l'API Admin via `deployer-acces`. Redémarrer Keycloak touche donc
l'outil qui le pilote. Conséquences et règles :

1. **Session et ré-authentification avant** : tout ce qui exige Keycloak (connexion, ré-authentification récente) a lieu avant le lancement. La session du
   deployer est un cookie opaque côté serveur : elle continue de fonctionner pendant le redémarrage tant qu'elle n'expire pas.
2. **Nœud par nœud, le service n'est pas coupé** : tant qu'un nœud est sain et que le répartiteur n'envoie pas de trafic au nœud en cours de redémarrage,
   les connexions réussissent. Si le répartiteur de data2 n'a pas de contrôle de santé, des requêtes peuvent échouer (502) pendant quelques secondes sur
   les applications qui s'authentifient par Keycloak, dont le deployer lui-même : **question 6 du §17** (contrôle de santé du Traefik de data2 ou drain).
3. **Aucun contournement dans le deployer** : si le cluster est entièrement hors service et que la session a expiré, **personne ne peut se connecter au
   deployer** ; la remise en service se fait **directement dans Coolify** (redémarrer `data2/keycloak/keycloak` et `project/keycloak/keycloak`, base d'abord).
   Cette procédure est ajoutée aux README des deux stacks. Pas de mode « sans authentification » (`DEPLOYER_AUTH_DEV` reste réservé au développement local).
4. **Les lectures Keycloak du deployer** (`keycloak-lecture`, plan, dérive) échouent proprement pendant l'opération (realm illisible : constat d'erreur
   existant). La page Keycloak affiche un bandeau « Redémarrage du cluster en cours depuis hh:mm ».

## 11. Sécurité

- **Surface Coolify minimale** : le port ne sait que redémarrer, déployer, lire l'état d'**une ressource désignée par la topologie du dépôt** ; l'uuid n'est
  jamais saisi par l'utilisateur ni lu depuis les entrées. Le jeton Coolify est celui de l'équipe `INFRA` déjà configuré (`COOLIFY_INFRA_*`) ; l'action
  `restart`/`deploy` exige l'autorisation **`deploy`** du jeton (en plus de `read:sensitive` et `write` déjà utilisés), **à vérifier** sur Coolify 4.7.13.
- **Aucun secret** dans les entrées, traces, rapports, audit : les erreurs Coolify passent par `CoolifyError::summary()` (sans corps ni jeton) ; tests de
  non-fuite avec valeurs sentinelles, comme pour l'écrivain Keycloak.
- **Sondes en lecture seule** : GET uniquement ; l'adaptateur n'a aucune méthode d'écriture vers les nœuds. Les URL de sonde viennent du fichier du dépôt,
  validées (schéma `http(s)`, hôte dans les plages tailnet `100.64.0.0/10` ou liste configurée, pas de redirection suivie) : pas de SSRF par un fichier
  modifié.
- **Écriture désactivée par défaut** (`DEPLOYER_KEYCLOAK_CLUSTER_MODE=lecture`), types dédiés : la fonction d'écriture ne prend qu'un `PlanRedemarrage`
  construit par le domaine à partir d'une topologie valide et d'un état initial sain (impossible d'appeler Coolify avec un uuid arbitraire).
- **Menaces ajoutées à la table de `KEYCLOAK-CLIENTS.md`** :

  | Réf. | Menace | Parade |
  |---|---|---|
  | C1 | Session de l'interface volée, redémarrages répétés (déni de service du SSO) | rôle administrateur, ré-authentification récente, confirmation par saisie, seuil de 3 par jour avec validation supplémentaire, audit |
  | C2 | Fichier de topologie modifié pour viser une autre ressource | résolution par `.coolify.yaml` (stack du catalogue), ressources vérifiées dans le projet Coolify `keycloak`, pull request de cloud-infra |
  | C3 | Opération concurrente (push Coolify, autre tâche) pendant le redémarrage | file Coolify vérifiée, « Automatic Deploy » désactivé contrôlé, conflits de pipelines, `commit` comparé entre nœuds |
  | C4 | Cluster laissé à un seul nœud sans que personne ne le sache | alerte du tableau de bord pour toute tâche cluster `failed`/`interrupted`, bandeau sur la page Keycloak, carte d'état permanente |

## 12. Architecture (hexagonale, comme l'existant)

| Couche | Ajout | Emplacement (nouveau, à créer) |
|---|---|---|
| `domain` | `keycloak::cluster` : topologie (`Noeud`, `Cluster`, validation du fichier, résolution de l'ordre), états (`EtatNoeud`, `EtatSonde`, `Quorum`), règles pures (cluster complet, ordre, refus de montée mineure, `PlanRedemarrage` + `plan()` qui refuse un cluster incomplet), constantes `PIPELINE_CLUSTER_LECTURE` et `PIPELINE_CLUSTER_REDEMARRAGE`. Aucun accès réseau ni disque. | `rust/domain/src/keycloak/cluster.rs` |
| `application` | ports `CoolifyCluster` (`restart(uuid)`, `deployment_status`, `application_status`, `deploiements_en_cours(uuid)`), `SondesCluster` (`readiness`, `realm`, `taille_cluster`, `version`), `DepotCluster` (lecture du fichier de topologie) ; `ClusterService` (plan, exécution étape par étape, reprise) ; pipelines `KeycloakClusterReadPipeline` et `KeycloakClusterRestartPipeline` ; doublures en mémoire (`fake`) ; extension `conflicts_with` du trait `Pipeline` | `rust/application/src/keycloak/cluster/` |
| `adapters` | `HttpCoolifyCluster` (réutilise le client HTTP de `HttpCoolifyDeployer`, ajoute `restart`) ; `HttpSondesCluster` (reqwest, GET, délais courts, sans redirections) ; lecture du fichier par `keycloak_fs.rs` (même lecteur que `keycloak.yaml`) ; audit `kc_audit` | `rust/adapters/src/` |
| `web` | routes `GET /api/keycloak/cluster`, admission des deux pipelines (droits, mode, ré-authentification, confirmation, seuils), indicateur d'état pour le tableau de bord ; pages React (§13) | `rust/web/src/keycloak_api.rs` (ou un module voisin), `web/` |

Le service reçoit `Clock` et les ports ; **aucune attente n'utilise le temps réel directement** (horloge injectée, `tokio::time::pause` dans les tests).

## 13. Interface

Principes déjà fixés : pas de tableaux (cartes), assistants **en pleine page, jamais en modale**, fil d'Ariane uniquement dans le hero de chaque page,
icônes des ressources, composant `PageHero` et classes `ui-*` communes, thème sombre.

- **Page « Cluster »** (`/keycloak/cluster`, hero avec fil d'Ariane Accueil › Keycloak › Cluster, depuis la section repliable Keycloak de la navbar) :
  - une **carte du cluster** (taille attendue/observée, version, commit déployé, dernière opération et son résultat avec lien vers la tâche) ;
  - une **carte par nœud** (data2, project) avec l'icône de la ressource, l'état Coolify, la readiness, la version, les liens Coolify de ses deux ressources ;
  - un bandeau « Redémarrage en cours depuis hh:mm » (avec lien vers la tâche) tant que la pipeline tourne, partagé avec la page Keycloak et le tableau
    de bord ;
  - les boutons « Redémarrer le cluster » et « Redéployer le cluster », désactivés avec explication si le mode est `lecture`, si le cluster est incomplet
    (alors « Réparer le nœud <x> ») ou si un conflit est en cours.
- **Assistant** (`/keycloak/cluster/redemarrage`, pleine page, étapes numérotées) :
  1. *Choix* : mode, nœuds, bases (avec son avertissement de coupure d'écriture) ;
  2. *Vérifications préalables* : résultat de l'aperçu (`apercu: true`) en cartes (une par contrôle, vert/orange/rouge), refus clair en cas de blocage ;
  3. *Récapitulatif* : ordre des nœuds, durée estimée (≈ 5 à 8 min par nœud pour Keycloak seul), impact attendu (« aucune coupure attendue » ou « écritures
     indisponibles quelques minutes »), second écran de validation supplémentaire si requis ;
  4. *Confirmation* : saisie du mot, bouton « Se reconnecter » si la session n'est plus récente ; le lancement ouvre la page de la tâche.
- **Page de la tâche** : les onglets existants **Synthèse** (une carte par nœud et par sous-phase, liens ressources Coolify et déploiements), **Flow** (React
  Flow : nœuds dans l'ordre, état en direct) et **Logs**. Bouton « Reprendre » sur une tâche `failed`/`interrupted`.
- **Tableau de bord** : une carte « Cluster Keycloak » (état courant) et l'alerte du §11 (C4).
- **Audit** : filtre « cluster » dans l'écran d'audit Keycloak existant (administrateur seulement).

## 14. Audit et journalisation

- **Journal d'audit Keycloak chaîné** (`kc_audit`, append-only, rétention 2 ans, lecture par l'administrateur Keycloak) : une ligne par **intention** (début de
  tâche), une par **nœud** (tentative puis résultat, comme `tentative`/`ok`/`echec : …`), une de fin. Correspondance avec `NouvelleEntree` : `action`
  `cluster.demarrage`, `cluster.noeud`, `cluster.fin` ; `realm` = `cluster` ; `client_id` = identifiant du nœud ou de la ressource ; `diff_redige` = « version
  26.8.4 → 26.8.4, commit a1b2c3 → d4e5f6, taille 2 → 2 » (aucun secret) ; `resultat` ; `plan` = identifiant de la tâche.
- **Prérequis commun** déjà noté dans `KEYCLOAK-CLIENTS.md` : journaliser l'**adresse IP** et le **`run_id`** (colonnes ajoutées par une migration SQLite 14,
  nullables pour les anciennes lignes). Cette spec s'appuie dessus.
- **Journal d'exécution** (traces de la tâche, 90 jours) : une trace au début et à la fin de chaque sous-phase, une trace par sonde **ratée** (cause), et une
  trace `debug` de chaque tour d'attente (non affichée par défaut) ; les attentes longues émettent une trace d'avancement toutes les 30 s (« project :
  attente de running:healthy, 90 s / 600 s »). Les éléments d'étape portent `kind`, `key` (nœud), `action`, `status`, `detail`.
- **Pas de notification externe** (cohérent avec l'indicateur de dérive : aucune sortie vers l'extérieur sans demande) ; l'échec se voit dans l'interface.

## 15. Tests

Principe du projet : tout s'écrit sur doublures d'abord ; rien n'est vérifié contre le vrai Coolify ni les vrais nœuds avant le mode `ecriture`.

**Domaine** (tests unitaires purs) : validation de la topologie (champs inconnus, nœud sans ressource, ordre incomplet, URL de sonde hors plage tailnet) ;
`plan()` (cluster incomplet refusé, réparation d'un nœud, bases dans l'ordre voulu, montée mineure refusée, correctif accepté) ; comparaison de versions.

**Application, avec une `FakeCoolifyCluster` scriptée et une `FakeSondes` à scénarios horodatés, horloge simulée** :

- déroulement nominal en `redemarrer` et en `redeployer`, avec et sans bases ;
- **invariant : à aucun instant, deux nœuds ne sont à la fois non sains** (la doublure enregistre des intervalles par nœud ; test de propriété sur des
  scénarios aléatoires de latences) ;
- échecs à chaque sous-phase : `restart` refusé (HTTP 4xx/5xx/délai), déploiement `failed`, jamais `healthy`, readiness qui oscille, quorum jamais complet,
  sonde injoignable (distinguée de nœud malade) ;
- une relance automatique puis arrêt ; pas de seconde relance ; le nœud suivant **n'est jamais appelé** après un échec (la doublure le prouve) ;
- délai total dépassé ; interruption à chaque point, puis reprise (`reprise_de`) qui saute les nœuds terminés et rejoue les contrôles ;
- deux nœuds sur des commits différents en `redeployer` (avertissement) ; file Coolify non vide ; « Automatic Deploy » actif ;
- quorum non mesurable : dégradation vers « readiness + stabilisation » avec avertissement ;
- conflits : tâche `keycloak-*` en cours (409), `traefik-*` en cours dans les deux sens, `sauvegardes-synchronisation` avec et sans `bases`.

**Adaptateurs** : `HttpCoolifyCluster` et `HttpSondesCluster` contre un faux serveur HTTP (même méthode que `adapters/tests/keycloak_http*.rs`) : chemins,
méthodes, en-têtes, formes de réponse de Coolify 4.7.13 (une fois relevées), délais, redirections non suivies, **non-fuite du jeton** (valeurs sentinelles
dans les erreurs, traces, rapports et audit).

**Web** : admission (lecteur et opérateur refusés pour le redémarrage, administrateur accepté ; lecteur accepté pour la lecture), mode `lecture`/`off`,
ré-authentification périmée (403 `validation_supplementaire_requise`), confirmation fausse, seuil quotidien, pipeline **absente** de l'écoute GitHub,
`409 en_conflit`, exposition de `GET /api/keycloak/cluster`, chaîne d'audit vérifiée (`verifier_chaine`) après une exécution complète et après un échec.

**Non automatisables, à jouer à la main avec l'utilisateur** : le premier redémarrage réel en mode `ecriture`, limité au nœud `project`
(`noeuds: [project]`, `mode: redemarrer`, sans bases) pendant que `data2` porte le service ; puis un cycle complet. Les tests Playwright ne sont pas relancés
par cette spec (consigne de l'utilisateur) ; les écrans sont couverts par des tests de composants et des captures à la demande.

## 16. Migration depuis le workflow GitHub

1. Implémenter et valider sur doublures, puis un essai réel en mode `ecriture` (§15).
2. Constater **deux exécutions réelles réussies** (`redemarrer` sur `project` seul, puis cluster complet).
3. Retirer de cloud-infra : `.github/workflows/deploy-keycloak.yml`, les secrets `COOLIFY_KEYCLOAK_*_UUID` et `COOLIFY_DATA2_*`/`COOLIFY_PROJECT_*` devenus
   inutiles pour ce workflow, le runner auto-hébergé `keycloak` (image `myoung34` dans Coolify, PAT « Administration RW » à révoquer), le label dans
   `.github/actionlint.yaml`, `scripts/coolify-deploy.sh` s'il n'a plus d'autre appelant, les mentions des deux README et de `MIGRATION.md` (« Déploiement
   séquentiel des deux Keycloak »). Ajouter à `MIGRATION-WORKFLOWS.md` du deployer une ligne pour ce workflow (il n'y figure pas aujourd'hui).
4. **Conséquence à accepter explicitement** : plus de déploiement automatique par push sur `main`. Le « Automatic Deploy » de Coolify reste désactivé et les
   changements des dossiers Keycloak ne sont appliqués que lorsque l'utilisateur lance `redeployer`. Compensation proposée : un indicateur « retard de
   déploiement » sur la page Cluster (commit déployé ≠ dernier commit de `main` qui touche `src/*/keycloak/**` ou `commun/keycloak/**`), sans notification
   externe.

## 17. Questions ouvertes (à poser à l'utilisateur)

Une recommandation accompagne chaque question ; rien n'est implémenté tant que les réponses 1, 2, 4 et 6 manquent.

1. **Sens de « redémarrer »** : redémarrage de conteneurs (`redemarrer`), redéploiement (`redeployer`), ou les deux comme proposé ? *Recommandation : les deux,
   `redemarrer` par défaut.*
2. **Ordre des nœuds** : `project` d'abord pour `redemarrer` (le principal reste intact) et `data2` d'abord pour `redeployer` (ordre historique), ou toujours
   le même ordre ? *Recommandation : l'ordre proposé au §6.3.*
3. **Bases dans le périmètre** : à garder comme option explicite (`bases`), avec coupure d'écriture annoncée, ou hors périmètre de la première version ?
   *Recommandation : hors première version (les redémarrages de bases restent dans Coolify), option ajoutée ensuite.*
4. **Joignabilité des nœuds** : le conteneur du deployer (project) peut-il joindre `100.64.0.14` et `100.64.0.12` sur les ports 8080 et 9000 ? Sinon, une ACL
   Headscale (ajout au tag du deployer) est nécessaire ; à défaut, la spec se limite à Coolify et à l'URL publique, **sans** preuve par nœud ni quorum.
   *Recommandation : ouvrir les ACL, la vérification nœud par nœud est le cœur de la sûreté.*
5. **Mesure du quorum** : activer `KC_METRICS_ENABLED=true` dans les deux `stack.env` et lire la métrique Infinispan de taille de cluster (nom à relever sur
   26.8), ou accepter « readiness + stabilisation » comme critère ? *Recommandation : activer les métriques et mesurer.*
6. **Répartiteur de charge de data2** : le Traefik de data2 retire-t-il un nœud qui ne répond plus (contrôle de santé du service) ? Sinon, ajouter un
   `healthCheck` dans sa configuration dynamique (gérée par `traefik-synchronisation`) plutôt qu'un « drain » dans cette pipeline. Et : une sonde de retard de
   réplication SQL depuis le deployer est-elle acceptable (compte en lecture seule sur la réplique, port 5432 via tailnet) ? *Recommandation : contrôle de santé
   dans Traefik ; sonde SQL reportée avec `bases`.*
7. **Rôle** : réserver le lancement à l'administrateur Keycloak, ou ouvrir `redemarrer` (sans bases) à l'opérateur Keycloak ? *Recommandation :
   administrateur seul, une seule personne utilise l'outil.*
8. **Mise à jour d'une version mineure de Keycloak** : refuser (procédure manuelle d'arrêt complet) ou prévoir un mode `arret_complet` (coupure assumée,
   nœuds arrêtés ensemble puis démarrés l'un après l'autre) ? *Recommandation : refuser en première version, ajouter le mode après.*
9. **Retour arrière en `redeployer`** : ajouter une variable de version d'image (type `TAG_VERSION`) aux deux `stack.env` pour pouvoir réutiliser le mécanisme de
   `deploiement-retour-arriere`, ou accepter « annuler le commit puis relancer » ? *Recommandation : variable de version, cohérente avec le reste du dépôt.*
10. **Suppression du déploiement par push** (§16.4) : confirmé ? Et l'indicateur « retard de déploiement » suffit-il ? *Recommandation : confirmer et garder
    l'indicateur.*
11. **Délais** : `stabilisation` de 30 s, `sante` de 600 s, `total` de 60 min : à ajuster ? Le `start_period` de Keycloak est de 180 s.
12. **Ping de supervision** (Healthchecks.io) à la fin d'une tâche réussie, ou aucune sortie externe ? *Recommandation : aucune sortie externe en première version.*
13. **Sessions Keycloak** : confirmer que `persistent-user-sessions` est actif (par défaut en 26) pour qu'un redémarrage ne déconnecte pas les utilisateurs
    (**à vérifier** sur le cluster).

## 18. Plan d'implémentation proposé

| Étape | Contenu | Prérequis |
|---|---|---|
| 0 | Migration SQLite 14 (`ip`, `run_id` dans `kc_audit`) ; `conflicts_with` dans le trait et le répartiteur ; fichier `keycloak-cluster.yaml` et son validateur | réponses 1, 2, 4 |
| 1 | Page « Cluster » et `keycloak-cluster-lecture` (lecture seule, doublures puis vraies sondes) ; bandeau et carte du tableau de bord | ACL (question 4), métriques (5) |
| 2 | `keycloak-cluster-redemarrage` sur doublures complètes, tous les tests du §15 sauf l'essai réel | étape 0 |
| 3 | Assistant en pleine page, page de tâche (cartes, Flow), audit, alertes | étape 2 |
| 4 | Relevé des routes réelles de Coolify 4.7.13 (`restart`, file, « Automatic Deploy ») puis essai en `ecriture` sur `project` seul, avec l'utilisateur | étapes 1 à 3, réponse 6 |
| 5 | Retrait du workflow, du runner et des secrets (§16) | deux exécutions réelles réussies |
