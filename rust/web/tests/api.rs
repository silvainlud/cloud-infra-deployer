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
        "services:\n  immich-server:\n    image: docker.io/immich-app/immich-server:v3\n",
    );
    w("diagrammes/reseau.yaml", "serveurs: {data2: d}\nexternes: {utilisateurs: U}\nflux:\n  - {de: utilisateurs, vers: data2/immich, via: public, ports_internes: [\"immich-server 2283\"]}\n  - {de: data2/immich/nope, vers: data2/immich, via: local}\n");
    d
}

fn app(repo_dir: &std::path::Path) -> (axum::Router, String, String) {
    app_with_webhook(repo_dir, None)
}

fn app_with_webhook(
    repo_dir: &std::path::Path,
    webhook_secret: Option<&'static str>,
) -> (axum::Router, String, String) {
    app_with_oidc(repo_dir, webhook_secret, None, false)
}

fn app_with_oidc(
    repo_dir: &std::path::Path,
    webhook_secret: Option<&'static str>,
    oidc: Option<deployer_adapters::oidc::OidcConfig>,
    diagnostic: bool,
) -> (axum::Router, String, String) {
    let repo = Arc::new(FsInfraRepo::new(repo_dir));
    let sessions = if diagnostic {
        Sessions::with_diagnostic("2".into(), std::time::Duration::from_secs(300))
    } else {
        Sessions::default()
    };
    let who = |g: &str| Identity {
        subject: g.into(),
        name: g.into(),
        email: None,
        picture: None,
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
    let dbdir = std::env::temp_dir().join(format!(
        "deployer-api-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dbdir).unwrap();
    let compliance = deployer_web::compliance_api::build(
        repo.clone(),
        Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        deployer_adapters::SqliteDb::open(dbdir.join("d.db")).unwrap(),
        None,
        &|_| None,
    );
    let depot = deployer_web::depot_api::build_service(repo.clone(), &|k| {
        (k == "DEPLOYER_REPO_WEBHOOK_SECRET")
            .then(|| webhook_secret.map(String::from))
            .flatten()
    })
    .unwrap();
    let pipelines = PipelineRegistry::default()
        .with(Arc::new(ConsistencyPipeline {
            repo: repo.clone(),
            coolify: Arc::new(NoCoolify),
        }))
        .with(Arc::new(
            deployer_application::task_pipelines::DepotSyncPipeline {
                depot: depot.clone(),
            },
        ))
        .with(Arc::new(
            deployer_application::task_pipelines::CompliancePrPipeline {
                service: compliance.tracking.clone(),
            },
        ));
    let runs = RunService::new(
        pipelines,
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    let state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo.clone(), runs.clone()),
        runs,
        auth: match oidc {
            Some(cfg) => AuthMode::Oidc(Arc::new(deployer_adapters::oidc::OidcClient::new(cfg))),
            None => AuthMode::Dev(who("dev")),
        },
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: deployer_web::routes::OperationViews {
            links: Some(Arc::new(deployer_web::run_links::RunLinks::default())),
            depot: Some(depot),
            compliance: Some(Arc::new(compliance)),
            images: Some(Arc::new(deployer_application::images::ImagesService::new(
                repo.clone(),
                Arc::new(NoRegistry),
                Arc::new(deployer_application::images::MemoryImageCache::new()),
                Arc::new(SystemClock),
                Default::default(),
            ))),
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
    call_body(app, method, uri, cookie, post_header, None).await
}

/// Soumet une tâche (`POST /api/tasks`) sans paramètres.
async fn task(
    app: &axum::Router,
    pipeline: &str,
    cookie: Option<&str>,
    post_header: bool,
) -> (StatusCode, serde_json::Value) {
    let body = serde_json::json!({ "pipeline": pipeline }).to_string();
    call_body(app, "POST", "/api/tasks", cookie, post_header, Some(body)).await
}

async fn call_body(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    post_header: bool,
    body: Option<String>,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, format!("deployer_session={c}"));
    }
    if post_header {
        b = b.header("x-requested-with", "deployer");
    }
    if body.is_some() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    let resp = app
        .clone()
        .oneshot(b.body(body.map_or_else(Body::empty, Body::from)).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

struct NoRegistry;
#[async_trait::async_trait]
impl deployer_application::DockerImageRegistry for NoRegistry {
    async fn tags(
        &self,
        _: &str,
    ) -> Result<deployer_domain::docker_images::view::RepositoryTags, String> {
        Err("registre non joignable dans ce test".into())
    }
    async fn resolve(
        &self,
        _: &str,
        _: &str,
        _: &str,
    ) -> Result<deployer_domain::docker_images::view::ResolvedImage, String> {
        Err("registre non joignable dans ce test".into())
    }
}

#[tokio::test]
async fn inventaire_images_est_authentifie_et_lit_les_references_declarees() {
    let d = repo_fixture();
    let (app, op, _) = app(d.path());
    assert_eq!(
        call(&app, "GET", "/api/docker-images", None, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (status, body) = call(&app, "GET", "/api/docker-images", Some(&op), false).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["images"][0]["reference"],
        "docker.io/immich-app/immich-server:v3"
    );
    assert_eq!(body["images"][0]["declared_tag"], "v3");
    assert_eq!(body["images"][0]["update_policy"], "major");
    // Aucun résultat en cache : tout est en attente, sans appel réseau ni état de réussite inventé.
    assert_eq!(body["images"][0]["status"], "pending");
    assert_eq!(body["images"][0]["versions"]["state"], "pending");
    assert_eq!(body["images"][0]["min_age_seconds"], 172_800);
    assert_eq!(body["cache"]["kind"], "memory");
    assert_eq!(body["busy"], false, "en attente ne veut pas dire en cours");
    let id = body["images"][0]["id"].as_str().unwrap().to_string();
    let (status, entry) = call(
        &app,
        "GET",
        &format!("/api/docker-images/entree?id={id}"),
        Some(&op),
        false,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{entry}");
    assert_eq!(entry["entry"]["id"], id.as_str());
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/docker-images/entree?id=inconnue/x",
            Some(&op),
            false
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn api_requires_session_and_role() {
    let d = repo_fixture();
    let (app, op, viewer) = app(d.path());
    assert_eq!(
        call(&app, "GET", "/api/tasks", None, false).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", "/api/tasks", Some("forged"), false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call(&app, "GET", "/api/tasks", Some(&viewer), false)
            .await
            .0,
        StatusCode::OK
    );
    // viewer ne peut pas lancer ; opérateur sans en-tête CSRF non plus.
    assert_eq!(
        task(&app, "verification-coherence", Some(&viewer), true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        task(&app, "verification-coherence", Some(&op), false)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        task(&app, "inconnue", Some(&op), true).await.0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn diagnostic_step_up_desactive_et_mode_dev_ne_donnent_aucune_validation() {
    let d = repo_fixture();
    let (app, op, _) = app(d.path());
    assert_eq!(
        call(&app, "POST", "/api/step-up-test", Some(&op), true)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(&app, "POST", "/api/step-up-test", None, true).await.0,
        StatusCode::UNAUTHORIZED
    );
    let (dev, op, _) = app_with_oidc(d.path(), None, None, true);
    assert_eq!(
        call(&dev, "POST", "/api/step-up-test", Some(&op), true)
            .await
            .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        call(&dev, "POST", "/api/step-up-test", Some(&op), false)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}

#[tokio::test]
async fn diagnostic_step_up_annule_est_lie_a_la_session_et_non_rejouable() {
    use axum::{
        extract::State,
        routing::{get, post},
        Form, Json,
    };
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Clone)]
    struct Mock {
        issuer: String,
        form: Arc<Mutex<Option<HashMap<String, String>>>>,
    }
    async fn discovery(State(mock): State<Mock>) -> Json<serde_json::Value> {
        Json(serde_json::json!({
            "issuer": mock.issuer,
            "authorization_endpoint": format!("{}/auth", mock.issuer),
            "token_endpoint": format!("{}/token", mock.issuer),
            "jwks_uri": format!("{}/jwks", mock.issuer),
            "pushed_authorization_request_endpoint": format!("{}/par", mock.issuer),
        }))
    }
    async fn par(
        State(mock): State<Mock>,
        Form(form): Form<HashMap<String, String>>,
    ) -> Json<serde_json::Value> {
        *mock.form.lock().unwrap() = Some(form);
        Json(serde_json::json!({"request_uri":"urn:request:test","expires_in":60}))
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let forms = Arc::new(Mutex::new(None));
    let mock = axum::Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/par", post(par))
        .with_state(Mock {
            issuer: issuer.clone(),
            form: forms.clone(),
        });
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let d = repo_fixture();
    let (app, op, viewer) = app_with_oidc(
        d.path(),
        None,
        Some(deployer_adapters::oidc::OidcConfig {
            issuer,
            client_id: "deployer".into(),
            client_secret: None,
            redirect_url: "http://localhost/auth/callback".into(),
            groups_claim: "groups".into(),
        }),
        true,
    );
    let (status, body) = call(&app, "POST", "/api/step-up-test", Some(&op), true).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["url"].as_str().unwrap().contains("request_uri="));
    let form = forms.lock().unwrap().clone().unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&form["claims"]).unwrap()["id_token"]["acr"]
            ["values"][0],
        "2"
    );
    let uri = format!("/auth/callback?error=access_denied&state={}", form["state"]);
    let resp = app
        .clone()
        .oneshot(
            Request::builder()
                .uri(&uri)
                .header(header::COOKIE, format!("deployer_session={op}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::SEE_OTHER);
    let location = resp.headers()[header::LOCATION].to_str().unwrap();
    let id = location.strip_prefix("/diagnostic?step_up_test=").unwrap();
    let body = serde_json::json!({"id": id}).to_string();
    assert_eq!(
        call_body(
            &app,
            "POST",
            "/api/step-up-test/result",
            Some(&viewer),
            true,
            Some(body.clone())
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let (status, result) = call_body(
        &app,
        "POST",
        "/api/step-up-test/result",
        Some(&op),
        true,
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(result["valide"], false);
    assert_eq!(
        call_body(
            &app,
            "POST",
            "/api/step-up-test/result",
            Some(&op),
            true,
            Some(body)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    server.abort();
}

#[tokio::test]
async fn launching_a_pipeline_produces_a_report_and_the_diagram_view_shows_findings() {
    let d = repo_fixture();
    let (app, op, _) = app(d.path());
    let (st, body) = task(&app, "verification-coherence", Some(&op), true).await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let id = body["id"].as_str().unwrap().to_string();
    let mut run = serde_json::Value::Null;
    for _ in 0..100 {
        run = call(&app, "GET", &format!("/api/tasks/{id}"), Some(&op), false)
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
            "Domaines Coolify et DNS Headscale",
            "Vérification : diagramme réseau",
            "Vérification : liaisons Coolify des stacks",
            "Vérification : ressources Coolify",
            "Vérification : VPN et DNS Headscale",
        ]
    );
    let diag = &steps[3];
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
    let (_, list) = call(&app, "GET", "/api/tasks", Some(&op), false).await;
    assert_eq!(list["taches"][0]["id"], id.as_str());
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
async fn traefik_view_needs_a_session_and_is_inactive_by_default() {
    let d = repo_fixture();
    let (app, _op, viewer) = app(d.path());
    for uri in ["/api/traefik"] {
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
        .contains("DEPLOYER_REPO_GIT_URL"));
    // La synchronisation est la tâche `depot-synchronisation` : CSRF, rôle opérateur, puis refus expliqué dans le résultat.
    assert_eq!(
        task(&app, "depot-synchronisation", Some(&op), false)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        task(&app, "depot-synchronisation", Some(&viewer), true)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let (st, v) = task(&app, "depot-synchronisation", Some(&op), true).await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let v = finished(&app, &op, v["id"].as_str().unwrap()).await;
    assert_eq!(
        v["resultat"]["erreur"]["code"],
        "synchronisation_impossible"
    );
    assert_eq!(v["resultat"]["erreur"]["statut"], 409);
}

/// Attend la fin d'une tâche et renvoie son résultat (`GET /api/tasks/{id}/result`).
async fn finished(app: &axum::Router, cookie: &str, id: &str) -> serde_json::Value {
    for _ in 0..100 {
        let (st, v) = call(
            app,
            "GET",
            &format!("/api/tasks/{id}/result"),
            Some(cookie),
            false,
        )
        .await;
        if st == StatusCode::OK {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("la tâche {id} ne se termine pas");
}

async fn webhook(app: &axum::Router, event: &str, body: &str, sig: Option<String>) -> StatusCode {
    let mut b = Request::builder()
        .method("POST")
        .uri("/api/depot/webhook")
        .header("x-github-event", event);
    if let Some(s) = sig {
        b = b.header("x-hub-signature-256", s);
    }
    app.clone()
        .oneshot(b.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap()
        .status()
}

#[tokio::test]
async fn the_push_webhook_needs_a_secret_and_a_valid_signature_but_no_session() {
    let d = repo_fixture();
    let sign = |b: &str| deployer_adapters::webhook_signature::sign("s3cret", b.as_bytes());
    // sans secret configuré : aucune signature n'est acceptée
    let (off, _, _) = app(d.path());
    let b = r#"{"ref":"refs/heads/main"}"#;
    assert_eq!(
        webhook(&off, "push", b, Some(sign(b))).await,
        StatusCode::UNAUTHORIZED
    );
    let (app, _, viewer) = app_with_webhook(d.path(), Some("s3cret"));
    assert_eq!(
        webhook(&app, "push", b, None).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        webhook(&app, "push", b, Some("sha256=00".into())).await,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        webhook(&app, "push", "{}", Some(sign(b))).await,
        StatusCode::UNAUTHORIZED,
        "signature d'un autre corps"
    );
    assert_eq!(
        webhook(&app, "ping", b, Some(sign(b))).await,
        StatusCode::OK
    );
    assert_eq!(
        webhook(&app, "issues", b, Some(sign(b))).await,
        StatusCode::OK
    );
    assert_eq!(
        webhook(&app, "push", b, Some(sign(b))).await,
        StatusCode::ACCEPTED
    );
    // La synchronisation passe par le répartiteur : une exécution `depot-synchronisation` apparaît dans l'historique.
    let mut seen = false;
    for _ in 0..50 {
        let (st, t) = call(&app, "GET", "/api/tasks", Some(&viewer), false).await;
        assert_eq!(st, StatusCode::OK);
        let t = t.to_string();
        if t.contains("depot-synchronisation") && t.contains("github") {
            seen = true;
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(40)).await;
    }
    assert!(seen, "le webhook doit laisser une exécution tracée");
}

#[tokio::test]
async fn compliance_reports_missing_links_and_guards_the_draft_and_the_pull_request() {
    let d = repo_fixture();
    let (app, op, viewer) = app(d.path());
    assert_eq!(
        call(&app, "GET", "/api/conformite/coolify/suivi", None, false)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (st, t) = call(
        &app,
        "GET",
        "/api/conformite/coolify/suivi",
        Some(&viewer),
        false,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(t["total"], 0);
    assert!(t["blocage"]
        .as_str()
        .unwrap()
        .contains("DEPLOY_GITHUB_TOKEN"));
    let (st, v) = call(&app, "GET", "/api/conformite/coolify", Some(&viewer), false).await;
    assert_eq!(st, StatusCode::OK);
    let immich = v["stacks"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["stack"] == "data2/immich")
        .unwrap();
    assert_eq!(immich["etat"], "manquant");
    assert!(immich["proposition"].is_null());
    assert_eq!(v["resume"]["manquants"], 1);
    // brouillon : CSRF, rôle, puis refus expliqué quand aucune correction n'existe (Coolify illisible)
    let put = |cookie: &str, header: bool| {
        let mut b = Request::builder()
            .method("PUT")
            .uri("/api/conformite/coolify/brouillon")
            .header(header::COOKIE, format!("deployer_session={cookie}"))
            .header(header::CONTENT_TYPE, "application/json");
        if header {
            b = b.header("x-requested-with", "deployer");
        }
        b.body(Body::from(r#"{"stack":"data2/immich","action":"ajouter"}"#))
            .unwrap()
    };
    assert_eq!(
        app.clone().oneshot(put(&op, false)).await.unwrap().status(),
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        app.clone()
            .oneshot(put(&viewer, true))
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        app.clone().oneshot(put(&op, true)).await.unwrap().status(),
        StatusCode::CONFLICT
    );
    let pr = "liens-coolify-pull-request";
    assert_eq!(
        task(&app, pr, Some(&viewer), true).await.0,
        StatusCode::FORBIDDEN
    );
    let (st, v) = task(&app, pr, Some(&op), true).await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let v = finished(&app, &op, v["id"].as_str().unwrap()).await;
    assert_eq!(v["resultat"]["erreur"]["statut"], 409);
}

async fn location(app: &axum::Router, uri: &str) -> (StatusCode, String) {
    let r = app
        .clone()
        .oneshot(Request::builder().uri(uri).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let loc = r
        .headers()
        .get(header::LOCATION)
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default();
    (r.status(), loc)
}

#[tokio::test]
async fn login_returns_to_a_safe_next_page_and_ignores_the_rest() {
    let d = repo_fixture();
    let (app, _op, _viewer) = app(d.path());
    let ok = location(&app, "/auth/login?next=%2Fapplications%3Fx%3D1").await;
    assert_eq!(ok.1, "/applications?x=1");
    for bad in [
        "//evil.example",
        "https%3A%2F%2Fevil.example",
        "%2Fauth%2Flogin",
        "%5Cevil",
    ] {
        let (s, loc) = location(&app, &format!("/auth/login?next={bad}")).await;
        assert!(s.is_redirection(), "{bad}");
        assert_eq!(loc, "/", "{bad}");
    }
    assert_eq!(location(&app, "/auth/login").await.1, "/");
}
