//! Administration HTTP des **rôles du client deployer** dans le realm dédié (DROITS-PERIMETRES.md §6.4).
//!
//! Compte de service dédié (`client_credentials`) ; chaque appel redemande un jeton court (le volume est celui d'un démarrage).
//! Le client cible est identifié par son `clientId` exact : un client absent ou ambigu refuse toute écriture. Aucune redirection
//! n'est suivie et aucun secret ni jeton n'est journalisé ni renvoyé dans une erreur.

use async_trait::async_trait;
use deployer_application::access_sync::{RoleAdmin, RoleInventory, SyncError};
use deployer_domain::access::catalog::{RemoteRole, RoleSpec};
use serde::Deserialize;
use std::sync::Mutex;
use std::time::Duration;

/// Taille de page et plafond de pages : au-delà, l'inventaire est déclaré incomplet (donc aucune suppression).
const PAGE: usize = 100;
const MAX_PAGES: usize = 20;

#[derive(Clone)]
pub struct RolesConfig {
    /// `https://<keycloak>` (HTTP accepté seulement en boucle locale).
    pub base: String,
    pub realm: String,
    /// `clientId` du client dont les rôles sont les permissions (`deployer`).
    pub target_client_id: String,
    /// Compte de service d'administration des rôles.
    pub service_client_id: String,
    pub service_secret: String,
}

impl std::fmt::Debug for RolesConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RolesConfig")
            .field("base", &self.base)
            .field("realm", &self.realm)
            .field("target_client_id", &self.target_client_id)
            .finish_non_exhaustive()
    }
}

pub struct HttpRoleAdmin {
    cfg: RolesConfig,
    http: reqwest::Client,
    /// Identifiant interne du client cible, fixé par `verify_target`.
    target: Mutex<Option<String>>,
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ClientJson {
    id: String,
    client_id: String,
}

#[derive(Deserialize)]
struct RoleJson {
    name: String,
    #[serde(default)]
    description: Option<String>,
}

fn err(msg: impl Into<String>) -> SyncError {
    SyncError(msg.into())
}

impl HttpRoleAdmin {
    pub fn new(cfg: RolesConfig) -> Result<Self, String> {
        let u =
            url::Url::parse(&cfg.base).map_err(|_| "adresse de Keycloak invalide".to_string())?;
        let local = matches!(u.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        if !(u.scheme() == "https" || (u.scheme() == "http" && local)) {
            return Err("https:// attendu pour Keycloak".into());
        }
        if cfg.realm.is_empty() || cfg.target_client_id.is_empty() || cfg.service_secret.is_empty()
        {
            return Err("realm, client cible et secret du compte de service requis".into());
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            cfg,
            http,
            target: Mutex::new(None),
        })
    }

    pub(crate) fn url(&self, segments: &[&str]) -> Result<url::Url, SyncError> {
        let mut u = url::Url::parse(&self.cfg.base).map_err(|_| err("adresse invalide"))?;
        u.path_segments_mut()
            .map_err(|_| err("adresse invalide"))?
            .pop_if_empty()
            .extend(segments);
        Ok(u)
    }

    pub(crate) async fn token(&self) -> Result<String, SyncError> {
        let u = self.url(&[
            "realms",
            &self.cfg.realm,
            "protocol",
            "openid-connect",
            "token",
        ])?;
        let r = self
            .http
            .post(u)
            .form(&[
                ("grant_type", "client_credentials"),
                ("client_id", self.cfg.service_client_id.as_str()),
                ("client_secret", self.cfg.service_secret.as_str()),
            ])
            .send()
            .await
            .map_err(|e| err(format!("jeton : {}", e.without_url())))?;
        if !r.status().is_success() {
            return Err(err(format!("jeton : HTTP {}", r.status().as_u16())));
        }
        Ok(r.json::<Token>()
            .await
            .map_err(|_| err("jeton illisible"))?
            .access_token)
    }

    pub(crate) fn target_id(&self) -> Result<String, SyncError> {
        self.target
            .lock()
            .unwrap()
            .clone()
            .ok_or_else(|| err("client cible non vérifié"))
    }

    async fn roles_url(&self, tail: &[&str]) -> Result<url::Url, SyncError> {
        let id = self.target_id()?;
        let mut seg = vec![
            "admin",
            "realms",
            self.cfg.realm.as_str(),
            "clients",
            id.as_str(),
            "roles",
        ];
        seg.extend(tail);
        self.url(&seg)
    }

    pub(crate) async fn check(
        r: reqwest::Response,
        what: &str,
    ) -> Result<reqwest::Response, SyncError> {
        if r.status().is_success() {
            Ok(r)
        } else {
            Err(err(format!("{what} : HTTP {}", r.status().as_u16())))
        }
    }
}

#[async_trait]
impl RoleAdmin for HttpRoleAdmin {
    async fn verify_target(&self) -> Result<(), SyncError> {
        let token = self.token().await?;
        let mut u = self.url(&["admin", "realms", &self.cfg.realm, "clients"])?;
        u.query_pairs_mut()
            .append_pair("clientId", &self.cfg.target_client_id)
            .append_pair("max", "5");
        let r = self
            .http
            .get(u)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| err(format!("clients : {}", e.without_url())))?;
        let list: Vec<ClientJson> = Self::check(r, "clients")
            .await?
            .json()
            .await
            .map_err(|_| err("clients illisibles"))?;
        // `clientId` filtre par correspondance exacte, mais on revérifie l'identité : jamais un client voisin.
        let mut exact = list
            .into_iter()
            .filter(|c| c.client_id == self.cfg.target_client_id);
        match (exact.next(), exact.next()) {
            (Some(c), None) => {
                *self.target.lock().unwrap() = Some(c.id);
                Ok(())
            }
            (None, _) => Err(err("client cible introuvable dans le realm")),
            _ => Err(err("client cible ambigu dans le realm")),
        }
    }

    async fn list_roles(&self) -> Result<RoleInventory, SyncError> {
        let token = self.token().await?;
        let mut roles = Vec::new();
        for page in 0..MAX_PAGES {
            let mut u = self.roles_url(&[]).await?;
            u.query_pairs_mut()
                .append_pair("first", &(page * PAGE).to_string())
                .append_pair("max", &PAGE.to_string());
            let r = self
                .http
                .get(u)
                .bearer_auth(&token)
                .send()
                .await
                .map_err(|e| err(format!("rôles : {}", e.without_url())))?;
            let got: Vec<RoleJson> = Self::check(r, "rôles")
                .await?
                .json()
                .await
                .map_err(|_| err("rôles illisibles"))?;
            let n = got.len();
            roles.extend(got.into_iter().map(|r| RemoteRole {
                name: r.name,
                description: r.description,
            }));
            if n < PAGE {
                return Ok(RoleInventory {
                    roles,
                    complete: true,
                });
            }
        }
        // Plafond atteint : inventaire peut-être incomplet, donc aucune suppression ne sera déduite.
        Ok(RoleInventory {
            roles,
            complete: false,
        })
    }

    async fn create_role(&self, spec: &RoleSpec) -> Result<(), SyncError> {
        let token = self.token().await?;
        let u = self.roles_url(&[]).await?;
        let r = self
            .http
            .post(u)
            .bearer_auth(&token)
            .json(&serde_json::json!({"name": spec.name, "description": spec.description}))
            .send()
            .await
            .map_err(|e| err(format!("création : {}", e.without_url())))?;
        Self::check(r, "création").await.map(|_| ())
    }

    async fn update_description(&self, name: &str, description: &str) -> Result<(), SyncError> {
        let token = self.token().await?;
        let u = self.roles_url(&[name]).await?;
        let r = self
            .http
            .get(u.clone())
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| err(format!("lecture : {}", e.without_url())))?;
        let mut role: serde_json::Value = Self::check(r, "lecture")
            .await?
            .json()
            .await
            .map_err(|_| err("rôle illisible"))?;
        role["description"] = serde_json::Value::String(description.into());
        let r = self
            .http
            .put(u)
            .bearer_auth(&token)
            .json(&role)
            .send()
            .await
            .map_err(|e| err(format!("mise à jour : {}", e.without_url())))?;
        Self::check(r, "mise à jour").await.map(|_| ())
    }

    async fn delete_role(&self, name: &str) -> Result<(), SyncError> {
        let token = self.token().await?;
        let u = self.roles_url(&[name]).await?;
        let r = self
            .http
            .delete(u)
            .bearer_auth(&token)
            .send()
            .await
            .map_err(|e| err(format!("suppression : {}", e.without_url())))?;
        Self::check(r, "suppression").await.map(|_| ())
    }
}
