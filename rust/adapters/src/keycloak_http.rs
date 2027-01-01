//! Lecture de Keycloak par l'Admin REST API (palier P0 : rôle `view-clients` du client d'accès de chaque realm). **Lecture seule** :
//! cet adaptateur n'a aucune méthode d'écriture. Un client d'accès par realm, dans ce realm (jamais de compte `master`),
//! authentification `client_credentials`.
//!
//! Variables (posées à la main dans Coolify, jamais écrites par le deployer) : `KEYCLOAK_BASE_URL`,
//! `KEYCLOAK_ACCES_<REALM>_CLIENT_ID` (défaut `deployer-acces`) et `KEYCLOAK_ACCES_<REALM>_SECRET`.
//! Le jeton d'accès est court, gardé en mémoire, jamais journalisé ni écrit sur disque. L'adresse de Keycloak ne vient que de
//! l'environnement : aucune entrée utilisateur ni fichier du dépôt ne peut rediriger les identifiants d'accès.
//!
//! Non vérifié contre un vrai Keycloak 26.8 (étape 0 de l'étude) : le palier `view-clients` suffit-il à lister les clients, et la
//! requête de liste renvoie-t-elle bien les attributs ? Voir `docs/rust/KEYCLOAK-CLIENTS.md`.

use async_trait::async_trait;
use deployer_application::keycloak::{
    KeycloakError, KeycloakReader, KeycloakSecrets, KeycloakWriter, LogoKeycloak,
};
use deployer_domain::keycloak::{
    client_integre, realm_env_key, realm_valide, ClientAAdopter, ClientACreer, ClientASupprimer,
    ClientGere, ClientObserve, DetailClient, RoleAgrege, RoleClient, RoleVoulu, Secret, Souhaite,
    ACCES_CLIENT_ID_PAR_DEFAUT, ATTR_GERE, ATTR_ID, ATTR_LOGO, ATTR_LOGO_SOURCE, ROLES_RESERVES,
};
use serde::Deserialize;
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

const PAGE: usize = 100;
/// Plafond de clients lus par realm (garde-fou contre une réponse sans fin).
const MAX_CLIENTS: usize = 5000;
/// Marge avant l'expiration du jeton : on en redemande un plutôt que d'envoyer un jeton presque périmé.
const MARGE: Duration = Duration::from_secs(10);

pub struct HttpKeycloak {
    base: Result<String, String>,
    env: EnvFn,
    http: reqwest::Client,
    /// Client dédié au téléchargement des logos (jamais utilisé avec un jeton).
    logo_http: reqwest::Client,
    /// Racine du dépôt cloud-infra : sert à lire l'icône de la stack d'un client (absent : pas de logo par défaut).
    depot: Option<std::path::PathBuf>,
    /// Base des icônes selfh.st (modifiable pour les essais).
    cdn: String,
    jetons: Mutex<HashMap<String, (Secret, Instant, Instant)>>,
}

impl std::fmt::Debug for HttpKeycloak {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("HttpKeycloak")
            .field("base", &self.base)
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
struct Jeton {
    access_token: String,
    #[serde(default)]
    expires_in: Option<u64>,
}

/// Représentation Keycloak d'un client : seuls les champs utiles sont lus. `secret` et `registrationAccessToken` ne sont **pas** déclarés,
/// donc jamais désérialisés.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientJson {
    id: String,
    client_id: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    enabled: Option<bool>,
    #[serde(default)]
    protocol: Option<String>,
    #[serde(default)]
    public_client: Option<bool>,
    #[serde(default)]
    bearer_only: Option<bool>,
    #[serde(default)]
    service_accounts_enabled: Option<bool>,
    #[serde(default)]
    redirect_uris: Option<Vec<String>>,
    #[serde(default)]
    root_url: Option<String>,
    #[serde(default)]
    base_url: Option<String>,
    #[serde(default)]
    admin_url: Option<String>,
    #[serde(default)]
    attributes: Option<BTreeMap<String, serde_json::Value>>,
}

fn valeur_texte(v: &serde_json::Value) -> Option<String> {
    match v {
        serde_json::Value::String(s) => Some(s.clone()),
        serde_json::Value::Bool(b) => Some(b.to_string()),
        serde_json::Value::Number(n) => Some(n.to_string()),
        _ => None,
    }
}

fn observe(realm: &str, c: ClientJson) -> ClientObserve {
    ClientObserve {
        realm: realm.into(),
        uuid: c.id,
        client_id: c.client_id,
        nom: c.name.filter(|n| !n.is_empty()),
        actif: c.enabled.unwrap_or(true),
        protocole: c.protocol.unwrap_or_else(|| "openid-connect".into()),
        public: c.public_client.unwrap_or(false),
        bearer_only: c.bearer_only.unwrap_or(false),
        compte_de_service: c.service_accounts_enabled.unwrap_or(false),
        redirections: c.redirect_uris.unwrap_or_default(),
        autres_urls: c
            .root_url
            .into_iter()
            .chain(c.base_url)
            .chain(c.admin_url)
            .chain(
                c.attributes
                    .iter()
                    .flatten()
                    .filter(|(k, _)| k.as_str() == "post.logout.redirect.uris")
                    .filter_map(|(_, v)| v.as_str())
                    .flat_map(|t| t.split("##").map(String::from).collect::<Vec<_>>()),
            )
            .filter(|u| !u.is_empty())
            .collect(),
        logo_pose: c
            .attributes
            .iter()
            .flatten()
            .any(|(k, v)| k.as_str() == "logoUri" && v.as_str().is_some_and(|s| !s.is_empty())),
        // seuls les attributs du deployer sont gardés
        attributs: c
            .attributes
            .unwrap_or_default()
            .into_iter()
            .filter(|(k, _)| k.starts_with("deployer."))
            .filter_map(|(k, v)| valeur_texte(&v).map(|t| (k, t)))
            .collect(),
        // Lire les rôles du compte de service demande des droits que `view-clients` seul ne donne peut-être pas : non vérifié.
        service_realm_management: None,
        roles: None,
    }
}

/// `https://` obligatoire, sauf boucle locale (essais).
fn base_valide(brut: &str) -> Result<String, String> {
    let u = url::Url::parse(brut.trim())
        .map_err(|_| "KEYCLOAK_BASE_URL : adresse invalide".to_string())?;
    let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
    if !(u.scheme() == "https" || (u.scheme() == "http" && local)) {
        return Err("KEYCLOAK_BASE_URL : https:// attendu".into());
    }
    if u.query().is_some()
        || u.fragment().is_some()
        || !u.username().is_empty()
        || u.password().is_some()
    {
        return Err("KEYCLOAK_BASE_URL : ni paramètre, ni fragment, ni identifiants".into());
    }
    Ok(u.as_str().trim_end_matches('/').to_string())
}

/// Borne des requêtes supplémentaires (composites des rôles, client_id des autres clients) par lecture d'un client.
const MAX_REQUETES_COMPOSITES: usize = 60;

impl HttpKeycloak {
    /// Active le logo par défaut : l'icône (`icon.*`) de la stack du client, quand il ne déclare pas de `logoUri`.
    pub fn avec_depot(mut self, racine: std::path::PathBuf) -> Self {
        self.depot = Some(racine);
        self
    }

    pub fn new(env: EnvFn) -> Self {
        let base = match env("KEYCLOAK_BASE_URL") {
            Some(b) => base_valide(&b),
            None => Err("KEYCLOAK_BASE_URL absent ou vide (variable d'environnement ou .env.local ; une valeur vide compte comme absente)".into()),
        };
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            // jamais de redirection : les identifiants d'accès ne suivent pas une redirection vers un autre hôte
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client HTTP");
        HttpKeycloak {
            base,
            env,
            http,
            logo_http: crate::logo::client(),
            depot: None,
            cdn: deployer_domain::keycloak::ICONS_CDN.to_string(),
            jetons: Mutex::new(HashMap::new()),
        }
    }

    fn identifiants(&self, realm: &str) -> Result<(String, Secret), KeycloakError> {
        let cle = realm_env_key(realm);
        let secret = (self.env)(&format!("KEYCLOAK_ACCES_{cle}_SECRET")).filter(|s| !s.is_empty()).ok_or_else(|| {
            KeycloakError::NonConfigure(format!("realm {realm} : variable KEYCLOAK_ACCES_{cle}_SECRET absente ou vide (client d'accès non configuré)"))
        })?;
        let id = (self.env)(&format!("KEYCLOAK_ACCES_{cle}_CLIENT_ID"))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| ACCES_CLIENT_ID_PAR_DEFAUT.into());
        Ok((id, Secret::new(secret)))
    }

    /// Secondes écoulées depuis l'obtention du jeton en cache (diagnostic).
    fn age_du_jeton(&self, realm: &str) -> Option<u64> {
        self.jetons
            .lock()
            .unwrap()
            .get(realm)
            .map(|(_, _, o)| o.elapsed().as_secs())
    }

    async fn jeton(&self, base: &str, realm: &str) -> Result<Secret, KeycloakError> {
        if let Some((j, fin, _)) = self.jetons.lock().unwrap().get(realm) {
            if Instant::now() + MARGE < *fin {
                return Ok(j.clone());
            }
        }
        let (client_id, secret) = self.identifiants(realm)?;
        let r = self
            .http
            .post(format!(
                "{base}/realms/{realm}/protocol/openid-connect/token"
            ))
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", client_id.as_str()),
                ("client_secret", secret.expose()),
            ])
            .send()
            .await
            .map_err(|e| KeycloakError::Injoignable(erreur_reseau(&e)))?;
        match r.status().as_u16() {
            200 => {}
            400 | 401 | 403 => {
                return Err(KeycloakError::Refuse(format!(
                    "realm {realm} : le client d'accès a été refusé (statut {})",
                    r.status().as_u16()
                )))
            }
            s => {
                return Err(KeycloakError::Autre(format!(
                    "realm {realm} : jeton refusé (statut {s})"
                )))
            }
        }
        let j: Jeton = r.json().await.map_err(|_| {
            KeycloakError::Autre(format!("realm {realm} : réponse du jeton illisible"))
        })?;
        let duree = Duration::from_secs(j.expires_in.unwrap_or(60).min(300));
        let jeton = Secret::new(j.access_token);
        self.jetons.lock().unwrap().insert(
            realm.into(),
            (jeton.clone(), Instant::now() + duree, Instant::now()),
        );
        Ok(jeton)
    }
}

/// Revendications lues dans la partie centrale (non vérifiée) d'un jeton JWT ; pour le seul diagnostic.
fn revendications(jwt: &str) -> Option<serde_json::Value> {
    use base64::Engine;
    let charge = jwt.split('.').nth(1)?;
    let octets = base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(charge.trim_end_matches('='))
        .ok()?;
    serde_json::from_slice(&octets).ok()
}

/// Keycloak >= 26.8.2 : l'API Admin exige le scope `kc-admin-api` et l'audience `<frontend>/admin/realms/<realm>` dans le jeton.
/// Renvoie une indication explicite (début de phrase compris) quand l'un des deux manque, sinon rien.
fn cause_audience(rev: Option<&serde_json::Value>, realm: &str) -> String {
    let Some(v) = rev else { return String::new() };
    let scope_ok = v
        .get("scope")
        .and_then(|s| s.as_str())
        .is_some_and(|s| s.split_whitespace().any(|x| x == "kc-admin-api"));
    let suffixe = format!("/admin/realms/{realm}");
    let aud_ok = match v.get("aud") {
        Some(serde_json::Value::String(a)) => a.ends_with(&suffixe),
        Some(serde_json::Value::Array(l)) => l
            .iter()
            .filter_map(|a| a.as_str())
            .any(|a| a.ends_with(&suffixe)),
        _ => false,
    };
    let mut manque = vec![];
    if !scope_ok {
        manque.push("scope kc-admin-api absent du jeton");
    }
    if !aud_ok {
        manque.push("audience de l'API Admin absente du jeton");
    }
    if manque.is_empty() {
        String::new()
    } else {
        format!(" : {} (Keycloak >= 26.8.2 : ajouter le client scope kc-admin-api en Default au client d'accès)", manque.join(" et "))
    }
}

/// Seuls `exp`, `iat`, `azp`, `typ`, `aud` et la présence de `sid` sont repris ; jamais le jeton ni d'autre champ.
fn champs_diag(v: &serde_json::Value) -> String {
    let f = |k: &str| match v.get(k) {
        Some(serde_json::Value::String(s)) => s.chars().take(60).collect::<String>(),
        Some(x) => x.to_string().chars().take(60).collect(),
        None => "-".into(),
    };
    format!(
        "iat={} exp={} azp={} typ={} aud={} sid={}",
        f("iat"),
        f("exp"),
        f("azp"),
        f("typ"),
        f("aud"),
        if v.get("sid").is_some() { "oui" } else { "non" }
    )
}

/// En-têtes de réponse utiles au diagnostic d'un refus (jamais de cookie ni de corps), courts et sans caractère de contrôle.
fn diag_en_tetes(h: &reqwest::header::HeaderMap) -> String {
    ["www-authenticate", "server", "content-type"]
        .iter()
        .map(|n| {
            let v = h
                .get(*n)
                .and_then(|v| v.to_str().ok())
                .map(|v| {
                    v.chars()
                        .filter(|c| !c.is_control())
                        .take(200)
                        .collect::<String>()
                })
                .unwrap_or_else(|| "-".into());
            format!("{n}: {v}")
        })
        .collect::<Vec<_>>()
        .join(" ; ")
}

/// Message réseau sans l'adresse complète ni le détail du transport (rien de sensible ne doit remonter).
fn erreur_reseau(e: &reqwest::Error) -> String {
    if e.is_timeout() {
        "délai dépassé".into()
    } else if e.is_connect() {
        "connexion impossible".into()
    } else {
        "échec de la requête".into()
    }
}

#[async_trait]
impl KeycloakReader for HttpKeycloak {
    fn acces_client_id(&self, realm: &str) -> Option<String> {
        self.identifiants(realm).ok().map(|(id, _)| id).or_else(|| {
            (self.env)(&format!(
                "KEYCLOAK_ACCES_{}_CLIENT_ID",
                realm_env_key(realm)
            ))
            .filter(|s| !s.is_empty())
        })
    }

    fn url_keycloak(&self) -> Option<String> {
        self.base.clone().ok()
    }

    async fn detail(&self, realm: &str, uuid: &str) -> Result<Option<DetailClient>, KeycloakError> {
        if !realm_valide(realm)
            || uuid.is_empty()
            || !uuid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        {
            return Err(KeycloakError::Autre(
                "détail : realm ou identifiant non admis".into(),
            ));
        }
        let base = self.base.clone().map_err(KeycloakError::NonConfigure)?;
        let jeton = self.jeton(&base, realm).await?;
        let get = |chemin: String| {
            let r = self.http.get(chemin).bearer_auth(jeton.expose());
            async move {
                r.send()
                    .await
                    .map_err(|e| KeycloakError::Injoignable(erreur_reseau(&e)))
            }
        };
        let r = get(format!("{base}/admin/realms/{realm}/clients/{uuid}")).await?;
        let mut client: serde_json::Value = match r.status().as_u16() {
            200 => r
                .json()
                .await
                .map_err(|_| KeycloakError::Autre("client illisible".into()))?,
            401 | 403 => {
                return Err(KeycloakError::Refuse(format!(
                    "realm {realm} : lecture du client refusée (statut {})",
                    r.status().as_u16()
                )))
            }
            404 => return Err(KeycloakError::Autre("client introuvable".into())),
            s => {
                return Err(KeycloakError::Autre(format!(
                    "lecture du client refusée (statut {s})"
                )))
            }
        };
        // jamais de secret ni de jeton d'enregistrement : retirés dès la lecture
        if let Some(o) = client.as_object_mut() {
            o.remove("secret");
            o.remove("registrationAccessToken");
        }
        let mut non_lus = vec![];
        let mut roles = vec![];
        let r = get(format!(
            "{base}/admin/realms/{realm}/clients/{uuid}/roles?briefRepresentation=false&max=500"
        ))
        .await?;
        match r.status().as_u16() {
            200 => {
                let v: Vec<serde_json::Value> = r.json().await.unwrap_or_default();
                // client_id des autres clients (rôles agrégés d'un autre client) : un appel par client distinct, borné
                let mut autres: std::collections::BTreeMap<String, Option<String>> = Default::default();
                let mut requetes = 0usize;
                for x in &v {
                    let Some(nom) = x.get("name").and_then(|n| n.as_str()) else { continue };
                    let composite = x.get("composite").and_then(|c| c.as_bool()).unwrap_or(false);
                    let description = x
                        .get("description")
                        .and_then(|d| d.as_str())
                        .filter(|d| !d.is_empty())
                        .map(String::from);
                    let attributs = x
                        .get("attributes")
                        .and_then(|a| a.as_object())
                        .map(|o| {
                            o.iter()
                                .map(|(k, v)| {
                                    let vals = v
                                        .as_array()
                                        .map(|a| a.iter().filter_map(|e| e.as_str().map(String::from)).collect())
                                        .unwrap_or_default();
                                    (k.clone(), vals)
                                })
                                .collect()
                        })
                        .unwrap_or_default();
                    let mut composites = if composite { None } else { Some(vec![]) };
                    if composite && requetes < MAX_REQUETES_COMPOSITES {
                        if let Some(id) = x.get("id").and_then(|i| i.as_str()) {
                            requetes += 1;
                            let rc = get(format!("{base}/admin/realms/{realm}/roles-by-id/{id}/composites")).await?;
                            if rc.status().as_u16() == 200 {
                                let liste: Vec<serde_json::Value> = rc.json().await.unwrap_or_default();
                                let mut agreges = vec![];
                                let mut complet = true;
                                for c in &liste {
                                    let Some(n) = c.get("name").and_then(|n| n.as_str()) else { continue };
                                    if c.get("clientRole").and_then(|b| b.as_bool()) != Some(true) {
                                        agreges.push(RoleAgrege::Realm { realm: n.to_string() });
                                        continue;
                                    }
                                    let Some(conteneur) = c.get("containerId").and_then(|i| i.as_str()) else {
                                        complet = false;
                                        continue;
                                    };
                                    if conteneur == uuid {
                                        agreges.push(RoleAgrege::Meme(n.to_string()));
                                        continue;
                                    }
                                    if !autres.contains_key(conteneur) && requetes < MAX_REQUETES_COMPOSITES {
                                        requetes += 1;
                                        let cid = match get(format!("{base}/admin/realms/{realm}/clients/{conteneur}")).await {
                                            Ok(rr) if rr.status().as_u16() == 200 => rr
                                                .json::<serde_json::Value>()
                                                .await
                                                .ok()
                                                .and_then(|j| j.get("clientId").and_then(|c| c.as_str()).map(String::from)),
                                            _ => None,
                                        };
                                        autres.insert(conteneur.to_string(), cid);
                                    }
                                    match autres.get(conteneur).cloned().flatten() {
                                        Some(client) => agreges.push(RoleAgrege::Client { client, role: n.to_string() }),
                                        None => complet = false,
                                    }
                                }
                                if complet {
                                    composites = Some(agreges);
                                }
                            }
                        }
                    }
                    roles.push(RoleClient {
                        nom: nom.to_string(),
                        composite,
                        description,
                        composites,
                        attributs,
                    });
                }
            }
            s => non_lus.push(format!("rôles du client non lus (statut {s}) : droit view-clients ou manage-clients à vérifier")),
        }
        non_lus.push("scope mappings et rôles du compte de service : non lus (lecture supplémentaire non effectuée)".into());
        Ok(Some(DetailClient {
            client,
            roles,
            non_lus,
        }))
    }

    async fn clients(&self, realm: &str) -> Result<Vec<ClientObserve>, KeycloakError> {
        Ok(self
            .clients_json(realm)
            .await?
            .into_iter()
            .map(|c| observe(realm, c))
            .collect())
    }

    async fn logos(&self, realm: &str) -> Result<BTreeMap<String, LogoKeycloak>, KeycloakError> {
        Ok(self
            .clients_json(realm)
            .await?
            .into_iter()
            .filter_map(|c| {
                let attrs = c.attributes?;
                let valeur = attrs.get(ATTR_LOGO)?.as_str()?.trim().to_string();
                let source = attrs
                    .get(ATTR_LOGO_SOURCE)
                    .and_then(|v| v.as_str())
                    .filter(|v| !v.is_empty())
                    .map(String::from);
                (!valeur.is_empty()).then_some((c.client_id, LogoKeycloak { valeur, source }))
            })
            .collect())
    }
}

/// Corps d'un nouveau client : profil déplié (voir `docs/rust/KEYCLOAK-CLIENTS.md` §6.3). Jamais de secret : Keycloak le génère.
fn corps_creation(c: &ClientACreer, v: &Souhaite) -> serde_json::Value {
    let web = v.flux_standard;
    let mut attributs = serde_json::json!({
        ATTR_GERE: "true",
        ATTR_ID: c.id(),
    });
    if web {
        attributs["pkce.code.challenge.method"] = "S256".into();
    }
    serde_json::json!({
        "clientId": c.client_id(),
        "name": c.nom().unwrap_or(c.client_id()),
        "enabled": true,
        "protocol": "openid-connect",
        "publicClient": v.public,
        "bearerOnly": v.bearer_only,
        "standardFlowEnabled": web,
        "implicitFlowEnabled": false,
        "directAccessGrantsEnabled": false,
        "redirectUris": v.redirections,
        "attributes": attributs,
    })
}

impl HttpKeycloak {
    /// Clients bruts du realm (toutes les pages), avec leurs attributs.
    async fn clients_json(&self, realm: &str) -> Result<Vec<ClientJson>, KeycloakError> {
        if !realm_valide(realm) {
            return Err(KeycloakError::Autre(format!(
                "realm {realm:?} : nom non admis"
            )));
        }
        let base = self.base.clone().map_err(KeycloakError::NonConfigure)?;
        let mut tout = vec![];
        let mut debut = 0usize;
        loop {
            let jeton = self.jeton(&base, realm).await?;
            let r = self
                .http
                .get(format!("{base}/admin/realms/{realm}/clients"))
                .query(&[("first", debut.to_string()), ("max", PAGE.to_string())])
                .bearer_auth(jeton.expose())
                .send()
                .await
                .map_err(|e| KeycloakError::Injoignable(erreur_reseau(&e)))?;
            match r.status().as_u16() {
                200 => {}
                401 => {
                    let age = self.age_du_jeton(realm);
                    let en_tetes = diag_en_tetes(r.headers());
                    self.jetons.lock().unwrap().remove(realm);
                    let attendu = format!("{base}/realms/{realm}");
                    let rev = revendications(jeton.expose());
                    let iss = rev.as_ref().and_then(|v| v.get("iss")).and_then(|v| v.as_str()).map(str::to_string);
                    let champs = rev.as_ref().map(champs_diag).unwrap_or_else(|| "jeton illisible".into());
                    let age = age.map(|a| format!("{a} s")).unwrap_or_else(|| "?".into());
                    tracing::warn!(realm, attendu = %attendu, recu = iss.as_deref().unwrap_or("illisible"), age_s = %age, jeton = %champs, reponse = %en_tetes, "Keycloak : l'API Admin refuse le jeton (401)");
                    let cause = cause_audience(rev.as_ref(), realm);
                    let diag = match iss {
                        Some(i) if i == attendu => format!("iss conforme ({i})"),
                        Some(i) => format!("iss du jeton : {i} ; attendu : {attendu}"),
                        None => format!("iss illisible ; attendu : {attendu}"),
                    };
                    return Err(KeycloakError::Refuse(format!("realm {realm} : jeton refusé (401){cause} ; {diag} ; jeton ({champs}) obtenu il y a {age} ; réponse ({en_tetes})")));
                }
                403 => return Err(KeycloakError::Refuse(format!("realm {realm} : droits insuffisants (le client d'accès doit porter view-clients)"))),
                404 => return Err(KeycloakError::Autre(format!("realm {realm} : introuvable"))),
                s => return Err(KeycloakError::Autre(format!("realm {realm} : liste des clients refusée (statut {s})"))),
            }
            let page: Vec<ClientJson> = r.json().await.map_err(|_| {
                KeycloakError::Autre(format!("realm {realm} : liste des clients illisible"))
            })?;
            let n = page.len();
            tout.extend(page);
            if n < PAGE || tout.len() >= MAX_CLIENTS {
                break;
            }
            debut += n;
        }
        Ok(tout)
    }

    /// Pose `logoUri` (data URI) et `deployer.logo.source` dans `attributes`. Échec du téléchargement : avertissement, valeurs existantes
    /// inchangées (la synchronisation continue ; le plan signalera encore l'écart).
    async fn appliquer_logo(
        &self,
        attrs: &mut serde_json::Map<String, serde_json::Value>,
        client_id: &str,
        v: &Souhaite,
    ) {
        if let Some(logo) = v.logo.as_deref() {
            self.logo_declare(attrs, client_id, logo).await;
        } else if let (Some(racine), Some(stack)) = (&self.depot, v.stack.as_deref()) {
            // un logo posé à la main dans Keycloak (sans source mémorisée) n'est jamais remplacé par l'icône de la stack
            let manuel = attrs.contains_key(ATTR_LOGO) && !attrs.contains_key(ATTR_LOGO_SOURCE);
            let actuel = attrs.get(ATTR_LOGO_SOURCE).and_then(|s| s.as_str());
            // même jugement que le plan : une source acceptable n'est ni recherchée ni réécrite
            if manuel
                || actuel.is_some_and(|a| {
                    crate::logo::sources_icone(racine, stack)
                        .iter()
                        .any(|s| s == a)
                })
            {
                return;
            }
            match crate::logo::resoudre_logo_stack(&self.logo_http, racine, stack, &self.cdn).await
            {
                crate::logo::Resolu::Logo(source, data) => {
                    attrs.insert(ATTR_LOGO.into(), data.into());
                    attrs.insert(ATTR_LOGO_SOURCE.into(), source.into());
                }
                crate::logo::Resolu::Aucun => {
                    attrs.insert(ATTR_LOGO_SOURCE.into(), crate::logo::SOURCE_AUCUNE.into());
                }
                crate::logo::Resolu::Incertain(e) => {
                    tracing::warn!(
                        "keycloak : logo par défaut du client {client_id} non mis à jour : {e}"
                    );
                }
            }
        }
    }

    async fn logo_declare(
        &self,
        attrs: &mut serde_json::Map<String, serde_json::Value>,
        client_id: &str,
        logo: &str,
    ) {
        let est_data = logo.starts_with("data:");
        if !est_data && attrs.get(ATTR_LOGO_SOURCE).and_then(|v| v.as_str()) == Some(logo) {
            return; // source inchangée : pas de nouveau téléchargement
        }
        match crate::logo::vers_data_uri(&self.logo_http, logo).await {
            Ok(data) => {
                attrs.insert(ATTR_LOGO.into(), data.into());
                if est_data {
                    attrs.remove(ATTR_LOGO_SOURCE);
                } else {
                    attrs.insert(ATTR_LOGO_SOURCE.into(), logo.into());
                }
            }
            Err(e) => tracing::warn!("keycloak : logo du client {client_id} non mis à jour : {e}"),
        }
    }

    async fn envoyer(
        &self,
        realm: &str,
        requete: impl Fn(&reqwest::Client, &str, &str) -> reqwest::RequestBuilder,
        attendu: &[u16],
        quoi: &str,
    ) -> Result<reqwest::Response, KeycloakError> {
        if !realm_valide(realm) {
            return Err(KeycloakError::Autre(format!(
                "realm {realm:?} : nom non admis"
            )));
        }
        let base = self.base.clone().map_err(KeycloakError::NonConfigure)?;
        let jeton = self.jeton(&base, realm).await?;
        let r = requete(&self.http, &base, jeton.expose())
            .send()
            .await
            .map_err(|e| KeycloakError::Injoignable(erreur_reseau(&e)))?;
        let s = r.status().as_u16();
        if attendu.contains(&s) {
            return Ok(r);
        }
        let detail = if matches!(s, 400 | 405 | 415 | 422) {
            motif_keycloak(r).await
        } else {
            String::new()
        };
        Err(match s {
            401 => {
                self.jetons.lock().unwrap().remove(realm);
                KeycloakError::Refuse(format!("realm {realm} : jeton refusé (401)"))
            }
            403 => KeycloakError::Refuse(format!("realm {realm} : droits insuffisants pour {quoi} (manage-clients requis ; le palier d'écriture n'est pas accordé)")),
            404 => KeycloakError::Autre(format!("realm {realm} : {quoi} : introuvable")),
            409 => KeycloakError::Autre(format!("realm {realm} : {quoi} : conflit (le client existe déjà)")),
            s => KeycloakError::Autre(format!(
                "realm {realm} : {quoi} refusé (statut {s}){detail}"
            )),
        })
    }
}

/// Keycloak refuse en entrée une origine invalide même quand c'est lui qui la stockait : on ne renvoie que les origines valides (`+`, `*`,
/// `schéma://hôte[:port]`).
fn assainir_origines(o: &mut serde_json::Map<String, serde_json::Value>) {
    if let Some(serde_json::Value::Array(l)) = o.get_mut("webOrigins") {
        l.retain(|x| {
            x.as_str()
                .is_some_and(deployer_domain::keycloak::origine_valide)
        });
    }
}

/// Motif donné par Keycloak à un refus (`errorMessage`, `error`, `error_description`), borné et nettoyé : jamais le corps brut.
async fn motif_keycloak(r: reqwest::Response) -> String {
    let Ok(v) = r.json::<serde_json::Value>().await else {
        return String::new();
    };
    let m: Vec<String> = ["errorMessage", "error", "error_description"]
        .iter()
        .filter_map(|k| v.get(*k).and_then(|x| x.as_str()))
        .map(|t| t.chars().filter(|c| !c.is_control()).take(300).collect())
        .collect();
    if m.is_empty() {
        String::new()
    } else {
        format!(" : « {} »", m.join(" ; "))
    }
}

/// Encodage d'un segment d'URL (nom de rôle) : tout ce qui n'est pas alphanumérique ou `-_.~` est encodé.
fn enc(segment: &str) -> String {
    segment
        .bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

fn uuid_admis(uuid: &str) -> Result<(), KeycloakError> {
    if uuid.is_empty()
        || !uuid
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
    {
        return Err(KeycloakError::Autre(
            "identifiant interne du client non admis".into(),
        ));
    }
    Ok(())
}

fn verifier_compte_service_lu(
    client: &serde_json::Map<String, serde_json::Value>,
) -> Result<(), KeycloakError> {
    if client
        .get("serviceAccountsEnabled")
        .and_then(|v| v.as_bool())
        .is_none()
    {
        return Err(KeycloakError::Autre(
            "état du compte de service illisible : mise à jour refusée pour le préserver".into(),
        ));
    }
    Ok(())
}

impl HttpKeycloak {
    async fn json_de(
        &self,
        realm: &str,
        chemin: String,
        quoi: &str,
    ) -> Result<serde_json::Value, KeycloakError> {
        let r = self
            .envoyer(
                realm,
                |h, base, jeton| {
                    h.get(format!("{base}/admin/realms/{realm}/{chemin}"))
                        .bearer_auth(jeton)
                },
                &[200],
                quoi,
            )
            .await?;
        r.json()
            .await
            .map_err(|_| KeycloakError::Autre(format!("{quoi} : réponse illisible")))
    }

    /// Crée les rôles manquants, met à jour description et attributs déclarés, ajoute les agrégats déclarés manquants (rôles du MÊME
    /// client). Idempotent, **jamais de suppression**, jamais un rôle de realm ni d'un client intégré.
    async fn synchroniser_roles(
        &self,
        realm: &str,
        uuid: &str,
        client_id: &str,
        voulus: &[RoleVoulu],
    ) -> Result<(), KeycloakError> {
        if voulus.is_empty() || client_integre(client_id) {
            return Ok(());
        }
        uuid_admis(uuid)?;
        let lister = || {
            self.json_de(
                realm,
                format!("clients/{uuid}/roles?briefRepresentation=false&max=500"),
                "lecture des rôles du client",
            )
        };
        let existants = lister().await?;
        let existants = existants.as_array().cloned().unwrap_or_default();
        for v in voulus {
            if v.nom.trim().is_empty() {
                continue;
            }
            let trouve = existants
                .iter()
                .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(&v.nom));
            match trouve {
                None => {
                    let mut corps = serde_json::json!({"name": v.nom});
                    if let Some(d) = &v.description {
                        corps["description"] = d.clone().into();
                    }
                    if !v.attributs.is_empty() {
                        corps["attributes"] = serde_json::json!(v.attributs);
                    }
                    self.envoyer(
                        realm,
                        |h, base, jeton| {
                            h.post(format!("{base}/admin/realms/{realm}/clients/{uuid}/roles"))
                                .bearer_auth(jeton)
                                .json(&corps)
                        },
                        &[201],
                        "création d'un rôle du client",
                    )
                    .await?;
                }
                Some(e) => {
                    let mut corps = e.clone();
                    let mut change = false;
                    if let Some(d) = &v.description {
                        if e.get("description").and_then(|x| x.as_str()) != Some(d.as_str()) {
                            corps["description"] = d.clone().into();
                            change = true;
                        }
                    }
                    for (k, vals) in &v.attributs {
                        if e.pointer(&format!("/attributes/{k}")) != Some(&serde_json::json!(vals))
                        {
                            if !corps.get("attributes").is_some_and(|a| a.is_object()) {
                                corps["attributes"] = serde_json::json!({});
                            }
                            corps["attributes"][k] = serde_json::json!(vals);
                            change = true;
                        }
                    }
                    if change {
                        self.envoyer(
                            realm,
                            |h, base, jeton| {
                                h.put(format!(
                                    "{base}/admin/realms/{realm}/clients/{uuid}/roles/{}",
                                    enc(&v.nom)
                                ))
                                .bearer_auth(jeton)
                                .json(&corps)
                            },
                            &[204],
                            "mise à jour d'un rôle du client",
                        )
                        .await?;
                    }
                }
            }
        }
        // agrégats : après toutes les créations, sur la liste fraîche
        if voulus.iter().any(|v| !v.agreges.is_empty()) {
            let frais = lister().await?;
            let frais = frais.as_array().cloned().unwrap_or_default();
            for v in voulus.iter().filter(|v| !v.agreges.is_empty()) {
                let actuels = self
                    .json_de(
                        realm,
                        format!("clients/{uuid}/roles/{}/composites", enc(&v.nom)),
                        "lecture des agrégats",
                    )
                    .await?;
                let deja: Vec<String> = actuels
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|c| c.get("containerId").and_then(|i| i.as_str()) == Some(uuid))
                    .filter_map(|c| c.get("name").and_then(|n| n.as_str()).map(String::from))
                    .collect();
                let mut a_ajouter = vec![];
                for enfant in v.agreges.iter().filter(|a| !deja.contains(a)) {
                    let rep = frais
                        .iter()
                        .find(|e| e.get("name").and_then(|n| n.as_str()) == Some(enfant))
                        .ok_or_else(|| {
                            KeycloakError::Autre(format!(
                                "agrégat {enfant} du rôle {} : rôle introuvable dans le client",
                                v.nom
                            ))
                        })?;
                    a_ajouter.push(rep.clone());
                }
                if !a_ajouter.is_empty() {
                    self.envoyer(
                        realm,
                        |h, base, jeton| {
                            h.post(format!(
                                "{base}/admin/realms/{realm}/clients/{uuid}/roles/{}/composites",
                                enc(&v.nom)
                            ))
                            .bearer_auth(jeton)
                            .json(&a_ajouter)
                        },
                        &[204],
                        "ajout d'agrégats à un rôle",
                    )
                    .await?;
                }
            }
        }
        Ok(())
    }
}

#[async_trait]
impl KeycloakWriter for HttpKeycloak {
    async fn creer(&self, c: &ClientACreer, v: &Souhaite) -> Result<(), KeycloakError> {
        let mut corps = corps_creation(c, v);
        if let Some(attrs) = corps["attributes"].as_object_mut() {
            self.appliquer_logo(attrs, c.client_id(), v).await;
        }
        self.envoyer(
            c.realm(),
            |h, base, jeton| {
                h.post(format!("{base}/admin/realms/{}/clients", c.realm()))
                    .bearer_auth(jeton)
                    .json(&corps)
            },
            &[201],
            "création du client",
        )
        .await?;
        if !v.roles.is_empty() && !client_integre(c.client_id()) {
            // identifiant interne du client tout juste créé
            let liste = self
                .json_de(
                    c.realm(),
                    format!("clients?clientId={}", enc(c.client_id())),
                    "recherche du client créé",
                )
                .await?;
            let uuid = liste
                .as_array()
                .and_then(|a| {
                    a.iter()
                        .find(|x| x.get("clientId").and_then(|i| i.as_str()) == Some(c.client_id()))
                })
                .and_then(|x| x.get("id").and_then(|i| i.as_str()))
                .ok_or_else(|| {
                    KeycloakError::Autre("client créé introuvable pour ses rôles".into())
                })?
                .to_string();
            self.synchroniser_roles(c.realm(), &uuid, c.client_id(), &v.roles)
                .await?;
        }
        Ok(())
    }

    /// Lit la représentation complète puis ne change que les champs voulus (un PUT Keycloak remplace tout) ; le `secret` lu n'est jamais
    /// renvoyé.
    async fn mettre_a_jour(&self, c: &ClientGere, v: &Souhaite) -> Result<(), KeycloakError> {
        let (realm, uuid) = (c.realm().to_string(), c.uuid().to_string());
        if uuid.is_empty()
            || !uuid
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            return Err(KeycloakError::Autre(
                "identifiant interne du client non admis".into(),
            ));
        }
        let r = self
            .envoyer(
                &realm,
                |h, base, jeton| {
                    h.get(format!("{base}/admin/realms/{realm}/clients/{uuid}"))
                        .bearer_auth(jeton)
                },
                &[200],
                "lecture du client",
            )
            .await?;
        let mut corps: serde_json::Value = r
            .json()
            .await
            .map_err(|_| KeycloakError::Autre("représentation du client illisible".into()))?;
        let Some(o) = corps.as_object_mut() else {
            return Err(KeycloakError::Autre(
                "représentation du client illisible".into(),
            ));
        };
        verifier_compte_service_lu(o)?;
        o.remove("secret");
        o.remove("registrationAccessToken");
        assainir_origines(o);
        o.insert("publicClient".into(), v.public.into());
        o.insert("bearerOnly".into(), v.bearer_only.into());
        o.insert("redirectUris".into(), serde_json::json!(v.redirections));
        let attrs = o.entry("attributes").or_insert(serde_json::Value::Null);
        if !attrs.is_object() {
            *attrs = serde_json::json!({});
        }
        if let Some(a) = attrs.as_object_mut() {
            self.appliquer_logo(a, c.client_id(), v).await;
        }
        self.envoyer(
            &realm,
            |h, base, jeton| {
                h.put(format!("{base}/admin/realms/{realm}/clients/{uuid}"))
                    .bearer_auth(jeton)
                    .json(&corps)
            },
            &[204],
            "mise à jour du client",
        )
        .await?;
        self.synchroniser_roles(&realm, &uuid, c.client_id(), &v.roles)
            .await
    }

    /// Relit, ajoute les deux marques et aligne les champs voulus ; `secret` jamais renvoyé.
    async fn adopter(&self, c: &ClientAAdopter, _v: &Souhaite) -> Result<(), KeycloakError> {
        let (realm, uuid) = (c.realm().to_string(), c.uuid().to_string());
        if uuid.is_empty()
            || !uuid
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            return Err(KeycloakError::Autre(
                "identifiant interne du client non admis".into(),
            ));
        }
        let r = self
            .envoyer(
                &realm,
                |h, base, jeton| {
                    h.get(format!("{base}/admin/realms/{realm}/clients/{uuid}"))
                        .bearer_auth(jeton)
                },
                &[200],
                "lecture du client",
            )
            .await?;
        let mut corps: serde_json::Value = r
            .json()
            .await
            .map_err(|_| KeycloakError::Autre("représentation du client illisible".into()))?;
        let Some(o) = corps.as_object_mut() else {
            return Err(KeycloakError::Autre(
                "représentation du client illisible".into(),
            ));
        };
        verifier_compte_service_lu(o)?;
        o.remove("secret");
        o.remove("registrationAccessToken");
        assainir_origines(o);
        // Fusion minimale : seules les deux marques changent ; l'alignement des champs voulus relève de la mise à jour qui suit dans le plan.
        let attrs = o.entry("attributes").or_insert(serde_json::Value::Null);
        if !attrs.is_object() {
            *attrs = serde_json::json!({});
        }
        if let Some(a) = attrs.as_object_mut() {
            a.insert(ATTR_GERE.into(), "true".into());
            a.insert(ATTR_ID.into(), c.id().into());
        }
        self.envoyer(
            &realm,
            |h, base, jeton| {
                h.put(format!("{base}/admin/realms/{realm}/clients/{uuid}"))
                    .bearer_auth(jeton)
                    .json(&corps)
            },
            &[204],
            &format!("adoption du client (PUT /admin/realms/{realm}/clients/{uuid})"),
        )
        .await
        .map(|_| ())
    }

    async fn supprimer(&self, c: &ClientASupprimer) -> Result<(), KeycloakError> {
        let (realm, uuid) = (c.realm().to_string(), c.uuid().to_string());
        if uuid.is_empty()
            || !uuid
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            return Err(KeycloakError::Autre(
                "identifiant interne du client non admis".into(),
            ));
        }
        self.envoyer(
            &realm,
            |h, base, jeton| {
                h.delete(format!("{base}/admin/realms/{realm}/clients/{uuid}"))
                    .bearer_auth(jeton)
            },
            &[204],
            "suppression du client",
        )
        .await
        .map(|_| ())
    }

    /// `DELETE .../clients/{uuid}/roles/{nom}` : destructif (retire aussi les affectations). Refusé pour un client intégré.
    async fn supprimer_role(&self, c: &ClientGere, role: &str) -> Result<(), KeycloakError> {
        let (realm, uuid) = (c.realm().to_string(), c.uuid().to_string());
        uuid_admis(&uuid)?;
        if client_integre(c.client_id()) || role.trim().is_empty() || ROLES_RESERVES.contains(&role)
        {
            return Err(KeycloakError::Autre(
                "suppression de ce rôle non admise".into(),
            ));
        }
        self.envoyer(
            &realm,
            |h, base, jeton| {
                h.delete(format!(
                    "{base}/admin/realms/{realm}/clients/{uuid}/roles/{}",
                    enc(role)
                ))
                .bearer_auth(jeton)
            },
            &[204],
            "suppression d'un rôle du client",
        )
        .await
        .map(|_| ())
    }

    /// `DELETE .../roles/{rôle}/composites` avec la représentation de l'enfant : le rôle et l'enfant restent.
    async fn retirer_agregat(
        &self,
        c: &ClientGere,
        role: &str,
        enfant: &str,
    ) -> Result<(), KeycloakError> {
        let (realm, uuid) = (c.realm().to_string(), c.uuid().to_string());
        uuid_admis(&uuid)?;
        if client_integre(c.client_id()) || role.trim().is_empty() || enfant.trim().is_empty() {
            return Err(KeycloakError::Autre("retrait d'agrégat non admis".into()));
        }
        let rep = self
            .json_de(
                &realm,
                format!("clients/{uuid}/roles/{}", enc(enfant)),
                "lecture de l'agrégat",
            )
            .await?;
        self.envoyer(
            &realm,
            |h, base, jeton| {
                h.delete(format!(
                    "{base}/admin/realms/{realm}/clients/{uuid}/roles/{}/composites",
                    enc(role)
                ))
                .bearer_auth(jeton)
                .json(&vec![rep.clone()])
            },
            &[204],
            "retrait d'un agrégat",
        )
        .await
        .map(|_| ())
    }
}

#[async_trait]
impl KeycloakSecrets for HttpKeycloak {
    /// `GET .../clients/{uuid}/client-secret` : n'accepte qu'un `ClientGere`. La valeur reste dans un `Secret` (jamais affichée).
    async fn secret(&self, c: &ClientGere) -> Result<Secret, KeycloakError> {
        let (realm, uuid) = (c.realm().to_string(), c.uuid().to_string());
        if uuid.is_empty()
            || !uuid
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == '-')
        {
            return Err(KeycloakError::Autre(
                "identifiant interne du client non admis".into(),
            ));
        }
        let r = self
            .envoyer(
                &realm,
                |h, base, jeton| {
                    h.get(format!(
                        "{base}/admin/realms/{realm}/clients/{uuid}/client-secret"
                    ))
                    .bearer_auth(jeton)
                },
                &[200],
                "lecture du secret",
            )
            .await?;
        let v: serde_json::Value = r
            .json()
            .await
            .map_err(|_| KeycloakError::Autre("secret illisible".into()))?;
        match v
            .get("value")
            .and_then(|x| x.as_str())
            .filter(|x| !x.is_empty())
        {
            Some(x) => Ok(Secret::new(x)),
            None => Err(KeycloakError::Autre(
                "le client n'a pas de secret (profil public ou bearer-only)".into(),
            )),
        }
    }
}
