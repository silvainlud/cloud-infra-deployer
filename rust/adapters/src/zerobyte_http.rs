//! Client de l'API REST de Zerobyte (contrat relevé sur la v0.47.1). Authentification : en-tête `x-api-key` (clé créée à la main dans
//! l'interface). Aucun corps de requête, aucune clé ni aucun secret n'apparaît dans une erreur.

use crate::backup_http::{client, json_of_ctx, path_escape, send, truncate};
use async_trait::async_trait;
use deployer_application::backups::zerobyte::{
    Assignment, CreateRepository, CreateVolume, Destination, DestinationConfig, Machine,
    Repository, Schedule, ScheduleBody, Volume, ZerobytePort,
};
use deployer_application::backups::BackupError;
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::time::Duration;

const TOOL: &str = "zerobyte";

pub struct HttpZerobyte {
    base: String,
    key: String,
    http: reqwest::Client,
}

impl HttpZerobyte {
    pub fn new(base: &str, key: &str) -> Self {
        Self {
            base: crate::backup_http::normalize_url("ZEROBYTE_URL", base),
            key: key.into(),
            http: client(Duration::from_secs(60)),
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Vec<u8>, BackupError> {
        Ok(self.call_reply(method, path, body).await?.body)
    }

    async fn call_reply(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<crate::backup_http::Reply, BackupError> {
        let mut req = self
            .http
            .request(method, format!("{}/api/v1{path}", self.base))
            .header("Accept", "application/json");
        if !self.key.is_empty() {
            req = req.header("x-api-key", &self.key);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = send(TOOL, req, 16 << 20).await?;
        if r.status >= 300 {
            #[derive(Deserialize, Default)]
            struct P {
                #[serde(default)]
                message: String,
                #[serde(default)]
                error: String,
            }
            let p: P = serde_json::from_slice(&r.body).unwrap_or_default();
            let mut m = if p.message.is_empty() {
                p.error
            } else {
                p.message
            };
            if m.is_empty() && r.body.first().is_some_and(|c| *c != b'<') {
                m = String::from_utf8_lossy(&r.body).into_owned();
            }
            let m = truncate(&m, 300);
            return Err(BackupError::Zerobyte(if m.is_empty() {
                format!("HTTP {}", r.status)
            } else {
                format!("HTTP {} : {m}", r.status)
            }));
        }
        Ok(r)
    }

    async fn one<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, BackupError> {
        let what = match (path, method.as_str()) {
            ("/volumes", "GET") => "la liste des volumes".to_string(),
            ("/backups", "GET") => "la liste des plannings".to_string(),
            (p, m) => format!("{m} {p}"),
        };
        let r = self.call_reply(method, path, body).await?;
        let ct = r
            .headers
            .iter()
            .find(|(n, _)| n == "content-type")
            .map(|(_, v)| v.as_str())
            .unwrap_or("");
        json_of_ctx(TOOL, &what, Some(r.status), ct, &r.body)
    }

    async fn none(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(), BackupError> {
        self.call(method, path, body).await.map(|_| ())
    }
}

fn to_json<T: serde::Serialize>(v: &T) -> Value {
    serde_json::to_value(v).unwrap_or(Value::Null)
}

#[async_trait]
impl ZerobytePort for HttpZerobyte {
    async fn repositories(&self) -> Result<Vec<Repository>, BackupError> {
        self.one(Method::GET, "/repositories", None).await
    }

    /// La réponse est `{message, repository: {id, shortId, name}}`.
    async fn create_repository(&self, r: CreateRepository) -> Result<Repository, BackupError> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            repository: Repository,
        }
        let out: R = self
            .one(Method::POST, "/repositories", Some(to_json(&r)))
            .await?;
        Ok(out.repository)
    }

    async fn set_repository_compression(
        &self,
        short_id: &str,
        mode: &str,
    ) -> Result<(), BackupError> {
        self.none(
            Method::PATCH,
            &format!("/repositories/{}", path_escape(short_id)),
            Some(json!({"compressionMode": mode})),
        )
        .await
    }

    async fn volumes(&self) -> Result<Vec<Volume>, BackupError> {
        self.one(Method::GET, "/volumes", None).await
    }

    async fn machines(&self) -> Result<Vec<Machine>, BackupError> {
        self.one(Method::GET, "/volumes/source-machines", None)
            .await
    }

    async fn create_volume(&self, v: CreateVolume) -> Result<Volume, BackupError> {
        self.one(Method::POST, "/volumes", Some(to_json(&v))).await
    }

    async fn delete_volume(&self, short_id: &str) -> Result<(), BackupError> {
        self.none(
            Method::DELETE,
            &format!("/volumes/{}", path_escape(short_id)),
            None,
        )
        .await
    }

    async fn destinations(&self) -> Result<Vec<Destination>, BackupError> {
        self.one(Method::GET, "/notifications/destinations", None)
            .await
    }

    async fn create_destination(
        &self,
        name: &str,
        c: DestinationConfig,
    ) -> Result<Destination, BackupError> {
        self.one(
            Method::POST,
            "/notifications/destinations",
            Some(json!({"name": name, "config": c})),
        )
        .await
    }

    async fn update_destination(
        &self,
        id: i64,
        name: &str,
        c: DestinationConfig,
    ) -> Result<Destination, BackupError> {
        self.one(
            Method::PATCH,
            &format!("/notifications/destinations/{id}"),
            Some(json!({"name": name, "enabled": true, "config": c})),
        )
        .await
    }

    async fn delete_destination(&self, id: i64) -> Result<(), BackupError> {
        self.none(
            Method::DELETE,
            &format!("/notifications/destinations/{id}"),
            None,
        )
        .await
    }

    async fn schedules(&self) -> Result<Vec<Schedule>, BackupError> {
        self.one(Method::GET, "/backups", None).await
    }

    async fn create_schedule(&self, b: ScheduleBody) -> Result<Schedule, BackupError> {
        self.one(Method::POST, "/backups", Some(to_json(&b))).await
    }

    async fn update_schedule(
        &self,
        short_id: &str,
        mut b: ScheduleBody,
    ) -> Result<Schedule, BackupError> {
        b.volume_id = None; // le volume n'est pas modifiable
        self.one(
            Method::PATCH,
            &format!("/backups/{}", path_escape(short_id)),
            Some(to_json(&b)),
        )
        .await
    }

    async fn delete_schedule(&self, short_id: &str) -> Result<(), BackupError> {
        self.none(
            Method::DELETE,
            &format!("/backups/{}", path_escape(short_id)),
            None,
        )
        .await
    }

    async fn enable_schedule(&self, short_id: &str, enabled: bool) -> Result<(), BackupError> {
        self.none(
            Method::PATCH,
            &format!("/backups/{}/enabled", path_escape(short_id)),
            Some(json!({"enabled": enabled})),
        )
        .await
    }

    /// `PATCH /backups/:shortId` exige `repositoryId` et `cronExpression` et remplace la rétention, `maxRetries` et `retryDelay` par
    /// ceux du corps : on renvoie donc les valeurs lues, la rétention telle quelle ; les autres champs restent inchangés.
    async fn rename_schedule(&self, p: &Schedule, name: &str) -> Result<(), BackupError> {
        let mut body = json!({
            "name": name,
            "repositoryId": p.repository_id,
            "enabled": p.enabled,
            "cronExpression": p.cron_expression,
            "maxRetries": p.max_retries,
            "retryDelay": p.retry_delay.max(1),
        });
        if let Some(r) = &p.retention_policy {
            body["retentionPolicy"] = r.clone();
        }
        self.none(
            Method::PATCH,
            &format!("/backups/{}", path_escape(&p.short_id)),
            Some(body),
        )
        .await
    }

    async fn assignments(&self, short_id: &str) -> Result<Vec<Assignment>, BackupError> {
        self.one(
            Method::GET,
            &format!("/backups/{}/notifications", path_escape(short_id)),
            None,
        )
        .await
    }

    async fn set_assignments(&self, short_id: &str, a: Vec<Assignment>) -> Result<(), BackupError> {
        self.none(
            Method::PUT,
            &format!("/backups/{}/notifications", path_escape(short_id)),
            Some(json!({"assignments": a})),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::State;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, patch, post};
    use axum::{Json, Router};
    use std::sync::{Arc, Mutex};

    type Seen = Arc<Mutex<Vec<(String, Value)>>>;

    async fn serve() -> (String, Seen) {
        let seen: Seen = Arc::default();
        async fn repos(State(s): State<Seen>, h: HeaderMap) -> (StatusCode, Json<Value>) {
            s.lock()
                .unwrap()
                .push(("GET /repositories".into(), Value::Null));
            if h.get("x-api-key").and_then(|v| v.to_str().ok()) != Some("cle") {
                return (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"message": "Invalid or missing API key"})),
                );
            }
            (
                StatusCode::OK,
                Json(
                    json!([{"id": "u", "shortId": "r1", "name": "s3-test", "type": "s3", "compressionMode": "auto", "config": {"backend": "s3", "bucket": "b", "accessKeyId": "__ZEROBYTE_STORED_SECRET__"}}]),
                ),
            )
        }
        async fn create(State(s): State<Seen>, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
            s.lock().unwrap().push(("POST /repositories".into(), b));
            (
                StatusCode::CREATED,
                Json(
                    json!({"message": "ok", "repository": {"id": "u", "shortId": "r2", "name": "n"}}),
                ),
            )
        }
        async fn patch_backup(State(s): State<Seen>, Json(b): Json<Value>) -> Json<Value> {
            s.lock().unwrap().push(("PATCH /backups".into(), b));
            Json(json!({}))
        }
        async fn schedules() -> Json<Value> {
            Json(
                json!([{"id": 1, "shortId": "b1", "name": "p", "volumeId": 2, "repositoryId": "r1", "enabled": true, "cronExpression": "0 3 * * *",
                "retentionPolicy": {"keepLast": 3, "keepWithinDuration": "30d"}, "excludePatterns": null, "includePaths": ["/x"], "maxRetries": 3, "retryDelay": 20,
                "notifications": [{"destinationId": 5, "name": "cloud-infra/ping-x/ok"}]}]),
            )
        }
        let app = Router::new()
            .route("/api/v1/repositories", get(repos).post(create))
            .route("/api/v1/backups", get(schedules))
            .route("/api/v1/backups/{id}", patch(patch_backup))
            .route(
                "/api/v1/volumes",
                post(|| async { (StatusCode::BAD_REQUEST, "<html>boom</html>") }),
            )
            .with_state(seen.clone());
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        (format!("http://{addr}"), seen)
    }

    #[tokio::test]
    async fn key_header_errors_and_creation_reply() {
        let (url, seen) = serve().await;
        let ok = HttpZerobyte::new(&url, "cle");
        let list = ok.repositories().await.unwrap();
        assert_eq!(
            (
                list[0].short_id.as_str(),
                list[0].config.access_key_id.as_str()
            ),
            ("r1", "__ZEROBYTE_STORED_SECRET__")
        );
        let e = HttpZerobyte::new(&url, "mauvaise")
            .repositories()
            .await
            .unwrap_err();
        assert_eq!(
            e.to_string(),
            "zerobyte : HTTP 401 : Invalid or missing API key"
        );
        assert!(!e.to_string().contains("mauvaise"));
        // la création renvoie le dépôt de la réponse ; les secrets partent en camelCase, sans champ vide
        let d = ok
            .create_repository(CreateRepository {
                name: "n".into(),
                config: deployer_application::backups::zerobyte::RepoConfig {
                    backend: "s3".into(),
                    access_key_id: "AK".into(),
                    is_existing: true,
                    ..Default::default()
                },
                ..Default::default()
            })
            .await
            .unwrap();
        assert_eq!(d.short_id, "r2");
        let body = seen
            .lock()
            .unwrap()
            .iter()
            .find(|(k, _)| k == "POST /repositories")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            body,
            json!({"name": "n", "config": {"backend": "s3", "accessKeyId": "AK", "isExistingRepository": true}})
        );
        // un corps HTML n'est jamais repris
        let e = ok.create_volume(CreateVolume::default()).await.unwrap_err();
        assert_eq!(e.to_string(), "zerobyte : HTTP 400");
    }

    #[tokio::test]
    async fn rename_resends_the_values_read_and_the_raw_retention() {
        let (url, seen) = serve().await;
        let c = HttpZerobyte::new(&url, "cle");
        let list = c.schedules().await.unwrap();
        assert_eq!(list[0].notifications[0].destination_id, 5);
        assert!(list[0].exclude_patterns.is_empty());
        let mut p = list[0].clone();
        p.retry_delay = 0;
        c.rename_schedule(&p, "[OLD] p").await.unwrap();
        let body = seen
            .lock()
            .unwrap()
            .iter()
            .find(|(k, _)| k == "PATCH /backups")
            .unwrap()
            .1
            .clone();
        assert_eq!(
            body,
            json!({"name": "[OLD] p", "repositoryId": "r1", "enabled": true, "cronExpression": "0 3 * * *", "maxRetries": 3, "retryDelay": 1,
                   "retentionPolicy": {"keepLast": 3, "keepWithinDuration": "30d"}})
        );
    }
}
