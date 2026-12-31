//! Client Coolify du proxy de déploiement : une variable, un déploiement, son état, la santé.
//! Le jeton n'apparaît dans aucune erreur ni aucun journal.

use crate::coolify_http::normalize_base;
use async_trait::async_trait;
use deployer_application::backups::variables::{CoolifyVariableSource, RawVariable};
use deployer_application::deploy::{CoolifyDeployer, CoolifyDeployment, CoolifyError};
use serde::Deserialize;
use std::time::Duration;

/// Route des variables d'une application ; surchargeable par `DEPLOY_COOLIFY_ENVS_PATH`.
pub const DEFAULT_ENVS_PATH: &str = "/api/v1/applications/{uuid}/envs";

pub struct HttpCoolifyDeployer {
    base: String,
    token: String,
    envs_path: String,
    http: reqwest::Client,
}

/// Échappement d'un segment de chemin (tout sauf les caractères non réservés).
fn path_escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

#[derive(Deserialize)]
struct EnvVar {
    key: String,
    #[serde(default)]
    value: Option<String>,
    #[serde(default)]
    is_preview: bool,
    /// Valeur résolue par Coolify (variables partagées remplacées) ; vide selon les versions.
    #[serde(default)]
    real_value: Option<String>,
    #[serde(default)]
    is_literal: bool,
    #[serde(default)]
    is_multiline: bool,
}

/// Seul le champ `message` d'un corps d'erreur JSON est repris (200 caractères au plus) : jamais d'en-tête ni de jeton.
fn coolify_message(body: &[u8]) -> String {
    #[derive(Deserialize)]
    struct M {
        #[serde(default)]
        message: String,
    }
    let Ok(m) = serde_json::from_slice::<M>(body) else {
        return String::new();
    };
    let flat = m.message.split_whitespace().collect::<Vec<_>>().join(" ");
    if flat.chars().count() > 200 {
        format!("{}…", flat.chars().take(200).collect::<String>())
    } else {
        flat
    }
}

impl HttpCoolifyDeployer {
    pub fn new(base: &str, token: &str, envs_path: &str) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .expect("client HTTP");
        Self {
            base: normalize_base(base),
            token: token.into(),
            envs_path: envs_path.into(),
            http,
        }
    }

    /// Hôte de l'URL Coolify (jamais le jeton), pour les journaux.
    pub fn host(&self) -> String {
        url::Url::parse(&self.base)
            .ok()
            .and_then(|u| u.host_str().map(String::from))
            .unwrap_or_else(|| "(URL illisible)".into())
    }

    pub fn base(&self) -> &str {
        &self.base
    }

    pub fn envs_path_for(&self, uuid: &str) -> String {
        self.envs_path.replace("{uuid}", &path_escape(uuid))
    }

    pub(crate) async fn call(
        &self,
        op: &str,
        method: reqwest::Method,
        path: &str,
        body: Option<serde_json::Value>,
    ) -> Result<Vec<u8>, CoolifyError> {
        let clean = path.split('?').next().unwrap_or(path).to_string();
        let mut req = self
            .http
            .request(method.clone(), format!("{}{}", self.base, path))
            .bearer_auth(&self.token)
            .header("Accept", "application/json");
        if let Some(b) = body {
            req = req.json(&b);
        }
        let resp = req.send().await.map_err(|e| {
            if e.is_timeout() {
                CoolifyError::Timeout
            } else {
                CoolifyError::Unavailable(format!(
                    "{op}: {method} {clean}: réseau ({})",
                    crate::backup_http::cause(e)
                ))
            }
        })?;
        let code = resp.status().as_u16();
        let data =
            resp.bytes().await.map(|b| b.to_vec()).map_err(|_| {
                CoolifyError::Unavailable(format!("{op}: {method} {clean}: réseau"))
            })?;
        if code >= 500 {
            return Err(CoolifyError::Unavailable(format!(
                "{op}: {method} {clean}: HTTP {code}"
            )));
        }
        if code >= 300 {
            return Err(CoolifyError::Http {
                code,
                op: op.into(),
                method: method.to_string(),
                path: clean,
                message: coolify_message(&data),
            });
        }
        Ok(data)
    }

    async fn call_json<T: serde::de::DeserializeOwned>(
        &self,
        op: &str,
        method: reqwest::Method,
        path: &str,
    ) -> Result<T, CoolifyError> {
        let data = self.call(op, method, path, None).await?;
        serde_json::from_slice(&data)
            .map_err(|_| CoolifyError::Other(format!("{op}: réponse illisible")))
    }
}

impl HttpCoolifyDeployer {
    /// L'API documentée actuelle est `POST /api/v1/deploy?uuid=…` ; les versions plus anciennes n'acceptent que GET :
    /// repli sur GET si POST est refusé (404/405). `force=true` : reconstruction et recréation des conteneurs.
    pub async fn deploy_force(&self, uuid: &str, force: bool) -> Result<String, CoolifyError> {
        #[derive(Deserialize)]
        struct Item {
            #[serde(default)]
            deployment_uuid: String,
            #[serde(default)]
            resource_uuid: String,
        }
        #[derive(Deserialize)]
        struct Reply {
            #[serde(default)]
            deployments: Vec<Item>,
        }
        let q: String = url::form_urlencoded::byte_serialize(uuid.as_bytes()).collect();
        let path = format!("/api/v1/deploy?uuid={q}&force={force}");
        let mut data = self
            .call("déclenchement", reqwest::Method::POST, &path, None)
            .await;
        if matches!(
            &data,
            Err(CoolifyError::Http {
                code: 404 | 405,
                ..
            })
        ) {
            data = self
                .call("déclenchement", reqwest::Method::GET, &path, None)
                .await;
        }
        let reply: Reply = serde_json::from_slice(&data?)
            .map_err(|_| CoolifyError::Other("déclenchement: réponse illisible".into()))?;
        reply
            .deployments
            .into_iter()
            .find(|d| {
                !d.deployment_uuid.is_empty()
                    && (d.resource_uuid.is_empty() || d.resource_uuid == uuid)
            })
            .map(|d| d.deployment_uuid)
            .ok_or_else(|| CoolifyError::Other("déploiement non créé".into()))
    }
}

#[async_trait]
impl CoolifyDeployer for HttpCoolifyDeployer {
    async fn get_env(&self, uuid: &str, name: &str) -> Result<Option<String>, CoolifyError> {
        let list: Vec<EnvVar> = self
            .call_json(
                "lecture variable",
                reqwest::Method::GET,
                &self.envs_path_for(uuid),
            )
            .await?;
        Ok(list
            .into_iter()
            .find(|e| e.key == name && !e.is_preview)
            .map(|e| e.value.unwrap_or_default()))
    }

    async fn set_env(
        &self,
        uuid: &str,
        name: &str,
        value: &str,
        exists: bool,
    ) -> Result<(), CoolifyError> {
        let method = if exists {
            reqwest::Method::PATCH
        } else {
            reqwest::Method::POST
        };
        let body = serde_json::json!({"key": name, "value": value, "is_preview": false});
        self.call(
            "écriture variable",
            method,
            &self.envs_path_for(uuid),
            Some(body),
        )
        .await
        .map(|_| ())
    }

    async fn deploy(&self, uuid: &str) -> Result<String, CoolifyError> {
        self.deploy_force(uuid, false).await
    }

    async fn deployment(&self, deploy_uuid: &str) -> Result<CoolifyDeployment, CoolifyError> {
        #[derive(Deserialize, Default)]
        struct D {
            #[serde(default)]
            status: String,
            #[serde(default)]
            commit: Option<String>,
        }
        let d: D = self
            .call_json(
                "état du déploiement",
                reqwest::Method::GET,
                &format!("/api/v1/deployments/{}", path_escape(deploy_uuid)),
            )
            .await?;
        Ok(CoolifyDeployment {
            status: d.status,
            commit: d.commit.unwrap_or_default(),
        })
    }

    async fn health(&self, uuid: &str) -> Result<String, CoolifyError> {
        #[derive(Deserialize, Default)]
        struct A {
            #[serde(default)]
            status: String,
        }
        let a: A = self
            .call_json(
                "santé",
                reqwest::Method::GET,
                &format!("/api/v1/applications/{}", path_escape(uuid)),
            )
            .await?;
        Ok(a.status)
    }
}

/// Lecture des variables d'une ressource et des variables partagées, pour les identifiants des sauvegardes.
#[async_trait]
impl CoolifyVariableSource for HttpCoolifyDeployer {
    async fn read_variable(
        &self,
        kind: &str,
        uuid: &str,
        name: &str,
    ) -> Result<Option<RawVariable>, CoolifyError> {
        let path = match kind {
            "database" => {
                return Err(CoolifyError::Other(
                    "lecture des variables d'une base de données Coolify non prise en charge (type database)".into(),
                ))
            }
            "service" => format!("/api/v1/services/{}/envs", path_escape(uuid)),
            _ => self.envs_path_for(uuid),
        };
        let list: Vec<EnvVar> = self
            .call_json("lecture variable", reqwest::Method::GET, &path)
            .await?;
        let Some(e) = list.into_iter().find(|e| e.key == name && !e.is_preview) else {
            return Ok(None);
        };
        let value = e.value.unwrap_or_default();
        let reference = value.contains("{{") || value.contains("${");
        let mut v = RawVariable {
            value,
            source: "value".into(),
            unquoted: false,
            reference,
        };
        if let Some(r) = e.real_value.filter(|r| !r.is_empty()) {
            v.value = r;
            v.source = "real_value".into();
        }
        if (e.is_multiline || e.is_literal) && v.value.len() >= 2 {
            let b = v.value.as_bytes();
            let (f, l) = (b[0], b[b.len() - 1]);
            if f == l && (f == b'"' || f == b'\'') {
                v.value = v.value[1..v.value.len() - 1].to_string();
                v.unquoted = true;
            }
        }
        Ok(Some(v))
    }

    /// Portées de l'API publique : team, project, environment. Le schéma n'étant pas documenté, on lit une liste d'objets
    /// `{key, value, real_value}` ; `real_value` est préférée si elle est renseignée.
    async fn read_shared(
        &self,
        scope: &str,
        project: &str,
        environment: &str,
        name: &str,
    ) -> Result<Option<String>, CoolifyError> {
        let path = match scope {
            "team" => "/api/v1/team/envs".to_string(),
            "project" if project.is_empty() => {
                return Err(CoolifyError::Other("portée project : uuid du projet inconnu (champ projet de la ressource dans sauvegardes.ressources)".into()))
            }
            "project" => format!("/api/v1/projects/{}/envs", path_escape(project)),
            "environment" if project.is_empty() || environment.is_empty() => {
                return Err(CoolifyError::Other("portée environment : uuid du projet et environnement inconnus (champs projet et environnement de la ressource dans sauvegardes.ressources)".into()))
            }
            "environment" => format!(
                "/api/v1/projects/{}/environments/{}/envs",
                path_escape(project),
                path_escape(environment)
            ),
            other => return Err(CoolifyError::Other(format!("portée {other:?} inconnue"))),
        };
        let list: Vec<EnvVar> = self
            .call_json("lecture variable partagée", reqwest::Method::GET, &path)
            .await?;
        Ok(list.into_iter().find(|e| e.key == name).map(|e| {
            e.real_value
                .filter(|r| !r.is_empty())
                .or(e.value)
                .unwrap_or_default()
        }))
    }

    fn host(&self) -> String {
        HttpCoolifyDeployer::host(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::body::Bytes;
    use axum::http::{HeaderMap, Method, Uri};
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<(String, String, String, String)>>>;
    type Script = Arc<dyn Fn(&str, &str) -> (u16, String) + Send + Sync>;

    /// Serveur Coolify minimal : `script(méthode, chemin+query) → (code, corps)`.
    async fn serve(script: Script) -> (String, Seen) {
        let seen: Seen = Arc::default();
        let s2 = seen.clone();
        let app = axum::Router::new().fallback(move |m: Method, u: Uri, h: HeaderMap, b: Bytes| {
            let (script, seen) = (script.clone(), s2.clone());
            async move {
                let pq = u
                    .path_and_query()
                    .map(|p| p.to_string())
                    .unwrap_or_default();
                let auth = h
                    .get("authorization")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("")
                    .to_string();
                seen.lock().unwrap().push((
                    m.to_string(),
                    pq.clone(),
                    auth,
                    String::from_utf8_lossy(&b).to_string(),
                ));
                let (code, body) = script(m.as_str(), &pq);
                (axum::http::StatusCode::from_u16(code).unwrap(), body)
            }
        });
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (format!("http://{addr}/"), seen)
    }

    fn client(base: &str) -> HttpCoolifyDeployer {
        HttpCoolifyDeployer::new(base, "SECRET-TOKEN", DEFAULT_ENVS_PATH)
    }

    #[tokio::test]
    async fn reads_a_variable_ignoring_previews_and_sends_the_bearer_token() {
        let (base, seen) = serve(Arc::new(|_, _| {
            (200, r#"[{"key":"IMAGE_TAG","value":"preview","is_preview":true},{"key":"IMAGE_TAG","value":"1.2.3"},{"key":"AUTRE","value":"x"}]"#.into())
        }))
        .await;
        let c = client(&base);
        assert_eq!(
            c.get_env("uuid-1", "IMAGE_TAG").await.unwrap().as_deref(),
            Some("1.2.3")
        );
        assert_eq!(c.get_env("uuid-1", "ABSENTE").await.unwrap(), None);
        let s = seen.lock().unwrap();
        assert_eq!(s[0].1, "/api/v1/applications/uuid-1/envs");
        assert_eq!(s[0].2, "Bearer SECRET-TOKEN");
    }

    #[tokio::test]
    async fn writes_with_patch_when_the_variable_exists_and_post_otherwise() {
        let (base, seen) = serve(Arc::new(|_, _| (200, "{}".into()))).await;
        let c = client(&base);
        c.set_env("u", "T", "1.0", true).await.unwrap();
        c.set_env("u", "T", "2.0", false).await.unwrap();
        let s = seen.lock().unwrap();
        assert_eq!(s[0].0, "PATCH");
        assert_eq!(s[1].0, "POST");
        let b: serde_json::Value = serde_json::from_str(&s[0].3).unwrap();
        assert_eq!(
            b,
            serde_json::json!({"key":"T","value":"1.0","is_preview":false})
        );
    }

    #[tokio::test]
    async fn deploy_posts_and_falls_back_to_get_on_old_coolify_versions() {
        let (base, seen) = serve(Arc::new(|m, _| {
            if m == "POST" {
                (405, "{}".into())
            } else {
                (200, r#"{"deployments":[{"message":"x","resource_uuid":"autre","deployment_uuid":"nope"},{"resource_uuid":"app 1","deployment_uuid":"dep-9"}]}"#.into())
            }
        }))
        .await;
        let id = client(&base).deploy("app 1").await.unwrap();
        assert_eq!(id, "dep-9");
        let s = seen.lock().unwrap();
        assert_eq!(
            (s[0].0.as_str(), s[0].1.as_str()),
            ("POST", "/api/v1/deploy?uuid=app+1&force=false")
        );
        assert_eq!(s[1].0, "GET");
    }

    #[tokio::test]
    async fn deploy_without_a_matching_deployment_is_an_error() {
        let (base, _) = serve(Arc::new(|_, _| (200, r#"{"deployments":[]}"#.into()))).await;
        assert!(client(&base).deploy("u").await.is_err());
    }

    #[tokio::test]
    async fn reads_the_deployment_state_and_the_health() {
        let (base, seen) = serve(Arc::new(|_, p| {
            if p.contains("/deployments/") {
                (200, r#"{"status":"finished","commit":"abc"}"#.into())
            } else {
                (200, r#"{"status":"running:healthy","name":"x"}"#.into())
            }
        }))
        .await;
        let c = client(&base);
        let d = c.deployment("d/1").await.unwrap();
        assert_eq!((d.status.as_str(), d.commit.as_str()), ("finished", "abc"));
        assert_eq!(c.health("u").await.unwrap(), "running:healthy");
        assert_eq!(seen.lock().unwrap()[0].1, "/api/v1/deployments/d%2F1");
    }

    #[tokio::test]
    async fn http_errors_carry_the_code_and_a_trimmed_message_but_never_the_token() {
        let (base, _) = serve(Arc::new(|_, _| {
            (404, r#"{"message":"Project   not found."}"#.into())
        }))
        .await;
        let e = client(&base).get_env("u", "T").await.unwrap_err();
        let CoolifyError::Http {
            code,
            message,
            path,
            ..
        } = &e
        else {
            panic!("{e:?}")
        };
        assert_eq!(
            (*code, message.as_str(), path.as_str()),
            (404, "Project not found.", "/api/v1/applications/u/envs")
        );
        assert!(!format!("{e}").contains("SECRET"));
        assert!(e.hint().contains("DEPLOY_COOLIFY_ENVS_PATH"));
        assert_eq!(e.summary(), "Coolify a répondu HTTP 404");
    }

    #[tokio::test]
    async fn server_errors_and_unreachable_hosts_are_unavailable() {
        let (base, _) = serve(Arc::new(|_, _| (503, "boom".into()))).await;
        let e = client(&base).health("u").await.unwrap_err();
        assert!(
            matches!(e, CoolifyError::Unavailable(ref m) if m.contains("HTTP 503")),
            "{e:?}"
        );
        let e = client("http://127.0.0.1:1").health("u").await.unwrap_err();
        assert!(matches!(e, CoolifyError::Unavailable(_)), "{e:?}");
        assert!(!format!("{e}").contains("SECRET"));
    }

    #[tokio::test]
    async fn the_envs_route_can_be_overridden() {
        let (base, seen) = serve(Arc::new(|_, _| (200, "[]".into()))).await;
        let c = HttpCoolifyDeployer::new(&base, "t", "/api/v1/services/{uuid}/envs");
        c.get_env("s1", "X").await.unwrap();
        assert_eq!(seen.lock().unwrap()[0].1, "/api/v1/services/s1/envs");
    }

    #[test]
    fn the_host_is_exposed_without_the_token() {
        assert_eq!(
            client("https://coolify.example.org/api").host(),
            "coolify.example.org"
        );
        assert_eq!(
            client("https://coolify.example.org/api").base(),
            "https://coolify.example.org"
        );
    }
}
