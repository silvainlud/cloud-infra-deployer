# Clients d'accès du deployer à Keycloak

Procédure à suivre **à la main**, une fois par realm couvert (`Silvain.Eu`, `headScale.silvain.eu`, `riftbound`). Le raisonnement (privilèges
minimaux, limites de `manage-clients`, Signed JWT au durcissement) est dans `KEYCLOAK-CLIENTS.md` §9. Le deployer ne crée jamais ces clients.

## Création, dans chaque realm (jamais dans `master`)

1. Realm → Clients → *Create client* : identifiant `deployer-acces`, OpenID Connect, **Client authentication : On**, **Service accounts roles : On**,
   « Standard flow », « Implicit flow », « Direct access grants » et « Device » à **Off**, aucune redirect URI.
2. Credentials : authentification par secret au départ. Copier le secret **directement** dans la variable Coolify du deployer
   `KEYCLOAK_ACCES_<REALM>_SECRET`, sans le conserver ailleurs (`<REALM>` : nom du realm en majuscules, tout caractère non alphanumérique remplacé
   par `_` : `SILVAIN_EU`, `HEADSCALE_SILVAIN_EU`, `RIFTBOUND`).
3. *Service accounts roles* → *Assign role* → « Filter by clients » → `realm-management` → **`view-clients`** et rien d'autre (palier P0 des étapes 1 à 3).
4. *Advanced* : durée de vie du jeton d'accès 60 s, pas de refresh.
5. Contrôle : *Client scopes → Evaluate* sur le service account ne montre que `view-clients` ; `GET /admin/realms/<realm>/users` avec ce jeton doit
   répondre **403**.
6. Vérifier que `realms:` du fichier central (`src/project/deployer/config/keycloak.yaml`) nomme le realm et que `client_acces` vaut `deployer-acces`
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
