//! Client de l'API de Databasus (contrat figé sur le tag v3.67.1). Authentification : `POST /sessions` (compte technique) puis
//! `Authorization: Bearer <jeton>`. Aucun corps de requête ni secret n'apparaît dans une erreur.

use crate::backup_http::{client, json_of, path_escape, send, truncate};
use async_trait::async_trait;
use deployer_application::backups::databasus::{
    BackupConfig, Database, DatabasusPort, DbSettings, LimitedAccount, LimitedCheck, Notifier,
    S3Storage, Storage, Webhook, Workspace,
};
use deployer_application::backups::BackupError;
use reqwest::Method;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::Mutex;
use std::time::Duration;

const TOOL: &str = "databasus";

pub struct HttpDatabasus {
    base: String,
    http: reqwest::Client,
    token: Mutex<String>,
}

impl HttpDatabasus {
    pub fn new(base: &str) -> Self {
        Self {
            base: base.trim_end_matches('/').to_string(),
            http: client(Duration::from_secs(60)),
            token: Mutex::new(String::new()),
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> Result<Vec<u8>, BackupError> {
        let mut req = self
            .http
            .request(method, format!("{}/api/v1{path}", self.base))
            .query(query)
            .header("Accept", "application/json");
        let token = self.token.lock().unwrap().clone();
        if !token.is_empty() {
            req = req.bearer_auth(token);
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = send(TOOL, req, 8 << 20).await?;
        if r.status >= 300 {
            #[derive(Deserialize, Default)]
            struct F {
                #[serde(default)]
                field: String,
                #[serde(default)]
                detail: String,
            }
            #[derive(Deserialize, Default)]
            struct P {
                #[serde(default)]
                code: String,
                #[serde(default)]
                detail: String,
                #[serde(default)]
                errors: Vec<F>,
            }
            let p: P = serde_json::from_slice(&r.body).unwrap_or_default();
            return Err(BackupError::Databasus {
                status: r.status,
                code: p.code,
                detail: truncate(&p.detail, 300),
                fields: p
                    .errors
                    .iter()
                    .map(|f| truncate(&format!("{} : {}", f.field, f.detail), 200))
                    .collect(),
            });
        }
        Ok(r.body)
    }

    async fn one<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<T, BackupError> {
        let b = self.call(method, path, &[], body).await?;
        json_of(TOOL, &b)
    }

    async fn list_all<T: DeserializeOwned>(
        &self,
        path: &str,
        workspace: Option<&str>,
    ) -> Result<Vec<T>, BackupError> {
        #[derive(Deserialize)]
        #[serde(rename_all = "camelCase")]
        struct Page<T> {
            #[serde(default = "Vec::new")]
            items: Vec<T>,
            #[serde(default)]
            next_cursor: String,
        }
        let mut out = vec![];
        let mut after = String::new();
        for _ in 0..1000 {
            let mut q: Vec<(&str, &str)> = vec![("limit", "100")];
            if let Some(w) = workspace {
                q.push(("workspaceId", w));
            }
            if !after.is_empty() {
                q.push(("after", &after));
            }
            let b = self.call(Method::GET, path, &q, None).await?;
            let p: Page<T> = json_of(TOOL, &b)?;
            out.extend(p.items);
            if p.next_cursor.is_empty() {
                return Ok(out);
            }
            after = p.next_cursor;
        }
        Err(BackupError::Network(
            "databasus : pagination sans fin".into(),
        ))
    }
}

#[async_trait]
impl DatabasusPort for HttpDatabasus {
    async fn connect(&self, email: &str, password: &str) -> Result<(), BackupError> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            outcome: String,
            #[serde(default)]
            token: String,
        }
        let r: R = self
            .one(
                Method::POST,
                "/sessions",
                Some(json!({"email": email, "password": password})),
            )
            .await?;
        if r.outcome != "COMPLETED" || r.token.is_empty() {
            return Err(BackupError::config(
                "databasus : connexion incomplète (code par e-mail exigé ? utilisez un compte technique sans second facteur)",
            ));
        }
        *self.token.lock().unwrap() = r.token;
        Ok(())
    }

    async fn version(&self) -> Result<String, BackupError> {
        #[derive(Deserialize)]
        struct R {
            #[serde(default)]
            version: String,
        }
        Ok(self
            .one::<R>(Method::GET, "/system/version", None)
            .await?
            .version)
    }

    async fn list_workspaces(&self) -> Result<Vec<Workspace>, BackupError> {
        self.list_all("/workspaces", None).await
    }
    async fn create_workspace(&self, name: &str) -> Result<Workspace, BackupError> {
        self.one(Method::POST, "/workspaces", Some(json!({"name": name})))
            .await
    }
    async fn list_storages(&self, ws: &str) -> Result<Vec<Storage>, BackupError> {
        self.list_all("/storages", Some(ws)).await
    }
    async fn create_storage(
        &self,
        ws: &str,
        name: &str,
        s: &S3Storage,
    ) -> Result<Storage, BackupError> {
        self.one(
            Method::POST,
            "/storages",
            Some(json!({"workspaceId": ws, "name": name, "settings": s})),
        )
        .await
    }
    async fn update_storage(
        &self,
        id: &str,
        name: &str,
        s: &S3Storage,
    ) -> Result<Storage, BackupError> {
        let p = format!("/storages/{}", path_escape(id));
        self.one(Method::PUT, &p, Some(json!({"name": name, "settings": s})))
            .await
    }
    async fn list_notifiers(&self, ws: &str) -> Result<Vec<Notifier>, BackupError> {
        self.list_all("/notifiers", Some(ws)).await
    }
    async fn create_notifier(
        &self,
        ws: &str,
        name: &str,
        w: &Webhook,
    ) -> Result<Notifier, BackupError> {
        self.one(
            Method::POST,
            "/notifiers",
            Some(json!({"workspaceId": ws, "name": name, "settings": w})),
        )
        .await
    }
    async fn update_notifier(
        &self,
        id: &str,
        name: &str,
        w: &Webhook,
    ) -> Result<Notifier, BackupError> {
        let p = format!("/notifiers/{}", path_escape(id));
        self.one(Method::PUT, &p, Some(json!({"name": name, "settings": w})))
            .await
    }
    async fn list_databases(&self, ws: &str) -> Result<Vec<Database>, BackupError> {
        self.list_all("/databases", Some(ws)).await
    }
    async fn check_limited_account(
        &self,
        ws: &str,
        s: &DbSettings,
    ) -> Result<LimitedCheck, BackupError> {
        self.one(
            Method::POST,
            "/limited-user-checks",
            Some(json!({"workspaceId": ws, "settings": s})),
        )
        .await
    }
    async fn create_limited_account(
        &self,
        ws: &str,
        s: &DbSettings,
    ) -> Result<LimitedAccount, BackupError> {
        self.one(
            Method::POST,
            "/limited-users",
            Some(json!({"workspaceId": ws, "settings": s})),
        )
        .await
    }
    async fn create_database(
        &self,
        ws: &str,
        name: &str,
        s: &DbSettings,
        notifiers: &[String],
    ) -> Result<Database, BackupError> {
        self.one(
            Method::POST,
            "/databases",
            Some(json!({"workspaceId": ws, "name": name, "settings": s, "notifierIds": notifiers})),
        )
        .await
    }
    async fn update_database(
        &self,
        id: &str,
        name: &str,
        s: &DbSettings,
        notifiers: &[String],
    ) -> Result<Database, BackupError> {
        let p = format!("/databases/{}", path_escape(id));
        self.one(
            Method::PUT,
            &p,
            Some(json!({"name": name, "settings": s, "notifierIds": notifiers})),
        )
        .await
    }
    async fn read_backup_config(&self, db: &str) -> Result<BackupConfig, BackupError> {
        self.one(
            Method::GET,
            &format!("/backup-configs/{}", path_escape(db)),
            None,
        )
        .await
    }
    async fn save_backup_config(
        &self,
        db: &str,
        cfg: &BackupConfig,
    ) -> Result<BackupConfig, BackupError> {
        let mut c = cfg.clone();
        c.database_id.clear();
        let body =
            serde_json::to_value(&c).map_err(|_| BackupError::config("configuration illisible"))?;
        self.one(
            Method::PUT,
            &format!("/backup-configs/{}", path_escape(db)),
            Some(body),
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::collections::HashMap;

    async fn serve() -> String {
        async fn session(Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
            if b["password"] == "bon" {
                (
                    StatusCode::OK,
                    Json(json!({"outcome": "COMPLETED", "token": "tok"})),
                )
            } else if b["password"] == "2fa" {
                (StatusCode::OK, Json(json!({"outcome": "CODE_REQUIRED"})))
            } else {
                (
                    StatusCode::UNAUTHORIZED,
                    Json(json!({"code": "BAD", "detail": "identifiants"})),
                )
            }
        }
        async fn workspaces(
            h: HeaderMap,
            Query(q): Query<HashMap<String, String>>,
        ) -> (StatusCode, Json<Value>) {
            if h.get("authorization").and_then(|v| v.to_str().ok()) != Some("Bearer tok") {
                return (StatusCode::UNAUTHORIZED, Json(json!({"code": "UNAUTH"})));
            }
            // deux pages
            if !q.contains_key("after") {
                (
                    StatusCode::OK,
                    Json(json!({"items": [{"id": "1", "name": "A"}], "nextCursor": "c1"})),
                )
            } else {
                (
                    StatusCode::OK,
                    Json(json!({"items": [{"id": "2", "name": "B"}]})),
                )
            }
        }
        let app = Router::new()
            .route("/api/v1/sessions", post(session))
            .route("/api/v1/workspaces", get(workspaces))
            .route(
                "/api/v1/databases",
                post(|Json(b): Json<Value>| async move {
                    (StatusCode::OK, Json(json!({"id": "d1", "name": b["name"], "workspaceId": b["workspaceId"], "settings": b["settings"], "notifierIds": b["notifierIds"]})))
                }),
            );
        let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = l.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
        format!("http://{addr}")
    }

    #[tokio::test]
    async fn session_pagination_and_bearer() {
        let c = HttpDatabasus::new(&serve().await);
        assert!(c.list_workspaces().await.is_err(), "sans session");
        c.connect("a@b", "bon").await.unwrap();
        let ws = c.list_workspaces().await.unwrap();
        assert_eq!(
            ws.iter().map(|w| w.name.as_str()).collect::<Vec<_>>(),
            ["A", "B"]
        );
    }

    #[tokio::test]
    async fn bad_credentials_and_second_factor_are_reported_without_secret() {
        let c = HttpDatabasus::new(&serve().await);
        let e = c
            .connect("a@b", "secret-mdp")
            .await
            .unwrap_err()
            .to_string();
        assert!(e.contains("401") && !e.contains("secret-mdp"), "{e}");
        let e = c.connect("a@b", "2fa").await.unwrap_err().to_string();
        assert!(e.contains("second facteur"), "{e}");
    }

    #[tokio::test]
    async fn database_bodies_carry_the_engine_arrays() {
        let c = HttpDatabasus::new(&serve().await);
        let s = DbSettings {
            kind: "MONGODB".into(),
            host: "h".into(),
            port: 27017,
            username: "u".into(),
            password: "p".into(),
            cpu_count: 1,
            ..Default::default()
        };
        let d = c
            .create_database("w", "mongo", &s, &["n1".into()])
            .await
            .unwrap();
        assert_eq!(d.id, "d1");
        assert_eq!(d.notifier_ids, ["n1"]);
        assert_eq!(d.settings.kind, "MONGODB");
    }
}
