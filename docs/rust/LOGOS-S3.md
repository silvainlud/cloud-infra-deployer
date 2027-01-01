# Logos des clients Keycloak sur S3

Le deployer publie le logo de chaque client Keycloak déclaré dans un `keycloak.yaml` (géré **ou** observé) dans un bucket S3 en accès
web. Les thèmes Keycloak (dépôt `keycloak-themes`) y cherchent l'image du client et, à défaut, passent à la « Logo URL » du client puis à
leur image par défaut. La fonctionnalité est **optionnelle** : sans S3 configuré elle est désactivée (aucun appel réseau, aucune tâche
périodique) et la page Diagnostic le dit.

## Contrat avec les thèmes

| Point | Valeur |
| --- | --- |
| Clé de l'objet | `<realm>/<clientId>.png` : realm technique et `clientId` Keycloak bruts, casse comprise (ex. `Silvain.Eu/deployer.png`) ; un `/` du `clientId` reste un `/` |
| URL demandée par le thème | `<URL web du bucket>/<realm>/<clientId>.png`, chaque segment passé à `encodeURIComponent` |
| Lecture | publique et anonyme, sans liste du bucket |
| En-têtes posés à l'envoi | `Content-Type: image/png`, `Cache-Control: public, max-age=300` |
| Pas d'image | pas d'objet : le deployer ne publie jamais d'image de remplacement (c'est le thème qui s'en charge) |
| URL web du bucket (`VITE_CLIENT_LOGOS_URL`) | `https://keycloak-icon.web.s3.silvain.eu` (sans `/` final) |

Une clé qui changerait de sens une fois normalisée par une URL (segment vide, `.` ou `..`) n'est jamais publiée : le client est signalé
« en erreur » avec cette raison.

## Variables d'environnement

| Variable | Rôle | Défaut |
| --- | --- | --- |
| `DEPLOYER_LOGOS_S3_ENDPOINT` | URL https de l'**API S3** publique de Garage (`https://s3.data2.silvain.eu`) | — (désactive) |
| `DEPLOYER_LOGOS_S3_BUCKET` | bucket des logos : `keycloak-icon` | — (désactive) |
| `DEPLOYER_LOGOS_S3_ACCESS_KEY` | identifiant de la clé Garage dédiée | — (désactive) |
| `DEPLOYER_LOGOS_S3_SECRET_KEY` | secret de la clé ; jamais journalisé ni renvoyé par l'API | — (désactive) |
| `DEPLOYER_LOGOS_S3_REGION` | région de signature (Garage : `s3_region` de `garage.toml`) | `garage` |
| `DEPLOYER_LOGOS_S3_PATH_STYLE` | `true` : `<endpoint>/<bucket>/<clé>` ; `false` : `<bucket>.<hôte>/<clé>` | `true` |
| `DEPLOYER_LOGOS_INTERVAL` | période de vérification (`30m`, `1h`, `2d`) ; `0` coupe la tâche périodique | `1h` |

Les quatre premières doivent être présentes ensemble : dès que l'une manque, la fonctionnalité est désactivée et la page Diagnostic liste
les variables manquantes. Une valeur présente mais invalide (endpoint non https, intervalle illisible, `PATH_STYLE` inconnu) arrête le
démarrage au lieu d'être ignorée. L'endpoint n'accepte ni identifiants, ni paramètre, ni fragment, et le client S3 ne suit aucune
redirection. Dans le dépôt cloud-infra (`src/project/deployer`) : valeurs non secrètes dans `stack.env`, secrets dans `.env.example`
(vides) et `compose.yaml` (variables Coolify).

## Créer le bucket avec son accès web

Sur data2 (conteneur `garage`), une fois :

```bash
docker exec garage /garage bucket create keycloak-icon
docker exec garage /garage key create keycloak-icon-deployer
docker exec garage /garage bucket allow --read --write keycloak-icon --key keycloak-icon-deployer
docker exec garage /garage bucket website --allow keycloak-icon
docker exec garage /garage key info keycloak-icon-deployer --show-secret
```

1. `bucket create` crée le bucket ; `key create` une clé **dédiée** (jamais la clé d'un autre usage) ; `bucket allow` lui donne lecture et
   écriture sur ce seul bucket ; `bucket website --allow` active le service web anonyme. Sans cette dernière commande, les thèmes reçoivent
   une erreur.
2. `key info --show-secret` affiche l'identifiant (`GK…`) et le secret : à saisir dans Coolify (stack `project/deployer`) comme
   `DEPLOYER_LOGOS_S3_ACCESS_KEY` et `DEPLOYER_LOGOS_S3_SECRET_KEY`, jamais dans Git.
3. Le service web de Garage sert `<bucket>.web.s3.silvain.eu` (`root_domain = ".web.s3.silvain.eu"` dans `[s3_web]`) : il faut le DNS
   `*.web.s3.silvain.eu` (enregistrements A/AAAA) et un certificat wildcard (DNS-01) côté Traefik de data2 (voir `src/data2/garage/README.md`
   du dépôt cloud-infra).
4. Vérifier après le premier passage : `curl -sI https://keycloak-icon.web.s3.silvain.eu/Silvain.Eu/deployer.png` répond `200`,
   `content-type: image/png` ; la liste du bucket (`https://keycloak-icon.web.s3.silvain.eu/`) ne doit rien lister.
5. Redéployer le deployer avec les variables, puis, dans **Diagnostic → Logos des clients**, cliquer « Forcer le rafraîchissement ».

## Ce qui est publié

**Clients concernés.** Tous ceux déclarés dans les `keycloak.yaml` du dépôt lu, **gérés et observés** (mode `observe`), une seule fois
par `(realm, clientId)`.

**Source de l'image.** Même résolution que l'écriture de `logoUri` (`rust/adapters/src/logo.rs`, fonction `resoudre_source`, qui s'appuie
sur `resoudre_logo_stack` et les mêmes contrôles : https, 512 Ko, type `image/*`, signature PNG/JPEG/GIF/WebP/ICO/SVG, SVG sans script) :

1. un logo posé **à la main** dans Keycloak (`logoUri` sans `deployer.logo.source`) : prioritaire, relu par l'API Admin (un appel par
   realm) et publié ; pour un client **géré** qui déclare un `logoUri`, le déclaré l'emporte, comme à l'écriture ;
2. le `logoUri` déclaré dans `representation.attributes` (la conversion déjà présente dans Keycloak est réutilisée quand sa source
   correspond : pas de second téléchargement) ;
3. le logo par défaut de la stack : valeur écrite par le deployer dans Keycloak (`deployer.logo.source`), sinon `icon.*` de la stack, sinon
   icône selfh.st, sinon `icon.*` du dossier parent.

Un realm dont les logos ne peuvent pas être lus (identifiants absents, Keycloak injoignable) rend la source de ses clients **incertaine** :
erreur notée, objet conservé, jamais « sans image » par défaut.

**Conversion en PNG** (`rust/adapters/src/logo_png.rs`, crates `image` et `resvg`) : quel que soit le format source, un PNG **carré de 256 px
au plus**, proportions gardées, fond transparent (l'image est centrée sur une toile transparente). Une image matricielle n'est jamais
agrandie (toile au côté de son plus grand côté, plafonné à 256) ; un SVG est rendu à 256 px. Les dimensions de l'en-tête sont bornées
(8192 px par côté, 16 millions de pixels) **avant** le décodage des pixels. Le SVG est rendu sans script, sans texte (aucune police
embarquée : un logo SVG fait de `<text>` sortirait vide ; le convertir en tracés) et sans ressource externe : les images liées par fichier
ou URL sont ignorées, jamais lues ni téléchargées.

**Détection de changement.** Pour chaque client, le deployer mémorise (table SQLite `logos_publies`) l'empreinte SHA-256 des **octets
sources**, la source retenue, les dimensions, la date du dernier envoi et la dernière erreur. Il n'envoie que si l'empreinte ou la source
retenue change, ou si l'envoi précédent a échoué. Le PNG envoyé est aussi gardé en base pour l'aperçu de la page Diagnostic (jamais
servi depuis l'URL publique).

**Échec** (réseau, image illisible, S3 indisponible) : l'objet déjà publié reste, l'erreur est notée sur le client, les autres clients
continuent et l'envoi est retenté au passage suivant.

**Suppression.** Un objet n'est supprimé que si une ligne prouve qu'il a été envoyé par le deployer (date d'envoi) : quand le client est
retiré des déclarations, ou quand son logo disparaît (le client passe « sans image »). Un objet déposé à la main dans le bucket n'est
jamais touché.

**Clients système : jamais de DELETE.** Les clients classés système (`classify`, lecture seule absolue : clients intégrés, `…-realm`,
accès et interface du deployer, fichier central, `deployer.systeme`, etc.) gardent leur objet quoi qu'il arrive : client retiré des
déclarations, logo disparu ou client supprimé de Keycloak. Le classement est relu à chaque passage (inventaire Keycloak) et mémorisé
(colonne `logos_publies.systeme`, migration 0018) : un client vu une fois comme système reste protégé. Dans le doute, rien n'est
supprimé : classement indisponible, ou realm non lu (ou non couvert, comme `master`) ⇒ suppression reportée, erreur notée sur le client,
nouvel essai au passage suivant. Les clients système sont publiés comme les autres (un dossier d'icônes initial peut être déposé à la main).

## Planification et diagnostic

* Tâche périodique : un premier passage ~45 s après le démarrage, puis toutes les `DEPLOYER_LOGOS_INTERVAL` (coupée en mode local
  `DEPLOYER_AUTH_DEV=1`, comme l'analyse des images). Jamais deux passages à la fois (verrou en mémoire).
* Page **Diagnostic → Logos des clients** (administrateurs seulement, contrôle côté API : permission `AdminPipelines` en modèle périmétré,
  rôle opérateur en modèle historique) : état de la fonctionnalité (variables manquantes), bucket, fréquence, dernier et prochain passage,
  résultat du dernier passage, bouton **Forcer le rafraîchissement**, et une carte par client (aperçu, source retenue, dimensions, date du
  dernier envoi, état *à jour* / *sans image* / *en erreur* avec la raison).
* « Forcer le rafraîchissement » relit toutes les sources, reconvertit et renvoie **tout**, même sans changement. Il s'exécute en arrière-plan,
  répond `409 deja_en_cours` si un passage tourne et consigne l'action (auteur) dans les journaux du deployer.

## API

| Route | Effet |
| --- | --- |
| `GET /api/diagnostic/logos` | état de la fonctionnalité et liste des clients |
| `GET /api/diagnostic/logos/apercu?realm=…&client_id=…` | PNG mémorisé au dernier envoi |
| `POST /api/diagnostic/logos/rafraichir` | passage forcé (en-tête `X-Requested-With: deployer`) ; `202`, `409 deja_en_cours` ou `409 logos_desactives` |

Aucune réponse ne contient de secret. Spécification complète : `GET /api/docs`.

## Essais

`cargo test -p deployer-domain logos`, `cargo test -p deployer-application --lib logos`, `cargo test -p deployer-adapters --lib logo`
(conversion de chaque format, résolution des sources), `--lib s3_logos` (signature SigV4 vérifiée sur l'exemple de la documentation AWS,
clés, en-têtes, erreurs sans secret), `--lib sqlite` et `cargo test -p deployer-web --test logos` (droits d'accès, fonctionnalité
désactivée, passage forcé). **Non testé contre un vrai Garage** : signature et en-têtes suivent AWS SigV4 (service `s3`), à confirmer au
premier déploiement.
