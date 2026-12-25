use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::{
    ConsistencyPipeline, CoolifyReader, PipelineRegistry, QueryService, RunService, SystemClock,
};
use deployer_domain::{CoolifyInventory, Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::{router, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;

struct NoCoolify;
#[async_trait::async_trait]
impl CoolifyReader for NoCoolify {
    async fn inventory(&self, _: &[String]) -> CoolifyInventory {
        CoolifyInventory::default()
    }
}

fn repo_fixture() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let w = |rel: &str, t: &str| {
        let p = d.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    };
    w(
        "src/data2/immich/compose.yaml",
        "services:\n  immich-server: {}\n",
    );
    w("diagrammes/reseau.yaml", "serveurs: {data2: d}\nexternes: {utilisateurs: U}\nflux:\n  - {de: utilisateurs, vers: data2/immich, via: public, ports_internes: [\"immich-server 2283\"]}\n  - {de: data2/immich/nope, vers: data2/immich, via: local}\n");
    d
}

fn app(repo_dir: &std::path::Path) -> (axum::Router, String, String) {
    let repo = Arc::new(FsInfraRepo::new(repo_dir));
    let pipelines = PipelineRegistry::default().with(Arc::new(ConsistencyPipeline {
        repo: repo.clone(),
        coolify: Arc::new(NoCoolify),
    }));
    let runs = RunService::new(
        pipelines,
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    let sessions = Sessions::default();
    let who = |g: &str| Identity {
        subject: g.into(),
        name: g.into(),
        email: None,
        groups: vec![g.into()],
    };
    let op = sessions.create(Session {
        identity: who("op"),
        role: Some(Role::Operator),
    });
    let viewer = sessions.create(Session {
        identity: who("v"),
        role: Some(Role::Viewer),
    });
    let depot = deployer_web::depot_api::build_service(repo.clone(), &|_| None).unwrap();
    let state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo.clone(), runs.clone()),
        runs,
        auth: AuthMode::Dev(who("dev")),
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: deployer_web::routes::OperationViews {
            links: Some(Arc::new(deployer_web::run_links::RunLinks::default())),
            depot: Some(depot),
            ..Default::default()
        },
    };
    (router(state), op, viewer)
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    post_header: bool,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, format!("deployer_session={c}"));
    }
    if post_header {
        b = b.header("x-requested-with", "deployer");
    }
    let resp = app
        .clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn api_requires_session_and_role() {
    let d = repo_fixture();
    let (app, op, viewer) = app(d.path());
    assert_eq!(
        call(&app, "GET", "/api/runs", None, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", "/api/runs", Some("forged"), false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", "/api/runs", Some(&viewer), false).await.0,
        StatusCode::OK
    );
    // viewer ne peut pas lancer ; opérateur sans en-tête CSRF non plus.
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/pipelines/verification-coherence/runs",
            Some(&viewer),
            true
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/pipelines/verification-coherence/runs",
            Some(&op),
            false
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &app,
            "POST",
            "/api/pipelines/inconnue/runs",
            Some(&op),
            true
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn launching_a_pipeline_produces_a_report_and_the_diagram_view_shows_findings() {
    let d = repo_fixture();
    let (app, op, _) = app(d.path());
    let (st, body) = call(
        &app,
        "POST",
        "/api/pipelines/verification-coherence/runs",
        Some(&op),
        true,
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let id = body["id"].as_str().unwrap().to_string();
    let mut run = serde_json::Value::Null;
    for _ in 0..100 {
        run = call(&app, "GET", &format!("/api/runs/{id}"), Some(&op), false)
            .await
            .1;
        if run["status"] != "running" {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    assert_eq!(run["status"], "failed", "{run}");
    let codes: Vec<_> = run["report"]["findings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|f| f["code"].as_str().unwrap().to_string())
        .collect();
    assert!(
        codes.contains(&"diagramme-service-inconnu".to_string()),
        "{codes:?}"
    );
    assert!(run["events"].as_array().unwrap().len() >= 6);
    // Une étape par action réelle et par groupe de règles, avec ses éléments.
    let steps = run["report"]["steps"].as_array().unwrap();
    let names: Vec<&str> = steps.iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert_eq!(
        names,
        [
            "Lecture du dépôt",
            "Lecture de Coolify",
            "Vérification : diagramme réseau",
            "Vérification : liaisons Coolify des stacks",
            "Vérification : ressources Coolify",
        ]
    );
    let diag = &steps[2];
    // Liens vers les ressources : la clé d'un dossier du dépôt mène au diagramme.
    assert!(diag["elements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["liens"]
            .as_array()
            .is_some_and(|l| l.iter().any(|x| x["type"] == "diagramme"
                && x["url"]
                    .as_str()
                    .unwrap()
                    .starts_with("/diagramme?stack=data2/immich")))));
    assert_eq!(diag["status"], "warning");
    assert!(diag["items"].as_u64().unwrap() >= 1);
    assert!(diag["elements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|e| e["kind"] == "diagramme-service-inconnu" && e["status"] == "failed"));
    let (_, list) = call(&app, "GET", "/api/runs", Some(&op), false).await;
    assert_eq!(list[0]["id"], id.as_str());
    let (_, view) = call(&app, "GET", "/api/diagram", Some(&op), false).await;
    assert_eq!(view["findings_run"], id.as_str());
    assert_eq!(view["diagram"]["flux"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn diagram_status_is_authenticated_and_never_fails_without_coolify() {
    let d = repo_fixture();
    let (app, _op, viewer) = app(d.path());
    assert_eq!(
        call(&app, "GET", "/api/diagram/status", None, false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (code, body) = call(&app, "GET", "/api/diagram/status", Some(&viewer), false).await;
    assert_eq!(code, StatusCode::OK);
    assert!(body["generated_at"].is_string());
    assert!(body["resources"].is_array());
    assert!(body["unreachable"].is_object());
}

#[tokio::test]
async fn traefik_and_crons_views_need_a_session_and_are_inactive_by_default() {
    let d = repo_fixture();
    let (app, _op, viewer) = app(d.path());
    for uri in ["/api/traefik", "/api/crons"] {
        assert_eq!(
            call(&app, "GET", uri, None, false).await.0,
            StatusCode::UNAUTHORIZED
        );
        let (s, v) = call(&app, "GET", uri, Some(&viewer), false).await;
        assert_eq!(
            (s, v["actif"].as_bool()),
            (StatusCode::OK, Some(false)),
            "{uri}"
        );
        assert_eq!(v["operations"].as_array().map(Vec::len), Some(0));
    }
}

#[tokio::test]
async fn depot_freshness_is_readable_and_the_immediate_sync_is_guarded() {
    let d = repo_fixture();
    let git = d.path().join(".git");
    std::fs::create_dir_all(&git).unwrap();
    std::fs::write(git.join("HEAD"), format!("{}\n", "c".repeat(40))).unwrap();
    let (app, op, viewer) = app(d.path());
    assert_eq!(
        call(&app, "GET", "/api/depot", None, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (st, v) = call(&app, "GET", "/api/depot", Some(&viewer), false).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["revision"]["court"], "ccccccc");
    assert_eq!(v["perime"], false);
    assert_eq!(v["synchro"]["disponible"], false);
    assert!(v["synchro"]["raison"]
        .as_str()
        .unwrap()
        .contains("DEPLOY_GITSYNC_URL"));
    // synchroniser : en-tête CSRF, rôle opérateur, puis webhook absent → 409 expliqué.
    let sync = "/api/depot/synchroniser";
    assert_eq!(
        call(&app, "POST", sync, Some(&op), false).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(&app, "POST", sync, Some(&viewer), true).await.0,
        StatusCode::FORBIDDEN
    );
    let (st, v) = call(&app, "POST", sync, Some(&op), true).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(v["code"], "synchronisation_impossible");
}
