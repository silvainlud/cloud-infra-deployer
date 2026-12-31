//! Interface (mode `ui`) devant la base partagée avec le proxy : `/api/traefik` et `/api/tasks` montrent ce que l'autre
//! processus a écrit, et présentent « interrompue » une opération sans signe de vie.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use deployer_adapters::{FsInfraRepo, SqliteDb, SqliteOperationStore, SqliteRunStore};
use deployer_application::operations::OperationStore;
use deployer_application::{PipelineRegistry, QueryService, RunService, RunStore, SystemClock};
use deployer_domain::{Identity, Policy, Role, Run, Trigger};
use deployer_web::auth::Session;
use deployer_web::{router, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;

fn op_json(id: &str, state: &str) -> String {
    format!(
        r#"{{"id":"{id}","type":"synchronisation","etat":"{state}","debut":"{}","cibles":{{"data2":{{"etat":"{state}","service_supprime":false}}}}}}"#,
        Utc::now().to_rfc3339()
    )
}

#[tokio::test]
async fn ui_process_sees_what_the_gateway_process_wrote() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("deployer.db");
    let gateway_db = SqliteDb::open(&path).unwrap().with_instance("gateway");
    let ui_db = SqliteDb::open(&path).unwrap().with_instance("ui");

    // Écrit par le « proxy » : une opération Traefik en cours, un déploiement en cours.
    let g_ops = SqliteOperationStore::new(gateway_db.clone());
    g_ops.save("traefik", "t1", Utc::now(), &op_json("t1", "en_cours"));
    SqliteRunStore::new(gateway_db.clone())
        .save(&Run::new(
            "dep-1".into(),
            "deploiement",
            Trigger {
                kind: "github".into(),
                actor: "o".into(),
            },
            Utc::now(),
        ))
        .await
        .unwrap();

    let coolify_url = fake_coolify();
    let repo = Arc::new(FsInfraRepo::new(dir.path()));
    let runs = RunService::new(
        PipelineRegistry::default(),
        Arc::new(SqliteRunStore::new(ui_db.clone())),
        Arc::new(SystemClock),
    );
    let sessions = Sessions::default();
    let who = Identity {
        subject: "v".into(),
        name: "v".into(),
        email: None,
        picture: None,
        groups: vec![],
    };
    let cookie = sessions.create(Session {
        identity: who.clone(),
        role: Some(Role::Viewer),
    });
    let mut state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(
                [(
                    "project".to_string(),
                    deployer_adapters::coolify_http::TeamAccess {
                        public: coolify_url.clone(),
                        base: coolify_url,
                        token: "jeton-secret".into(),
                    },
                )]
                .into(),
            )),
        )),
        queries: QueryService::new(repo, runs.clone()),
        runs,
        auth: AuthMode::Dev(who),
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    };
    state.operations.reader = Some(Arc::new(SqliteOperationStore::new(ui_db)));
    let hub = dir.path().join("src/project/hub");
    std::fs::create_dir_all(&hub).unwrap();
    // Plus aucun Markdown : domaines lus dans Coolify, accès déclaré par le compose, DNS Headscale du dépôt.
    std::fs::write(
        hub.join("compose.yaml"),
        "services:\n  hub:\n    labels:\n      - coolify.traefik.middlewares=private-app@file\n",
    )
    .unwrap();
    std::fs::write(
        hub.join(".coolify.yaml"),
        "serveur: project\ncoolify: project\nressources:\n  .: {uuid: u1, type: service, nom: hub}\n",
    )
    .unwrap();
    std::fs::create_dir_all(dir.path().join("commun/headscale")).unwrap();
    std::fs::write(
        dir.path().join("commun/headscale/ips-tailnet.yaml"),
        "domaines:\n  project:\n    - autre.example.test\n",
    )
    .unwrap();
    state.operations.repo_root = Some(dir.path().to_path_buf());
    let app = router(state);

    let get = |uri: &'static str| {
        let app = app.clone();
        let cookie = cookie.clone();
        async move {
            let r = app
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header(header::COOKIE, format!("deployer_session={cookie}"))
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(r.status(), StatusCode::OK, "{uri}");
            serde_json::from_slice::<serde_json::Value>(
                &r.into_body().collect().await.unwrap().to_bytes(),
            )
            .unwrap()
        }
    };

    let t = get("/api/traefik").await;
    assert_eq!(t["actif"], true);
    assert_eq!(t["operations"][0]["id"], "t1");
    assert_eq!(t["operations"][0]["etat"], "en_cours");
    assert_eq!(t["verrou"]["verrou"], true);
    assert_eq!(t["cibles"][0], "data2");
    // Toujours explicite : l'état de la configuration (noms seulement) et ce que le dépôt déclare.
    assert_eq!(t["configuration"]["complete"], false);
    assert!(t["configuration"]["manquant"]
        .as_array()
        .unwrap()
        .iter()
        .any(|m| m == "DEPLOY_TRAEFIK_COOLIFY"));
    assert!(t["configuration"]["exemple_env"]
        .as_str()
        .unwrap()
        .contains("COOLIFY_INFRA_TOKEN"));
    let route = &t["depot"]["serveurs"][0]["routes"][0];
    assert_eq!(route["domaine"], "https://hub.example.test");
    assert_eq!(route["source"], "coolify");
    assert_eq!(route["service"], "hub");
    assert_eq!(route["reseau"], "restreint_vpn");
    assert_eq!(route["dns_headscale"], false);
    assert_eq!(route["fichier"], "src/project/hub/compose.yaml");
    assert_eq!(t["depot"]["domaines"]["etat"], "lu");
    assert!(!t.to_string().contains("jeton-secret"));
    assert!(!t.to_string().contains("endpoint.md"));
    let r = get("/api/tasks").await;
    assert!(r["taches"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["id"] == "dep-1" && x["status"] == "running"));

    // Le proxy cesse de donner signe de vie : l'interface présente l'opération et le run comme interrompus.
    let old = (Utc::now() - Duration::minutes(5)).to_rfc3339();
    {
        let c = gateway_db.lock_for_tests();
        c.execute("UPDATE operations SET updated_at = ?1", [&old])
            .unwrap();
        c.execute("UPDATE runs SET updated_at = ?1", [&old])
            .unwrap();
    }
    let t = get("/api/traefik").await;
    assert_eq!(t["simulation"]["disponible"], false);
    assert!(t["simulation"]["raison"]
        .as_str()
        .unwrap()
        .contains("workflow"));
    assert!(t["deploye"].is_object());
    assert_eq!(t["operations"][0]["etat"], "echec");
    assert_eq!(t["verrou"]["verrou"], false);
    let r = get("/api/tasks").await;
    assert!(r["taches"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["id"] == "dep-1" && x["status"] == "interrupted"));
}

/// Coolify de test : une ressource Compose `hub` (UUID `u1`) exposée sur `https://hub.example.test:3000`.
fn fake_coolify() -> String {
    use std::io::{Read, Write};
    let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
    std::thread::spawn(move || {
        for c in l.incoming() {
            let mut c = c.unwrap();
            let mut buf = [0u8; 4096];
            let n = c.read(&mut buf).unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
            let (code, body) = match path.as_str() {
                "/api/v1/services" => ("200 OK", r#"[{"uuid":"u1","name":"hub"}]"#),
                "/api/v1/services/u1" => (
                    "200 OK",
                    r#"{"applications":[{"name":"hub","fqdn":"https://hub.example.test:3000"}],"databases":[]}"#,
                ),
                "/api/v1/applications" | "/api/v1/databases" | "/api/v1/projects" => {
                    ("200 OK", "[]")
                }
                _ => ("404 Not Found", "{}"),
            };
            let _ = c.write_all(format!("HTTP/1.1 {code}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes());
        }
    });
    base
}
