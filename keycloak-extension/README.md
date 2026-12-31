# Extension Keycloak du deployer (mapper « droits par périmètre »)

Extension Keycloak (Java) : jar unique `deployer-keycloak-extension.jar`, destiné à porter d'autres fonctionnalités du deployer ; la première est le mapper ci-dessous. Le nom du provider côté Keycloak (`deployer-access-mapper`) est **stable** : il désigne le mapper, pas le jar ; le renommer casserait les clients déjà configurés.

Provider Keycloak (Java) qui ajoute au jeton le claim `deployer_acces` : pour **chaque** groupe de l'utilisateur, son périmètre et
ses rôles de client. Les mappers standard perdent ce lien groupe → (périmètre, rôles) ; voir
[`docs/rust/DROITS-PERIMETRES.md`](../docs/rust/DROITS-PERIMETRES.md) §6.5. Le contrat du claim (version 1) est décrit dans
`AccessClaimBuilder` et lu côté deployer par `rust/domain/src/access/claim.rs` ; la sortie de référence
`rust/domain/testdata/acces/claim-mapper-v1.json` est vérifiée par un test Rust (détecte toute dérive du contrat).

> **Statut : écrit et compilé (contre Keycloak 26.5.2, seule version disponible hors ligne), jamais exécuté sur une instance.**
> Les tests unitaires de `AccessClaimBuilder` passent. Le comportement réel (héritage des groupes, rôles composites, renouvellement,
> taille du jeton) reste **à valider sur Keycloak 26.8.2** avant toute bascule : voir « Validation » ci-dessous.

## Ce que fait le mapper

- Lit les groupes **directement** membres de l'utilisateur (pas les groupes parents), jamais les attributs de l'utilisateur.
- Pour chaque groupe de droits : `id` (identifiant Keycloak stable), `groupe` (nom d'affichage, illustratif), `perimetre`, `roles`.
- Ne transmet que les rôles du **client du deployer** (option `deployer.client.id`), affectés **directement** au groupe : pas de
  rôle composite, pas de rôle hérité d'un groupe parent. Aucun droit implicite.
- Reconnaît deux sortes de groupes, par attribut de groupe :
  - groupe périmétré : attribut `perimetre` à **une seule** valeur (nom exact d'une stack principale, ou `tous` en minuscules) ;
  - groupe de droits globaux : attribut `deployer_global` = `true` et **aucun** attribut `perimetre` (claim `"perimetre": null`).
- Ignore les autres groupes. Écarte un groupe dont le périmètre est absent, multiple ou invalide, ou qui porte les deux attributs.
- Trop de groupes (> 64) : **aucun** groupe plutôt qu'une liste tronquée. Erreur de calcul : claim vide, erreur journalisée sans donnée.

Le deployer revérifie tout (version, périmètre, cohérence rôles/portée, rôles inconnus) : un claim absent ou invalide n'accorde rien.

## Construction

Prérequis : **JDK 21** (cible du pom, `maven.compiler.release`) et **Maven ≥ 3.9**. Ils sont fournis par le devcontainer du dépôt (feature Java 21 + Maven) et par le workflow `.github/workflows/keycloak-extension.yml` (Temurin 21) : mêmes versions partout. Raccourcis depuis la racine : `make kc-test`, `make kc-build`. Un JDK plus récent (ex. 25) convient pour construire : le jar vise Java 21.

```bash
cd keycloak-extension
mvn package            # produit target/deployer-keycloak-extension.jar (Keycloak 26.8.2 par défaut)
mvn test               # tests de AccessClaimBuilder (JUnit 5)
```

`-Dkeycloak.version=…` change la version des dépendances (toutes en scope `provided` : Keycloak les fournit).

## Déploiement (sur **chaque** membre du cluster Keycloak)

1. Copier `deployer-keycloak-extension.jar` dans `/opt/keycloak/providers/` (image personnalisée ou volume).
2. Reconstruire puis redémarrer : `kc.sh build` (mode optimisé) puis démarrage ; en conteneur, reconstruire l'image.
3. Vérifier au démarrage que le provider `deployer-access-mapper` est listé (*Server info → Providers → protocol-mapper*).
4. Garder le jar à la même version sur tous les nœuds (cluster `keycloak`, serveurs `data2` et `project`) ; le rejouer à chaque
   montée de version de Keycloak (l'API des mappers peut changer : recompiler contre la nouvelle version).

### Le mapper n'apparaît pas : vérifications

Contrôlé sur le jar produit (`target/deployer-keycloak-extension.jar`) : les classes `DeployerAccessMapper` et `AccessClaimBuilder` y sont, le
fichier `META-INF/services/org.keycloak.protocol.ProtocolMapper` contient `eu.silvain.deployer.keycloak.DeployerAccessMapper`, et un
`ServiceLoader<ProtocolMapper>` charge le mapper (id `deployer-access-mapper`, type affiché « Deployer – droits par périmètre », catégorie
« Token mapper », protocole `openid-connect`). Le jar est donc valide ; si le mapper manque, la cause est côté déploiement :

1. **Le conteneur a-t-il été redéployé ?** Un montage `:ro` de `commun/keycloak/provider` n'est lu qu'au démarrage ; il faut un redéploiement Coolify
   (pas seulement un redémarrage d'une ancienne image) après que le jar est arrivé dans l'hôte (dépôt à jour, *Preserve Repository*).
2. **Le jar est-il visible dans le conteneur ?** `docker exec <keycloak> ls -l /opt/keycloak/providers/ | grep deployer` ;
   puis `docker exec <keycloak> unzip -l /opt/keycloak/providers/deployer-keycloak-extension.jar | grep -E "services|DeployerAccessMapper"`
   (les autres jars du même dossier, thèmes inclus, servent de témoin : s'ils manquent aussi, le montage est faux).
3. **Logs de démarrage** (le `kc.sh build` est lancé à chaque démarrage par le compose) : chercher
   `Updating the configuration and installing your custom providers, if any`, puis `Quarkus augmentation completed`. Une erreur
   `ClassNotFoundException`, `NoSuchMethodError` ou `UnsupportedClassVersionError` mentionnant `eu.silvain.deployer` indique une incompatibilité (Java ou version).
4. **Console** : *Server info → Providers → `protocol-mapper`* doit lister `deployer-access-mapper` ; sinon le provider n'est pas chargé (cause 1 à 3).
5. **Bon endroit pour l'ajouter** : realm dédié → Clients → `deployer` → Client scopes → `deployer-dedicated` → *Add mapper → By configuration*
   (pas *From predefined mappers*) → « Deployer – droits par périmètre ». Un mapper SAML ou un client SAML ne le propose pas.
7. **Inspecter ce que Keycloak publie** (c'est la liste que lit la console pour *By configuration*). Navigateur : outils de développement → onglet
   Réseau → recharger la console → requête `serverinfo` (`/admin/serverinfo`) → Réponse : chercher `deployer-access-mapper` dans
   `protocolMapperTypes["openid-connect"]`. En ligne de commande (jeton d'un compte administrateur du realm `master`) :

   ```bash
   KC=https://<keycloak>            # adresse publique du nœud
   TOKEN=$(curl -s -d client_id=admin-cli -d grant_type=password -d username=<admin> --data-urlencode password=<mot de passe> \
     "$KC/realms/master/protocol/openid-connect/token" | jq -r .access_token)
   curl -s -H "Authorization: Bearer $TOKEN" "$KC/admin/serverinfo" \
     | jq '.protocolMapperTypes["openid-connect"][] | select(.id=="deployer-access-mapper")'
   ```

   Une réponse vide = Keycloak ne publie pas le type (envoyer la sortie de `jq '.protocolMapperTypes["openid-connect"] | map(.id)'`) ;
   une réponse remplie = le mapper existe, le problème est dans l'écran regardé (client SAML, cache de la console). Le test
   `MapperDeclarationTest` reproduit cette entrée hors Keycloak (champs obligatoires présents, sérialisation JSON correcte) et passe.
   *Server info → Providers* ne liste pas forcément le mapper : `protocol-mapper` est une SPI interne (avertissement `KC-SERVICES0047`),
   son absence de cet écran n'est donc pas un signe d'échec.
6. **Tous les nœuds** : le jar doit être dans `data2` **et** `project` ; sinon un nœud ne sait pas émettre le jeton.

## Configuration dans le realm dédié au deployer

1. Client OIDC de connexion (`deployer`) → *Client scopes* → scope dédié → *Add mapper → By configuration →
   « Deployer – droits par périmètre »* : `deployer.client.id` = clientId du client dont les rôles sont les permissions
   (le même que celui synchronisé par le deployer), **Add to ID token** activé (le deployer lit le jeton d'identité).
2. Dans le realm : groupes de droits avec leurs attributs (`perimetre` ou `deployer_global`) et leurs rôles de client affectés
   **au groupe** (jamais à l'utilisateur). Les groupes sont créés à la demande par la page de gestion des accès, ou à la main.
3. Durée de vie du jeton d'identité : c'est l'échéance des droits (§7 de la spec). La valeur retenue reste à décider avec
   l'utilisateur ; plus elle est courte, plus un retrait de droit est rapide, mais plus le deployer demande souvent un nouveau jeton à Keycloak (le jeton fait foi : il ne lit jamais les groupes).

## Validation à faire sur une instance 26.8.2 (spec §9, non réalisée ici)

- groupes imbriqués : un utilisateur membre d'un sous-groupe n'a **pas** les rôles du parent dans le claim ;
- rôle composite affecté à un groupe : seuls les rôles directs apparaissent ;
- profils croisés (opérateur `losc` + lecteur `autre`) : deux entrées distinctes, sans produit croisé ;
- retrait d'un rôle ou d'un groupe : le claim est recalculé au renouvellement et le droit disparaît ;
- taille du jeton avec de nombreux groupes ; erreurs (client absent, attribut illisible) → claim vide, journal sans donnée sensible ;
- aucune lecture d'attribut utilisateur : modifier un attribut utilisateur `perimetre` n'a aucun effet.
