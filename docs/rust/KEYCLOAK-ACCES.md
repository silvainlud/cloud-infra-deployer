# Clients d'accès du deployer à Keycloak

Procédure à suivre **à la main**, une fois par realm couvert (`Silvain.Eu`, `headScale.silvain.eu`, `riftbound`). Le raisonnement (privilèges
minimaux, limites de `manage-clients`, Signed JWT au durcissement) est dans `KEYCLOAK-CLIENTS.md` §9. Le deployer ne crée jamais ces clients.

## Création, dans chaque realm (jamais dans `master`)

1. Realm → Clients → *Create client* : identifiant `deployer-acces`, OpenID Connect, **Client authentication : On**, **Service accounts roles : On**,
   « Standard flow », « Implicit flow », « Direct access grants » et « Device » à **Off**, aucune redirect URI.
2. Credentials : authentification par secret au départ. Copier le secret **directement** dans la variable Coolify du deployer
   `KEYCLOAK_ACCES_<REALM>_SECRET`, sans le conserver ailleurs (`<REALM>` : nom du realm en majuscules, tout caractère non alphanumérique remplacé
   par `_` : `SILVAIN_EU`, `HEADSCALE_SILVAIN_EU`, `RIFTBOUND`).
3. *Client scopes* → *Add client scope* → **`kc-admin-api`** → **Default** (obligatoire depuis Keycloak 26.8.2, voir « 401 avec un jeton valide » plus bas).
4. *Service accounts roles* → *Assign role* → « Filter by clients » → `realm-management` → **`view-clients`** et rien d'autre (palier P0 des étapes 1 à 3).
5. *Advanced* : durée de vie du jeton d'accès 60 s, pas de refresh.
6. Contrôle : *Client scopes → Evaluate* sur le service account montre `view-clients`, le scope `kc-admin-api` et l'audience `https://<keycloak>/admin/realms/<realm>` ; `GET /admin/realms/<realm>/users` avec ce jeton doit
   répondre **403**.
7. Vérifier que `realms:` du fichier central (`src/project/deployer/config/keycloak.yaml`) nomme le realm et que `client_acces` vaut `deployer-acces`
   (ou `KEYCLOAK_ACCES_<REALM>_CLIENT_ID` si le client porte un autre nom : il est alors protégé comme client système).

## Valeurs à saisir, realm par realm

Mêmes réglages dans les trois realms ; seule la variable du secret change.

| Realm | Variable du secret |
|---|---|
| `Silvain.Eu` | `KEYCLOAK_ACCES_SILVAIN_EU_SECRET` |
| `headScale.silvain.eu` | `KEYCLOAK_ACCES_HEADSCALE_SILVAIN_EU_SECRET` |
| `riftbound` | `KEYCLOAK_ACCES_RIFTBOUND_SECRET` |

Formulaire *Create client* :

- **Client type** : OpenID Connect
- **Client ID** : `deployer-acces`
- **Name** : `Deployer – accès API`
- **Description** : `Accès API du deployer (lecture des clients Keycloak). Géré à la main, ne pas modifier.`
- **Capability config** : Client authentication **On** ; Authorization **Off** ; Standard flow, Implicit flow, Direct access grants et
  OAuth 2.0 Device Authorization Grant **Off** ; Service accounts roles **On**
- **Login settings** : aucune Root URL, aucune redirect URI

Onglet *Credentials* : Client Authenticator « Client Id and Secret » (Signed JWT au durcissement). Le secret va directement dans la variable Coolify.

Onglet *Client scopes* → *Add client scope* → `kc-admin-api` → **Default** (sans lui, l'API Admin répond 401 : voir plus bas).

Onglet *Service accounts roles* → *Assign role* → *Filter by clients* → `realm-management` :

| Palier | Rôles |
|---|---|
| P0 (actuel, lecture seule) | `view-clients` uniquement |
| P1 (écriture) | `view-clients` + `manage-clients` ; `view-realm` seulement si nécessaire |

Onglet *Advanced* : durée de vie du jeton d'accès 60 s, pas de refresh.

## Variables du deployer (Coolify)

| Variable | Rôle |
|---|---|
| `KEYCLOAK_BASE_URL` | Adresse de Keycloak (`https://auth.silvain.eu`), seule source de l'adresse appelée |
| `KEYCLOAK_ACCES_<REALM>_CLIENT_ID` | Optionnelle (défaut `deployer-acces`) |
| `KEYCLOAK_ACCES_<REALM>_SECRET` | Secret du client d'accès du realm |
| `DEPLOYER_KEYCLOAK_MODE` | `off`, `lecture` (défaut) ou `ecriture` |
| `DEPLOYER_KEYCLOAK_OPERATOR_GROUPS` / `_ADMIN_GROUPS` | Groupes Keycloak des opérateurs et administrateurs Keycloak du deployer (défauts `deployer-keycloak`, `deployer-keycloak-admin`) ; `deployer-admins` n'en fait pas partie |

## Client de connexion à l'interface (`deployer`)

Distinct du client d'accès, créé à la main (confidentiel, standard flow, PKCE S256, mapper Group Membership `groups` dans le jeton d'identité).
Il est **système** pour le deployer : jamais modifié par lui.

Non vérifié contre un vrai Keycloak 26.8 : voir « État d'avancement » dans `KEYCLOAK-CLIENTS.md`.

## 401 avec un jeton valide : scope `kc-admin-api` absent

**Symptôme** : le jeton s'obtient (200) mais `GET /admin/realms/<realm>/clients` répond `401 {"error":"HTTP 401 Unauthorized"}`, pour tous les realms, alors que `iss`, le secret et les rôles `realm-management` sont corrects. Le journal Keycloak (niveaux `org.keycloak.services.managers:debug` et `org.keycloak.services.resources.admin:debug`) indique `Failed to verify identity token: Expected audience not available in the token`, puis `Token not valid`.

**Cause** (guide de migration officiel de Keycloak, version 26.8.2 : « Admin REST API now enforces an audience check ») : depuis la 26.8.2, l'API Admin exige que le jeton porte à la fois le scope `kc-admin-api` et une audience égale à l'URL de base de l'API Admin du realm (`https://auth.silvain.eu/admin/realms/<realm>`, calculée depuis l'URL frontend configurée). Le client scope intégré `kc-admin-api` est créé à la montée de version dans chaque realm mais n'est assigné qu'à `admin-cli` et `security-admin-console`. Un client personnel ou un service account doit l'avoir en scope par défaut ou optionnel.

**Correction** : *Clients → deployer-acces → Client scopes → Add client scope → `kc-admin-api` → Default*, dans chaque realm. Ne pas désactiver le contrôle côté serveur (`--spi-admin--audience-check-enabled=false`) : fortement déconseillé par Keycloak.

**Contrôle** : `scripts/keycloak-test-acces.sh` affiche `scope` (doit contenir `kc-admin-api`) et la liste `aud` (doit contenir l'URL de l'API Admin du realm).

L'audience dépend de l'URL frontend (`KC_HOSTNAME`) : le jeton et l'appel doivent passer par le même hôte.

## « Full scope allowed »

Keycloak avertit que « Full scope allowed » est déprécié. Pour le désactiver sur `deployer-acces` : *Client scopes → deployer-acces-dedicated → Scope* → désactiver « Full scope allowed », puis y assigner explicitement les rôles `realm-management` utiles (`view-clients` en P0 ; `manage-clients` en P1). Sans cette assignation, le jeton perd ses rôles et l'API Admin répond 403. À faire seulement après avoir validé l'accès avec `kc-admin-api`.

## Rôles du compte de service (optionnel)

« Lier » lit, en lecture seule, les rôles du compte de service d'un client (realm et clients). Appels effectués, et rôle `realm-management` demandé par l'API Admin de Keycloak pour chacun (à confirmer sur votre version) :

| Appel | Rôle requis |
|---|---|
| `GET /admin/realms/{realm}/clients/{uuid}/service-account-user` | `view-clients` (déjà accordé) |
| `GET /admin/realms/{realm}/users/{id}/role-mappings` | `view-users` |

Ensemble minimal pour cette lecture : `view-clients` + **`view-users`**, ajouté à `deployer-acces` dans chaque realm concerné, en lecture seule. Aucun rôle d'écriture n'est nécessaire. `view-realm` n'est pas demandé par ces deux appels.

Sans `view-users`, la lecture est simplement marquée « non lue » dans le rapport de reprise, avec l'appel en échec, le statut HTTP (403, 404…) et le rôle manquant : le reste de la liaison n'est pas bloqué.

Ces rôles (`view-users`, `view-clients`, `manage-clients`…) restent **hors périmètre du deployer** : il ne les crée, ne les modifie, ne les supprime et ne les affecte jamais (voir `KEYCLOAK-CLIENTS.md` §5.1 bis). C'est à vous de les accorder dans Keycloak.
