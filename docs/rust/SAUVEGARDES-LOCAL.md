# Sauvegardes en local

L'onglet **Sauvegardes** (et la tâche `sauvegardes-sync`, `POST /api/tasks`) lit `src/data2/backups/jobs.yaml` du dépôt cloud-infra (`CLOUD_INFRA_DIR`) et interroge
Databasus, Zerobyte et Healthchecks. Les variables viennent de l'environnement du service web ; `make rust-run` charge `.env.local`
(modèle : `.env.local.example`, valeurs vides = outil non configuré, une variable déjà définie dans l'environnement l'emporte).
Aucune valeur n'est journalisée ni renvoyée par l'API : seuls les **noms** manquants sont cités.

| Variable | Rôle |
|---|---|
| `DATABASUS_URL` | URL de base de Databasus, sans `/api/v1` |
| `DATABASUS_EMAIL`, `DATABASUS_PASSWORD` | compte technique (voir ci-dessous) |
| `ZEROBYTE_URL`, `ZEROBYTE_API_KEY` | URL de Zerobyte et clé d'API créée à la main |
| `HC_URL` | URL de l'API Healthchecks |
| `HC_API_KEY_<NAMESPACE>` | clé d'API (lecture/écriture) du projet Healthchecks de chaque namespace de `jobs.yaml` |
| `RESTIC_<STOCKAGE>_PASSWORD`, `S3_<STOCKAGE>_ACCESS_KEY` / `_SECRET_KEY` | secrets des stockages S3 et dépôts restic (synchronisation appliquée seulement) |

## Compte technique Databasus

Créer dans Databasus un utilisateur dédié, **administrateur de l'instance** (il crée espaces de travail, stockages, notifiers et comptes
en lecture sur les bases), avec un mot de passe, **sans application d'authentification ni code par e-mail**, et sur une instance **sans Turnstile**
(sinon `POST /sessions` exige un jeton de vérification humaine que le deployer ne peut pas fournir). Un second facteur ou Turnstile sont
signalés explicitement dans l'erreur.

## Clé d'API Zerobyte et Healthchecks

- Zerobyte : *Settings > API keys*, clé liée à un utilisateur et à une organisation ; à copier dans `ZEROBYTE_API_KEY`.
- Healthchecks : *Project Settings > API Access*, clé en lecture/écriture du projet (pas la clé de ping) ; une par namespace.

## Connexion à Databasus : ce qui change selon la version

`POST /api/v1/sessions` `{email, password}` :

| Version | Réponse | Utilisation de la session |
|---|---|---|
| v3.67.1 | `{"outcome":"COMPLETED","userId","email","token"}` | `Authorization: Bearer <token>` |
| v3.86.0 | `{"outcome":"COMPLETED","userId"}` **sans jeton** ; cookie `databasus_session` (`Set-Cookie`, HttpOnly) | `Cookie: databasus_session=<valeur>` ; Databasus renvoie un cookie renouvelé au plus toutes les 5 minutes |

Autres issues de la v3.86.0 : `CODE_REQUIRED` (code par e-mail), `AUTHENTICATOR_CODE_REQUIRED`, `AUTHENTICATOR_SETUP_REQUIRED` (second facteur) ;
401 `email_not_found` / `password_incorrect` / `password_not_set*` ; 403 `user_deactivated` ; 429 limite de débit.
Le client gère les deux formats (jeton du corps, d'un en-tête `Authorization` ou `X-…token`/`X-…session`, ou cookie) et, en cas d'échec, indique l'`outcome`,
la présence (oui/non) d'un jeton ou d'un cookie, les **noms** des champs et des cookies reçus, jamais les valeurs. Une page HTML ou une redirection 3xx
désigne un `DATABASUS_URL` qui pointe vers un proxy ou une page de connexion.

Le contrat complet (espaces de travail, stockages, notifiers, bases, comptes en lecture seule, configuration de sauvegarde) a été comparé à l'OpenAPI
du tag v3.86.0 : le client Rust et la référence du deployer (`TARGET_VERSION`) sont sur **3.86.0**. Écarts et corrections : `docs/rust/PARITE.md`.
Une autre version déclenche l'avertissement « contrat figé sur 3.86.0 ».
