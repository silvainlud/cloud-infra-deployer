//! Client de l'API de Databasus (contrats vérifiés sur les tags v3.67.1 et v3.86.0). Authentification : `POST /sessions` (compte
//! technique). Jusqu'à v3.67.1 la réponse porte un `token` à renvoyer en `Authorization: Bearer` ; depuis la v3.8x le corps ne
//! contient plus de jeton : la session est le cookie `databasus_session` du `Set-Cookie`, à renvoyer en `Cookie` (et à renouveler
//! quand une réponse en envoie un nouveau). Les deux formes sont gérées. Aucun corps de requête ni secret n'apparaît dans une erreur.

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
    /// Valeur du cookie de session `databasus_session`.
    session: Mutex<String>,
}

const SESSION_COOKIE: &str = "databasus_session";

impl HttpDatabasus {
    pub fn new(base: &str) -> Self {
        Self {
            base: crate::backup_http::normalize_url("DATABASUS_URL", base),
            http: client(Duration::from_secs(60)),
            token: Mutex::new(String::new()),
            session: Mutex::new(String::new()),
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> Result<Vec<u8>, BackupError> {
        Ok(self.call_reply(method, path, query, body).await?.body)
    }

    async fn call_reply(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, &str)],
        body: Option<Value>,
    ) -> Result<crate::backup_http::Reply, BackupError> {
        let mut req = self
            .http
            .request(method, format!("{}/api/v1{path}", self.base))
            .query(query)
            .header("Accept", "application/json");
        let token = self.token.lock().unwrap().clone();
        if !token.is_empty() {
            req = req.bearer_auth(token);
        }
        let session = self.session.lock().unwrap().clone();
        if !session.is_empty() {
            let v = format!("{SESSION_COOKIE}={session}");
            match reqwest::header::HeaderValue::from_str(&v) {
                Ok(mut h) => {
                    h.set_sensitive(true);
                    req = req.header(reqwest::header::COOKIE, h);
                }
                Err(_) => {
                    // Cookie inutilisable (caractère interdit) : on l'oublie et on le dit, sans sa valeur.
                    self.session.lock().unwrap().clear();
                    return Err(BackupError::Network(
                        "databasus : en-tête Cookie invalide (le cookie de session contient un caractère interdit) ; nouvelle connexion au prochain essai".into(),
                    ));
                }
            }
        }
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = send(TOOL, req, 8 << 20).await?;
        // Renouvellement du cookie de session (au plus toutes les cinq minutes côté Databasus).
        if let Some((_, v)) = r
            .cookies
            .iter()
            .find(|(n, v)| n == SESSION_COOKIE && !v.is_empty())
        {
            *self.session.lock().unwrap() = v.clone();
        }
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
        Ok(r)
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
        let r = match self
            .call_reply(
                Method::POST,
                "/sessions",
                &[],
                Some(json!({"email": email, "password": password})),
            )
            .await
        {
            Ok(r) => r,
            Err(e) => return Err(sign_in_refusal(e, &self.base)),
        };
        let cookie_names = || {
            let n: Vec<&str> = r.cookies.iter().map(|(n, _)| n.as_str()).collect();
            if n.is_empty() {
                "aucun".to_string()
            } else {
                n.join(", ")
            }
        };
        // Jeton éventuel d'un en-tête (anciens ou futurs formats) ; le cookie de session a déjà été retenu par `call_reply`.
        if let Some(t) = header_token(&r.headers) {
            *self.token.lock().unwrap() = t;
        }
        let v: Value = match serde_json::from_slice(&r.body) {
            Ok(v) => v,
            Err(_) => {
                let head = String::from_utf8_lossy(&r.body[..r.body.len().min(64)])
                    .trim_start()
                    .to_lowercase();
                let html = head.starts_with("<!doctype")
                    || head.starts_with("<html")
                    || head.starts_with('<');
                return Err(BackupError::config(if html {
                    format!(
                        "databasus : {} a répondu une page HTML et non l'API (HTTP {}) : DATABASUS_URL pointe-t-il vers un proxy ou une page de connexion ? (cookies reçus : {})",
                        safe_url(&self.base),
                        r.status,
                        cookie_names()
                    )
                } else {
                    format!(
                        "databasus : connexion : réponse inattendue, corps non JSON (HTTP {}, cookies reçus : {})",
                        r.status,
                        cookie_names()
                    )
                }));
            }
        };
        let outcome = v.get("outcome").and_then(Value::as_str).unwrap_or("");
        let body_token = v
            .get("token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty());
        let has_session =
            |s: &Self| !s.token.lock().unwrap().is_empty() || !s.session.lock().unwrap().is_empty();
        match outcome {
            "CODE_REQUIRED" => Err(BackupError::config(
                "databasus : second facteur exigé : code envoyé par e-mail (CODE_REQUIRED) ; utilisez un compte technique sans second facteur",
            )),
            "AUTHENTICATOR_CODE_REQUIRED" => Err(BackupError::config(
                "databasus : second facteur exigé : code de l'application d'authentification (AUTHENTICATOR_CODE_REQUIRED) ; utilisez un compte technique sans second facteur",
            )),
            "AUTHENTICATOR_SETUP_REQUIRED" => Err(BackupError::config(
                "databasus : second facteur à configurer : l'instance exige une application d'authentification (AUTHENTICATOR_SETUP_REQUIRED) ; utilisez un compte technique dispensé du second facteur",
            )),
            // COMPLETED, ou réponse sans `outcome` mais portant un jeton (corps, en-tête ou cookie de session).
            "COMPLETED" | "" => {
                if let Some(t) = body_token {
                    *self.token.lock().unwrap() = t.to_string();
                }
                if has_session(self) {
                    Ok(())
                } else {
                    Err(BackupError::config(format!(
                        "databasus : réponse de connexion sans session (HTTP {}) : outcome « {} », jeton dans le corps : non, jeton en en-tête : non, cookie de session {SESSION_COOKIE} : non ; champs reçus : {} ; cookies reçus : {}",
                        r.status,
                        if outcome.is_empty() { "absent" } else { outcome },
                        field_names(&v),
                        cookie_names()
                    )))
                }
            }
            other => Err(BackupError::config(format!(
                "databasus : réponse de connexion inattendue : outcome « {} », jeton dans le corps : {}, cookie de session : {} ; champs reçus : {} ; cookies reçus : {}",
                truncate(other, 40),
                if body_token.is_some() { "oui" } else { "non" },
                if has_session(self) { "oui" } else { "non" },
                field_names(&v),
                cookie_names()
            ))),
        }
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
        let v: Value = self
            .one(
                Method::GET,
                &format!("/backup-configs/{}", path_escape(db)),
                None,
            )
            .await?;
        config_from_wire(v)
    }
    async fn save_backup_config(
        &self,
        db: &str,
        cfg: &BackupConfig,
    ) -> Result<BackupConfig, BackupError> {
        let mut c = cfg.clone();
        c.database_id.clear();
        let body = config_to_wire(&c)?;
        let v: Value = self
            .one(
                Method::PUT,
                &format!("/backup-configs/{}", path_escape(db)),
                Some(body),
            )
            .await?;
        config_from_wire(v)
    }
}

/// Databasus 3.86.0 : la configuration porte `storages: [{storageId, sync}]` (le premier est le stockage principal, les suivants reçoivent des
/// copies) ; avant, un seul `storageId`. Le modèle du deployer ne garde que le stockage principal : les deux formes se lisent.
fn config_from_wire(mut v: Value) -> Result<BackupConfig, BackupError> {
    if let Some(o) = v.as_object_mut() {
        let primary = o
            .get("storages")
            .and_then(|s| s.as_array())
            .map(|a| {
                a.first()
                    .and_then(|x| x.get("storageId"))
                    .cloned()
                    .unwrap_or(Value::Null)
            })
            .or_else(|| o.get("storageId").cloned())
            .unwrap_or(Value::Null);
        o.remove("storages");
        o.insert("storageId".into(), primary);
    }
    serde_json::from_value(v).map_err(|_| {
        BackupError::config("databasus : configuration de sauvegarde illisible (champs inattendus)")
    })
}

/// Corps du `PUT /backup-configs/{id}` : `storages` (liste vide = aucun stockage), plus `storageId`.
fn config_to_wire(c: &BackupConfig) -> Result<Value, BackupError> {
    let mut v =
        serde_json::to_value(c).map_err(|_| BackupError::config("configuration illisible"))?;
    if let Some(o) = v.as_object_mut() {
        let storages = match o.remove("storageId") {
            Some(Value::String(id)) if !id.is_empty() => json!([{ "storageId": id }]),
            _ => json!([]),
        };
        o.insert("storages".into(), storages);
    }
    Ok(v)
}

/// Noms (jamais les valeurs) des champs d'un objet JSON.
fn field_names(v: &Value) -> String {
    match v.as_object() {
        Some(o) if !o.is_empty() => o.keys().cloned().collect::<Vec<_>>().join(", "),
        Some(_) => "aucun".into(),
        None => "pas un objet".into(),
    }
}

/// Précise un refus de connexion : identifiants, compte désactivé, limite de débit, vérification humaine (Turnstile).
fn sign_in_refusal(e: BackupError, base: &str) -> BackupError {
    let BackupError::Databasus {
        status,
        code,
        detail,
        fields,
    } = &e
    else {
        return e;
    };
    if (300..400).contains(status) {
        return BackupError::config(format!(
            "databasus : {} redirige la connexion (HTTP {status}) au lieu de répondre à l'API : DATABASUS_URL pointe-t-il vers un proxy, une page de connexion ou la mauvaise adresse (http au lieu de https) ?",
            safe_url(base)
        ));
    }
    let text = format!("{code} {detail} {}", fields.join(" ")).to_lowercase();
    let msg = if text.contains("turnstile") || text.contains("captcha") || text.contains("human") {
        "databasus : vérification humaine (Turnstile) exigée : utilisez un compte technique sur une instance sans Turnstile, ou désactivez-le".to_string()
    } else if *status == 429 {
        "databasus : connexion refusée : trop de tentatives (limite de débit par adresse), réessayez plus tard".to_string()
    } else if code == "user_deactivated" {
        "databasus : identifiants refusés : compte désactivé (user_deactivated)".to_string()
    } else if matches!(*status, 400 | 401 | 403) {
        let c = if code.is_empty() { "sans code" } else { code };
        format!("databasus : identifiants refusés (HTTP {status}, {c}) : vérifiez DATABASUS_EMAIL et DATABASUS_PASSWORD")
    } else {
        return e;
    };
    BackupError::config(msg)
}

/// URL sans identifiants, chemin ni requête (jamais de secret dans un message).
fn safe_url(base: &str) -> String {
    match url::Url::parse(base) {
        Ok(u) => format!(
            "{}://{}{}",
            u.scheme(),
            u.host_str().unwrap_or("?"),
            u.port().map(|p| format!(":{p}")).unwrap_or_default()
        ),
        Err(_) => "DATABASUS_URL".into(),
    }
}

/// Jeton porté par un en-tête de réponse (`Authorization: Bearer …` ou `X-…-Token`).
fn header_token(headers: &[(String, String)]) -> Option<String> {
    headers.iter().find_map(|(n, v)| {
        let ok = n == "authorization"
            || (n.starts_with("x-") && (n.contains("token") || n.contains("session")));
        let t = v.strip_prefix("Bearer ").unwrap_or(v).trim();
        (ok && !t.is_empty()).then(|| t.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::extract::Query;
    use axum::http::{HeaderMap, StatusCode};
    use axum::routing::{get, post};
    use axum::{Json, Router};
    use std::collections::HashMap;

    #[test]
    fn backup_config_uses_the_storages_list_of_3_86_0_and_still_reads_the_old_form() {
        let c = BackupConfig {
            is_backups_enabled: true,
            storage_id: Some("s1".into()),
            encryption: "ENCRYPTED".into(),
            ..Default::default()
        };
        let w = config_to_wire(&c).unwrap();
        assert_eq!(w["storages"], json!([{"storageId": "s1"}]));
        assert!(w.get("storageId").is_none() && w.get("databaseId").is_none());
        assert_eq!(
            config_to_wire(&BackupConfig::default()).unwrap()["storages"],
            json!([])
        );
        // Lecture : nouveau format (copies ignorées, état de synchronisation ignoré), puis ancien format.
        let r = config_from_wire(json!({"databaseId": "d", "isBackupsEnabled": true, "encryption": "ENCRYPTED",
            "completedBackupCount": 3, "cleanup": {},
            "storages": [{"storageId": "s1", "sync": {"storedBackupCount": 1}}, {"storageId": "s2", "sync": {}}]})).unwrap();
        assert_eq!(r.storage_id.as_deref(), Some("s1"));
        assert_eq!(r.database_id, "d");
        let none = config_from_wire(json!({"isBackupsEnabled": false, "storages": []})).unwrap();
        assert_eq!(none.storage_id, None);
        let old = config_from_wire(json!({"isBackupsEnabled": true, "storageId": "s9"})).unwrap();
        assert_eq!(old.storage_id.as_deref(), Some("s9"));
    }

    #[tokio::test]
    async fn a_base_without_scheme_gets_https_and_reports_the_connection_step() {
        let d = HttpDatabasus::new(" databasus.invalid.test/ ");
        assert_eq!(d.base, "https://databasus.invalid.test");
    }

    #[tokio::test]
    async fn an_unusable_session_cookie_is_dropped_with_a_named_step() {
        let d = HttpDatabasus::new("http://127.0.0.1:1");
        *d.session.lock().unwrap() = "abc\ndef".into();
        let e = d
            .call(Method::GET, "/x", &[], None)
            .await
            .unwrap_err()
            .to_string();
        assert!(
            e.contains("en-tête Cookie invalide") && !e.contains("abc"),
            "{e}"
        );
        assert!(d.session.lock().unwrap().is_empty());
    }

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
