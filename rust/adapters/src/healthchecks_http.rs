//! Client de l'API v3 de Healthchecks.io (auto-hébergé). Une clé d'API par projet : en-tête `X-Api-Key`. La clé n'apparaît jamais
//! dans une erreur ni un journal.

use crate::backup_http::{client, json_of, path_escape, send, transport, truncate};
use async_trait::async_trait;
use deployer_application::backups::{
    BackupError, Channel, Check, HealthchecksFactory, HealthchecksPort, Spec,
};
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::sync::Arc;
use std::time::Duration;

const TOOL: &str = "healthchecks";

pub struct HttpHealthchecks {
    base: String,
    key: String,
    http: reqwest::Client,
}

impl HttpHealthchecks {
    pub fn new(base: &str, key: &str) -> Self {
        Self {
            base: crate::backup_http::normalize_url("HC_URL", base),
            key: key.to_string(),
            http: client(Duration::from_secs(30)),
        }
    }

    async fn call(
        &self,
        method: reqwest::Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(u16, Vec<u8>), BackupError> {
        let mut req = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("X-Api-Key", &self.key)
            .header("Accept", "application/json");
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = send(TOOL, req, 4 << 20).await?;
        if r.status >= 300 {
            #[derive(Deserialize, Default)]
            struct E {
                #[serde(default)]
                error: String,
            }
            let e: E = serde_json::from_slice(&r.body).unwrap_or_default();
            return Err(BackupError::Healthchecks {
                code: r.status,
                message: truncate(&e.error, 200),
            });
        }
        Ok((r.status, r.body))
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct WireCheck {
    uuid: String,
    name: String,
    slug: String,
    tags: String,
    desc: String,
    schedule: String,
    tz: String,
    timeout: u32,
    grace: u32,
    methods: String,
    filter_http_body: bool,
    success_kw: String,
    failure_kw: String,
    filter_default_fail: bool,
    status: String,
    channels: String,
    last_ping: Option<String>,
}

impl From<WireCheck> for Check {
    fn from(w: WireCheck) -> Self {
        Check {
            uuid: w.uuid,
            name: w.name,
            slug: w.slug,
            tags: w.tags,
            desc: w.desc,
            schedule: w.schedule,
            tz: w.tz,
            timeout: w.timeout,
            grace: w.grace,
            methods: w.methods,
            filter_http_body: w.filter_http_body,
            success_kw: w.success_kw,
            failure_kw: w.failure_kw,
            filter_default_fail: w.filter_default_fail,
            status: w.status,
            last_ping: w.last_ping.unwrap_or_default(),
            channels: w.channels,
        }
    }
}

/// Corps JSON d'un check ; `unique` non vide = upsert par ces champs.
fn body_of(s: &Spec, unique: bool) -> Value {
    let mut m = Map::new();
    m.insert("name".into(), json!(s.name));
    m.insert("slug".into(), json!(s.slug));
    m.insert("tags".into(), json!(s.tags));
    m.insert("desc".into(), json!(s.desc));
    m.insert("grace".into(), json!(s.grace_secs));
    m.insert("methods".into(), json!(s.methods));
    m.insert("filter_http_body".into(), json!(s.filter_http_body));
    m.insert("success_kw".into(), json!(s.success_kw));
    m.insert("failure_kw".into(), json!(s.failure_kw));
    m.insert("filter_default_fail".into(), json!(s.filter_default_fail));
    if unique {
        m.insert("unique".into(), json!(["slug"]));
    }
    if s.timeout_secs > 0 {
        m.insert("timeout".into(), json!(s.timeout_secs));
    } else {
        m.insert("schedule".into(), json!(s.schedule));
        m.insert("tz".into(), json!(s.tz));
    }
    if s.channels_set {
        m.insert("channels".into(), json!(s.channels));
    }
    Value::Object(m)
}

#[async_trait]
impl HealthchecksPort for HttpHealthchecks {
    async fn list(&self) -> Result<Vec<Check>, BackupError> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            checks: Vec<WireCheck>,
        }
        let (_, b) = self
            .call(reqwest::Method::GET, "/api/v3/checks/", None)
            .await?;
        Ok(json_of::<R>(TOOL, &b)?
            .checks
            .into_iter()
            .map(Into::into)
            .collect())
    }

    async fn channels(&self) -> Result<Vec<Channel>, BackupError> {
        #[derive(Deserialize)]
        struct W {
            #[serde(default)]
            id: String,
            #[serde(default)]
            name: String,
            #[serde(default)]
            kind: String,
        }
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            channels: Vec<W>,
        }
        let (_, b) = self
            .call(reqwest::Method::GET, "/api/v3/channels/", None)
            .await?;
        Ok(json_of::<R>(TOOL, &b)?
            .channels
            .into_iter()
            .map(|c| Channel {
                id: c.id,
                name: c.name,
                kind: c.kind,
            })
            .collect())
    }

    async fn read(&self, slug: &str) -> Result<Option<Check>, BackupError> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            checks: Vec<WireCheck>,
        }
        let path = format!("/api/v3/checks/?slug={}", path_escape(slug));
        let (_, b) = self.call(reqwest::Method::GET, &path, None).await?;
        Ok(json_of::<R>(TOOL, &b)?
            .checks
            .into_iter()
            .find(|c| c.slug == slug)
            .map(Into::into))
    }

    async fn upsert(&self, spec: &Spec) -> Result<(Check, bool), BackupError> {
        let (code, b) = self
            .call(
                reqwest::Method::POST,
                "/api/v3/checks/",
                Some(body_of(spec, true)),
            )
            .await?;
        Ok((json_of::<WireCheck>(TOOL, &b)?.into(), code == 201))
    }

    async fn read_uuid(&self, uuid: &str) -> Result<Option<Check>, BackupError> {
        let path = format!("/api/v3/checks/{}", path_escape(uuid));
        match self.call(reqwest::Method::GET, &path, None).await {
            Ok((_, b)) => Ok(Some(json_of::<WireCheck>(TOOL, &b)?.into())),
            Err(BackupError::Healthchecks { code: 404, .. }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    async fn update(&self, uuid: &str, spec: &Spec) -> Result<Check, BackupError> {
        let path = format!("/api/v3/checks/{}", path_escape(uuid));
        let (_, b) = self
            .call(reqwest::Method::POST, &path, Some(body_of(spec, false)))
            .await?;
        Ok(json_of::<WireCheck>(TOOL, &b)?.into())
    }

    async fn pause(&self, uuid: &str) -> Result<(), BackupError> {
        let path = format!("/api/v3/checks/{}/pause", path_escape(uuid));
        self.call(reqwest::Method::POST, &path, Some(json!({})))
            .await
            .map(|_| ())
    }

    async fn delete(&self, uuid: &str) -> Result<(), BackupError> {
        let path = format!("/api/v3/checks/{}", path_escape(uuid));
        self.call(reqwest::Method::DELETE, &path, None)
            .await
            .map(|_| ())
    }
}

/// Fabrique de clients d'après l'URL de Healthchecks.
pub struct HttpHealthchecksFactory {
    pub base: String,
}

impl HealthchecksFactory for HttpHealthchecksFactory {
    fn client(&self, api_key: &str) -> Arc<dyn HealthchecksPort> {
        Arc::new(HttpHealthchecks::new(&self.base, api_key))
    }
}

#[allow(dead_code)]
fn _unused(e: reqwest::Error) -> BackupError {
    transport(TOOL, e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::{Query, State};
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::collections::HashMap;
    use std::sync::Mutex;

    type Store = Arc<Mutex<Vec<Value>>>;

    async fn serve(store: Store) -> String {
        async fn auth(h: &HeaderMap) -> Result<(), (StatusCode, Json<Value>)> {
            if h.get("x-api-key").and_then(|v| v.to_str().ok()) != Some("bonne") {
                return Err((
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"error":"wrong api key"})),
                ));
            }
            Ok(())
        }
        async fn list(
            State(s): State<Store>,
            h: HeaderMap,
            Query(q): Query<HashMap<String, String>>,
        ) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
            auth(&h).await?;
            let all = s.lock().unwrap().clone();
            let v: Vec<Value> = all
                .into_iter()
                .filter(|c| q.get("slug").is_none_or(|sl| c["slug"] == *sl))
                .collect();
            Ok(Json(json!({"checks": v})))
        }
        async fn upsert(
            State(s): State<Store>,
            h: HeaderMap,
            Json(mut b): Json<Value>,
        ) -> Result<(StatusCode, Json<Value>), (StatusCode, Json<Value>)> {
            auth(&h).await?;
            if b["grace"].as_u64().unwrap_or(0) < 60 {
                return Err((
                    StatusCode::BAD_REQUEST,
                    Json(json!({"error":"grace too small"})),
                ));
            }
            let mut st = s.lock().unwrap();
            if let Some(c) = st.iter_mut().find(|c| c["slug"] == b["slug"]) {
                b["uuid"] = c["uuid"].clone();
                *c = b.clone();
                return Ok((StatusCode::OK, Json(b)));
            }
            b["uuid"] = json!(format!("uuid-{}", st.len() + 1));
            st.push(b.clone());
            Ok((StatusCode::CREATED, Json(b)))
        }
        let app = Router::new()
            .route("/api/v3/checks/", get(list).post(upsert))
            .route(
                "/api/v3/channels/",
                post(|| async { StatusCode::NOT_FOUND }),
            )
            .with_state(store);
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}")
    }

    fn spec() -> Spec {
        Spec {
            name: "n".into(),
            slug: "db-x".into(),
            tags: "cloud-infra-deployer".into(),
            schedule: "0 2 * * *".into(),
            tz: "UTC".into(),
            grace_secs: 7200,
            methods: "POST".into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn upsert_creates_then_updates_the_same_check() {
        let base = serve(Store::default()).await;
        let c = HttpHealthchecks::new(&base, "bonne");
        let (ck, created) = c.upsert(&spec()).await.unwrap();
        assert!(created && !ck.uuid.is_empty());
        let read = c.read("db-x").await.unwrap().unwrap();
        assert!(spec().differences(&read).is_empty());
        let mut s = spec();
        s.grace_secs = 3600;
        let (ck2, created) = c.upsert(&s).await.unwrap();
        assert!(!created && ck2.uuid == ck.uuid);
        assert_eq!(c.list().await.unwrap().len(), 1);
        assert!(c.read("absent").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn errors_never_contain_the_api_key() {
        let base = serve(Store::default()).await;
        let err = HttpHealthchecks::new(&base, "mauvaise-cle-secrete")
            .list()
            .await
            .unwrap_err();
        let t = err.to_string();
        assert!(
            t.contains("401") && !t.contains("mauvaise-cle-secrete"),
            "{t}"
        );
        let mut s = spec();
        s.grace_secs = 10;
        let e = HttpHealthchecks::new(&base, "bonne")
            .upsert(&s)
            .await
            .unwrap_err();
        assert!(e.to_string().contains("grace"), "{e}");
    }
}
