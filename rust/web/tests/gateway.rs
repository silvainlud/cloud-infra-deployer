//! Routes `/v1/*` du proxy de déploiement : contrat HTTP (statuts, codes d'erreur, en-têtes) avec des faux en mémoire.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_domain::{Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::{gateway_router, router, AppState, AuthMode, GatewayState, Sessions};
use http_body_util::BodyExt;
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

const YAML: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  api-prod:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$', rollback: true }
"#;
const TOKEN: &str = "jeton-github-de-test";

struct Env {
    gw: axum::Router,
    ui: axum::Router,
    op_cookie: String,
    coolify: Arc<FakeCoolify>,
    verifier: Arc<StaticVerifier>,
}

fn claims() -> Claims {
    Claims {
        repository: "silvainlud/api".into(),
        git_ref: "refs/heads/main".into(),
        environment: "production".into(),
        repository_owner_id: "1".into(),
        job_workflow_ref: "silvainlud/api/.github/workflows/d.yml@refs/heads/main".into(),
        actor: "ludwig".into(),
        ..Default::default()
    }
}

fn env(rate_repo: usize) -> Env {
    let runs = Arc::new(MemRunStore::default());
    let coolify = Arc::new(FakeCoolify::new());
    let verifier = Arc::new(StaticVerifier::default().with(TOKEN, claims()));
    let service = DeploymentService::new(ServiceParts {
        config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
        verifier: verifier.clone(),
        coolify: HashMap::from([(
            "project".to_string(),
            coolify.clone() as Arc<dyn CoolifyDeployer>,
        )]),
        clock: Arc::new(ManualClock::new(Utc::now())),
        state_store: Arc::new(MemStateStore::default()),
        runs: runs.clone(),
        journal: Arc::new(MemJournal::default()),
        options: ServiceOptions {
            rate_per_repository: rate_repo,
            ..Default::default()
        },
    })
    .unwrap();
    let gw = gateway_router(GatewayState {
        service: Arc::new(service),
        version: "9.9.9".into(),
        backups: None,
        traefik: None,
        crons: None,
    });

    // Interface sur le même historique de runs.
    let repo = Arc::new(FsInfraRepo::new("/nonexistent"));
    let run_service = RunService::new(PipelineRegistry::default(), runs, Arc::new(SystemClock));
    let sessions = Sessions::default();
    let who = Identity {
        subject: "op".into(),
        name: "op".into(),
        email: None,
        groups: vec![],
    };
    let op_cookie = sessions.create(Session {
        identity: who.clone(),
        role: Some(Role::Operator),
    });
    let ui = router(AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo, run_service.clone()),
        runs: run_service,
        auth: AuthMode::Dev(who),
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    });
    Env {
        gw,
        ui,
        op_cookie,
        coolify,
        verifier,
    }
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    json: serde_json::Value,
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<&str>,
) -> Reply {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let resp = app
        .clone()
        .oneshot(b.body(Body::from(body.unwrap_or("").to_string())).unwrap())
        .await
        .unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        headers,
        json: serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    }
}

fn demand(res: &str, value: &str, key: &str) -> String {
    serde_json::json!({"ressource": res, "valeur": value, "cle_idempotence": key}).to_string()
}

#[tokio::test]
async fn healthz_reports_the_published_version_and_responses_are_never_cached() {
    let e = env(20);
    let r = send(&e.gw, "GET", "/healthz", None, None).await;
    assert_eq!(
        (
            r.status,
            r.json["statut"].as_str(),
            r.json["version"].as_str()
        ),
        (StatusCode::OK, Some("ok"), Some("9.9.9"))
    );
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
    let r = send(&e.gw, "POST", "/v1/deployments", None, Some("{}")).await;
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
}

#[tokio::test]
async fn a_missing_or_bad_token_is_a_uniform_401() {
    let e = env(20);
    for t in [None, Some("mauvais")] {
        let r = send(
            &e.gw,
            "POST",
            "/v1/deployments",
            t,
            Some(&demand("api-prod", "1", "k")),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            r.json,
            serde_json::json!({"code": "jeton_invalide", "message": "jeton absent ou invalide"})
        );
    }
    let r = send(&e.gw, "GET", "/v1/deployments/dep_x", None, None).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn unreachable_github_keys_are_a_retryable_503() {
    let e = env(20);
    *e.verifier.keys_down.lock().unwrap() = true;
    let r = send(
        &e.gw,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "1", "k")),
    )
    .await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("service_indisponible")
        )
    );
}

#[tokio::test]
async fn a_full_deployment_over_http_with_replay_polling_and_rollback() {
    let e = env(20);
    e.coolify
        .set_env_value("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG", "1.0.0");
    let r = send(
        &e.gw,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "2.0.0", "k1")),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    assert_eq!(r.headers[header::CONTENT_TYPE], "application/json");
    let id = r.json["id"].as_str().unwrap().to_string();
    assert_eq!(
        (
            r.json["statut"].as_str(),
            r.json["ancienne_valeur"].as_str()
        ),
        (Some("en_attente"), Some("1.0.0"))
    );

    let replay = send(
        &e.gw,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "2.0.0", "k1")),
    )
    .await;
    assert_eq!(
        (replay.status, &replay.json["id"]),
        (StatusCode::OK, &r.json["id"])
    );

    let conflict = send(
        &e.gw,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "3.0.0", "k2")),
    )
    .await;
    assert_eq!(
        (conflict.status, conflict.json["code"].as_str()),
        (StatusCode::CONFLICT, Some("conflit"))
    );

    e.coolify.set_status("finished", "running:healthy");
    let g = send(
        &e.gw,
        "GET",
        &format!("/v1/deployments/{id}"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(g.status, StatusCode::OK);
    assert_eq!(
        (
            g.json["statut"].as_str(),
            g.json["sante"].as_str(),
            g.json["ressource"].as_str()
        ),
        (Some("termine"), Some("running:healthy"), Some("api-prod"))
    );

    let rb = send(
        &e.gw,
        "POST",
        &format!("/v1/deployments/{id}/rollback"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(rb.status, StatusCode::ACCEPTED);
    assert_eq!(
        e.coolify
            .env("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG")
            .as_deref(),
        Some("1.0.0")
    );
    let again = send(
        &e.gw,
        "POST",
        &format!("/v1/deployments/{id}/rollback"),
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(
        (again.status, &again.json["id"]),
        (StatusCode::OK, &rb.json["id"])
    );
}

#[tokio::test]
async fn error_contract_of_the_documented_failures() {
    let e = env(20);
    let post = |b: String| {
        let gw = e.gw.clone();
        async move { send(&gw, "POST", "/v1/deployments", Some(TOKEN), Some(&b)).await }
    };
    let r = post(demand("inconnue", "1", "k")).await;
    assert_eq!(
        (
            r.status,
            r.json["code"].as_str(),
            r.json["message"].as_str()
        ),
        (
            StatusCode::FORBIDDEN,
            Some("non_autorise"),
            Some("non autorisé")
        )
    );
    let r = post(demand("api-prod", "latest", "k")).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("valeur_refusee"))
    );
    let r = post(r#"{"ressource":"api-prod","valeur":"1","cle_idempotence":"k","extra":1}"#.into())
        .await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("requete_invalide"))
    );
    let big = format!(
        r#"{{"ressource":"api-prod","valeur":"{}","cle_idempotence":"k"}}"#,
        "1".repeat(9000)
    );
    let r = post(big).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("requete_invalide"))
    );
    let r = send(
        &e.gw,
        "GET",
        "/v1/deployments/dep_inconnu",
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("introuvable"))
    );
}

#[tokio::test]
async fn rate_limiting_answers_429_with_retry_after() {
    let e = env(1);
    assert_eq!(
        send(
            &e.gw,
            "POST",
            "/v1/deployments",
            Some(TOKEN),
            Some(&demand("api-prod", "1", "k1"))
        )
        .await
        .status,
        StatusCode::ACCEPTED
    );
    let r = send(
        &e.gw,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "2", "k2")),
    )
    .await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::TOO_MANY_REQUESTS, Some("trop_de_requetes"))
    );
    let retry: u32 = r.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=61).contains(&retry));
}

#[tokio::test]
async fn coolify_failures_are_a_502_without_internal_detail() {
    let e = env(20);
    *e.coolify.fail_deploy.lock().unwrap() =
        Some(CoolifyError::Unavailable("détail interne secret".into()));
    let r = send(
        &e.gw,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "1", "k")),
    )
    .await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::BAD_GATEWAY, Some("coolify_indisponible"))
    );
    let msg = r.json["message"].as_str().unwrap();
    assert!(
        msg.contains("opération dep_") && !msg.contains("secret"),
        "{msg}"
    );
}

#[tokio::test]
async fn gateway_routes_are_not_served_by_the_ui_session_and_vice_versa() {
    let e = env(20);
    // l'interface ne sert pas /v1/*, le proxy ne sert pas /api/*
    let r = send(
        &e.ui,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "1", "k")),
    )
    .await;
    assert_ne!(r.status, StatusCode::ACCEPTED);
    let r = send(&e.gw, "GET", "/api/runs", Some(TOKEN), None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn deployments_show_up_in_the_ui_history_as_github_runs() {
    let e = env(20);
    let r = send(
        &e.gw,
        "POST",
        "/v1/deployments",
        Some(TOKEN),
        Some(&demand("api-prod", "1.0", "k")),
    )
    .await;
    let id = r.json["id"].as_str().unwrap().to_string();
    let cookie = format!("deployer_session={}", e.op_cookie);
    let ui_get = |uri: String| {
        let ui = e.ui.clone();
        let cookie = cookie.clone();
        async move {
            let resp = ui
                .oneshot(
                    Request::builder()
                        .uri(uri)
                        .header(header::COOKIE, cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            let bytes = resp.into_body().collect().await.unwrap().to_bytes();
            serde_json::from_slice::<serde_json::Value>(&bytes).unwrap()
        }
    };
    let list = ui_get("/api/runs".into()).await;
    let item = list
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id.as_str())
        .expect("run présent dans l'historique");
    assert_eq!(item["pipeline"], "deploiement");
    assert_eq!(
        item["trigger"],
        serde_json::json!({"kind": "github", "actor": "ludwig"})
    );
    assert_eq!(item["status"], "running");
    let run = ui_get(format!("/api/runs/{id}")).await;
    assert!(run["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|ev| ev["step"] == "Demande"));
    assert_eq!(run["report"]["steps"][0]["name"], "Déclenchement");
}

#[tokio::test]
async fn every_declared_route_is_actually_served() {
    let e = env(20);
    for (method, path) in deployer_web::gateway::ROUTES {
        if path.starts_with("/v1/sauvegardes")
            || path.starts_with("/v1/traefik")
            || path.starts_with("/v1/crons")
        {
            continue; // volets optionnels : voir tests/gateway_backups.rs et tests/gateway_traefik.rs
        }
        let uri = path.replace("{id}", "x");
        let r = send(&e.gw, method, &uri, None, None).await;
        assert!(
            r.status != StatusCode::NOT_FOUND && r.status != StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path} : {}",
            r.status
        );
    }
    for (method, path) in deployer_web::routes::ROUTES {
        let uri = path.replace("{id}", "x");
        let r = send(&e.ui, method, &uri, None, None).await;
        assert!(
            r.status != StatusCode::NOT_FOUND && r.status != StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path} : {}",
            r.status
        );
    }
}
