//! Administration HTTP des **groupes de droits périmétrés** du realm dédié (DROITS-PERIMETRES.md §6.2, §6.4).
//!
//! Un groupe géré est un groupe de premier niveau portant l'attribut `perimetre` (une seule valeur valide : nom de stack ou `tous`)
//! et dont les rôles de client **directs** (client deployer) sont ses permissions. Les autres groupes (globaux, sous-groupes,
//! sans attribut) sont ignorés et jamais modifiés. Toute lecture incomplète fait échouer l'opération : aucune décision sur un
//! état partiel. Aucune redirection n'est suivie ; aucun secret ni jeton n'est journalisé.

use crate::keycloak_roles_http::{HttpRoleAdmin, RolesConfig};
use async_trait::async_trait;
use deployer_application::access_admin::{AdminError, GroupAdmin, UserRef};
use deployer_application::access_sync::{DefaultGroupAdmin, DefaultInventory, SyncError};
use deployer_domain::access::defaults::{DefaultGroup, ATTR_DEFAULT, ATTR_UNIVERSAL};
use deployer_domain::access::delegation::{Change, ManagedGroup};
use deployer_domain::access::{Permission, Scope};
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;

/// Plafond de lecture : au-delà, l'état est déclaré incomplet.
const MAX_GROUPS: usize = 500;
const MAX_MEMBERS: usize = 1000;

#[derive(Deserialize)]
struct GroupJson {
    id: String,
    name: String,
    #[serde(default)]
    attributes: std::collections::BTreeMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct RoleRep {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct UserJson {
    id: String,
    #[serde(default)]
    username: Option<String>,
    #[serde(default, rename = "firstName")]
    first_name: Option<String>,
    #[serde(default, rename = "lastName")]
    last_name: Option<String>,
}

pub struct HttpGroupAdmin {
    inner: HttpRoleAdmin,
    http: reqwest::Client,
    realm: String,
}

fn err(m: impl Into<String>) -> AdminError {
    AdminError(m.into())
}

fn se(e: deployer_application::access_sync::SyncError) -> AdminError {
    AdminError(e.0)
}

/// Valeur d'attribut `perimetre` valide et unique, sinon `None` (groupe non géré).
fn scope_of(g: &GroupJson) -> Option<Scope> {
    match g.attributes.get("perimetre").map(Vec::as_slice) {
        Some([one]) => Scope::parse(one),
        _ => None,
    }
}

impl HttpGroupAdmin {
    pub fn new(cfg: RolesConfig) -> Result<Self, String> {
        let realm = cfg.realm.clone();
        let inner = HttpRoleAdmin::new(cfg)?;
        let http = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self { inner, http, realm })
    }

    /// Jeton + client cible vérifié ; renvoie (jeton, uuid du client).
    async fn session(&self) -> Result<(String, String), AdminError> {
        use deployer_application::access_sync::RoleAdmin;
        self.inner.verify_target().await.map_err(se)?;
        let token = self.inner.token().await.map_err(se)?;
        Ok((token, self.inner.target_id().map_err(se)?))
    }

    fn u(&self, seg: &[&str]) -> Result<url::Url, AdminError> {
        let mut all = vec!["admin", "realms", self.realm.as_str()];
        all.extend(seg);
        self.inner.url(&all).map_err(se)
    }

    async fn get<T: serde::de::DeserializeOwned>(
        &self,
        token: &str,
        u: url::Url,
        what: &str,
    ) -> Result<T, AdminError> {
        let r = self
            .http
            .get(u)
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| err(format!("{what} : {}", e.without_url())))?;
        HttpRoleAdmin::check(r, what)
            .await
            .map_err(se)?
            .json()
            .await
            .map_err(|_| err(format!("{what} illisible")))
    }

    async fn send(
        &self,
        rb: reqwest::RequestBuilder,
        token: &str,
        what: &str,
    ) -> Result<reqwest::Response, AdminError> {
        let r = rb
            .bearer_auth(token)
            .send()
            .await
            .map_err(|e| err(format!("{what} : {}", e.without_url())))?;
        HttpRoleAdmin::check(r, what).await.map_err(se)
    }

    async fn role_reps(
        &self,
        token: &str,
        client: &str,
        perms: &BTreeSet<Permission>,
    ) -> Result<Vec<Value>, AdminError> {
        let mut out = vec![];
        for p in perms {
            let u = self.u(&["clients", client, "roles", p.as_str()])?;
            let r: RoleRep = self.get(token, u, "rôle").await?;
            out.push(json!({"id": r.id, "name": r.name}));
        }
        Ok(out)
    }

    async fn group_perms(
        &self,
        token: &str,
        client: &str,
        gid: &str,
    ) -> Result<BTreeSet<Permission>, AdminError> {
        let u = self.u(&["groups", gid, "role-mappings", "clients", client])?;
        let roles: Vec<RoleRep> = self.get(token, u, "rôles du groupe").await?;
        // Un rôle inconnu du catalogue n'est pas une permission : ignoré (le deployer ne l'accorde jamais).
        Ok(roles
            .iter()
            .filter_map(|r| Permission::parse(&r.name))
            .collect())
    }

    async fn set_perms(
        &self,
        token: &str,
        client: &str,
        gid: &str,
        want: &BTreeSet<Permission>,
    ) -> Result<(), AdminError> {
        let have = self.group_perms(token, client, gid).await?;
        let add: BTreeSet<Permission> = want.difference(&have).copied().collect();
        let del: BTreeSet<Permission> = have.difference(want).copied().collect();
        let u = self.u(&["groups", gid, "role-mappings", "clients", client])?;
        if !add.is_empty() {
            let body = self.role_reps(token, client, &add).await?;
            self.send(
                self.http.post(u.clone()).json(&body),
                token,
                "ajout de rôles",
            )
            .await?;
        }
        if !del.is_empty() {
            let body = self.role_reps(token, client, &del).await?;
            self.send(self.http.delete(u).json(&body), token, "retrait de rôles")
                .await?;
        }
        Ok(())
    }
}

#[async_trait]
impl GroupAdmin for HttpGroupAdmin {
    async fn list_groups(&self) -> Result<Vec<ManagedGroup>, AdminError> {
        let (token, client) = self.session().await?;
        let mut u = self.u(&["groups"])?;
        u.query_pairs_mut()
            .append_pair("briefRepresentation", "false")
            .append_pair("first", "0")
            .append_pair("max", &(MAX_GROUPS + 1).to_string());
        let groups: Vec<GroupJson> = self.get(&token, u, "groupes").await?;
        if groups.len() > MAX_GROUPS {
            return Err(err("trop de groupes : lecture incomplète"));
        }
        let mut out = vec![];
        for g in groups {
            let Some(scope) = scope_of(&g) else { continue };
            let permissions = self.group_perms(&token, &client, &g.id).await?;
            let mut mu = self.u(&["groups", &g.id, "members"])?;
            mu.query_pairs_mut()
                .append_pair("first", "0")
                .append_pair("max", &(MAX_MEMBERS + 1).to_string());
            let members: Vec<UserJson> = self.get(&token, mu, "membres").await?;
            if members.len() > MAX_MEMBERS {
                return Err(err("trop de membres : lecture incomplète"));
            }
            out.push(ManagedGroup {
                id: g.id,
                name: g.name,
                scope,
                permissions,
                members: members.into_iter().map(|m| m.id).collect(),
            });
        }
        Ok(out)
    }

    async fn apply(&self, change: &Change) -> Result<Option<String>, AdminError> {
        let (token, client) = self.session().await?;
        match change {
            Change::Create {
                name,
                scope,
                permissions,
            } => {
                let body = json!({"name": name, "attributes": {"perimetre": [scope.as_str()]}});
                let r = self
                    .send(
                        self.http.post(self.u(&["groups"])?).json(&body),
                        &token,
                        "création du groupe",
                    )
                    .await?;
                let id = r
                    .headers()
                    .get("location")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|l| l.rsplit('/').next())
                    .filter(|s| !s.is_empty())
                    .ok_or_else(|| err("identifiant du groupe créé absent"))?
                    .to_string();
                if let Err(e) = self.set_perms(&token, &client, &id, permissions).await {
                    // Groupe créé sans ses rôles : on le retire plutôt que de le laisser à moitié configuré.
                    let _ = self
                        .send(
                            self.http.delete(self.u(&["groups", &id])?),
                            &token,
                            "nettoyage",
                        )
                        .await;
                    return Err(e);
                }
                Ok(Some(id))
            }
            Change::Update {
                id,
                name,
                scope,
                permissions,
            } => {
                let u = self.u(&["groups", id])?;
                let mut g: Value = self.get(&token, u.clone(), "groupe").await?;
                if let Some(n) = name {
                    g["name"] = json!(n);
                }
                if let Some(s) = scope {
                    g["attributes"]["perimetre"] = json!([s.as_str()]);
                }
                self.send(self.http.put(u).json(&g), &token, "mise à jour du groupe")
                    .await?;
                if let Some(p) = permissions {
                    self.set_perms(&token, &client, id, p).await?;
                }
                Ok(None)
            }
            Change::Delete { id } => {
                self.send(
                    self.http.delete(self.u(&["groups", id])?),
                    &token,
                    "suppression du groupe",
                )
                .await?;
                Ok(None)
            }
            Change::AddMember { id, subject } => {
                self.send(
                    self.http.put(self.u(&["users", subject, "groups", id])?),
                    &token,
                    "ajout du membre",
                )
                .await?;
                Ok(None)
            }
            Change::RemoveMember { id, subject } => {
                self.send(
                    self.http.delete(self.u(&["users", subject, "groups", id])?),
                    &token,
                    "retrait du membre",
                )
                .await?;
                Ok(None)
            }
        }
    }

    async fn search_users(&self, query: &str) -> Result<Vec<UserRef>, AdminError> {
        let q = query.trim();
        if q.chars().count() < 2 || q.chars().count() > 64 {
            return Ok(vec![]);
        }
        let (token, _) = self.session().await?;
        let mut u = self.u(&["users"])?;
        u.query_pairs_mut()
            .append_pair("search", q)
            .append_pair("max", "20")
            .append_pair("briefRepresentation", "true");
        let users: Vec<UserJson> = self.get(&token, u, "utilisateurs").await?;
        Ok(users
            .into_iter()
            .map(|u| {
                let full = [u.first_name.as_deref(), u.last_name.as_deref()]
                    .into_iter()
                    .flatten()
                    .collect::<Vec<_>>()
                    .join(" ");
                let full = full.trim().to_string();
                UserRef {
                    name: if full.is_empty() {
                        u.username.unwrap_or_default()
                    } else {
                        full
                    },
                    subject: u.id,
                }
            })
            .collect())
    }
}

fn sync_err(e: AdminError) -> SyncError {
    SyncError(e.0)
}

/// Groupes par défaut : reconnus par l'attribut `deployer_default` (jamais par le nom), créés une seule fois, jamais modifiés.
#[async_trait]
impl DefaultGroupAdmin for HttpGroupAdmin {
    async fn inventory(&self) -> Result<DefaultInventory, SyncError> {
        let (token, _) = self.session().await.map_err(sync_err)?;
        let mut u = self.u(&["groups"]).map_err(sync_err)?;
        u.query_pairs_mut()
            .append_pair("briefRepresentation", "false")
            .append_pair("first", "0")
            .append_pair("max", &(MAX_GROUPS + 1).to_string());
        let groups: Vec<GroupJson> = self.get(&token, u, "groupes").await.map_err(sync_err)?;
        if groups.len() > MAX_GROUPS {
            return Err(SyncError("trop de groupes : lecture incomplète".into()));
        }
        let mut inv = DefaultInventory::default();
        for g in groups {
            if let Some([key]) = g.attributes.get(ATTR_DEFAULT).map(Vec::as_slice) {
                inv.keys.insert(key.clone());
            }
            inv.names.insert(g.name);
        }
        Ok(inv)
    }

    async fn create(&self, group: &DefaultGroup) -> Result<(), SyncError> {
        let (token, client) = self.session().await.map_err(sync_err)?;
        let body = json!({"name": group.name, "attributes": {
            ATTR_DEFAULT: [group.key], ATTR_UNIVERSAL: ["true"]}});
        let r = self
            .send(
                self.http
                    .post(self.u(&["groups"]).map_err(sync_err)?)
                    .json(&body),
                &token,
                "création du groupe par défaut",
            )
            .await
            .map_err(sync_err)?;
        let id = r
            .headers()
            .get("location")
            .and_then(|v| v.to_str().ok())
            .and_then(|l| l.rsplit('/').next())
            .filter(|s| !s.is_empty())
            .ok_or_else(|| SyncError("identifiant du groupe créé absent".into()))?
            .to_string();
        if let Err(e) = self
            .set_perms(&token, &client, &id, &group.permissions)
            .await
        {
            // Jamais de groupe par défaut à moitié configuré : retiré, il sera recréé complet au prochain démarrage.
            if let Ok(u) = self.u(&["groups", &id]) {
                let _ = self.send(self.http.delete(u), &token, "nettoyage").await;
            }
            return Err(sync_err(e));
        }
        Ok(())
    }
}
