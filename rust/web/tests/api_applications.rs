//! Page Applications : `GET /api/applications` et changement de version par `POST /api/tasks` (pipeline `deploiement-application`).

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::deploy::ResourcesConfig;
use deployer_domain::{Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::{router, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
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

struct Env {
    ui: axum::Router,
    operator: String,
    viewer: String,
    coolify: Arc<FakeCoolify>,
}

fn env() -> Env {
    let runs = Arc::new(MemRunStore::default());
    let coolify = Arc::new(FakeCoolify::new());
    coolify.set_env_value("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG", "1.0");
    coolify.set_status("finished", "running:healthy");
    let service = Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
            verifier: Arc::new(StaticVerifier::default()),
            coolify: HashMap::from([(
                "project".to_string(),
                coolify.clone() as Arc<dyn CoolifyDeployer>,
            )]),
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            runs: runs.clone(),
            journal: Arc::new(MemJournal::default()),
            options: ServiceOptions::default(),
        })
        .unwrap(),
    );
    let mut pipeline = DeployApplicationPipeline::new(service.clone());
    pipeline.poll = Duration::from_millis(5);
    let run_service = RunService::new(
        PipelineRegistry::default().with(Arc::new(pipeline)),
        runs,
        Arc::new(SystemClock),
    );
    let repo = Arc::new(FsInfraRepo::new("/nonexistent"));
    let sessions = Sessions::default();
    let who = |n: &str| Identity {
        subject: n.into(),
        name: n.into(),
        email: None,
        groups: vec![],
    };
    let operator = sessions.create(Session {
        identity: who("op"),
        role: Some(Role::Operator),
    });
    let viewer = sessions.create(Session {
        identity: who("lecteur"),
        role: Some(Role::Viewer),
    });
    let mut state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo, run_service.clone()),
        runs: run_service,
        auth: AuthMode::Dev(who("op")),
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    };
    state.operations.deployments = Some(service);
    Env {
        ui: router(state),
        operator,
        viewer,
        coolify,
    }
}

async fn call(
    e: &Env,
    cookie: &str,
    method: &str,
    uri: &str,
    body: Option<&str>,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, format!("deployer_session={cookie}"))
        .header("X-Requested-With", "deployer");
    if body.is_some() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    let r =
        e.ui.clone()
            .oneshot(b.body(Body::from(body.unwrap_or("").to_string())).unwrap())
            .await
            .unwrap();
    let status = r.status();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap_or_default())
}

#[tokio::test]
async fn la_liste_expose_la_valeur_courante_et_le_droit_de_deployer() {
    let e = env();
    let (s, v) = call(&e, &e.operator, "GET", "/api/applications", None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["actif"], true);
    assert_eq!(v["peut_deployer"], true);
    let a = &v["applications"][0];
    assert_eq!(a["alias"], "api-prod");
    assert_eq!(a["valeur_courante"], "1.0");
    assert_eq!(a["variable"], "IMAGE_TAG");
    assert_eq!(a["motif"], "^[0-9.]+$");
    assert_eq!(a["depots"][0]["url"], "https://github.com/silvainlud/api");
    assert!(a["dernier"].is_null());
    let (_, v) = call(&e, &e.viewer, "GET", "/api/applications", None).await;
    assert_eq!(v["peut_deployer"], false);
}

#[tokio::test]
async fn un_lecteur_ne_peut_pas_deployer_et_une_valeur_invalide_est_refusee() {
    let e = env();
    let task = r#"{"pipeline":"deploiement-application","params":{"ressource":"api-prod","valeur":"2.0"}}"#;
    let (s, _) = call(&e, &e.viewer, "POST", "/api/tasks", Some(task)).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let bad = r#"{"pipeline":"deploiement-application","params":{"ressource":"api-prod","valeur":"latest"}}"#;
    let (s, v) = call(&e, &e.operator, "POST", "/api/tasks", Some(bad)).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(v["code"], "entrees_invalides");
    assert_eq!(
        e.coolify
            .env("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG")
            .as_deref(),
        Some("1.0")
    );
}

#[tokio::test]
async fn changement_de_version_de_bout_en_bout() {
    let e = env();
    let task = r#"{"pipeline":"deploiement-application","params":{"ressource":"api-prod","valeur":"2.0"}}"#;
    let (s, v) = call(&e, &e.operator, "POST", "/api/tasks", Some(task)).await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let result = v["resultat"].as_str().unwrap().to_string();
    let mut out = None;
    for _ in 0..200 {
        let (s, v) = call(&e, &e.operator, "GET", &result, None).await;
        if s == StatusCode::OK {
            out = Some(v);
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let v = out.expect("résultat disponible");
    assert_eq!(v["statut"], "succeeded", "{v}");
    assert_eq!(v["resultat"]["ancienne_valeur"], "1.0");
    assert_eq!(v["resultat"]["valeur"], "2.0");
    let (_, v) = call(&e, &e.viewer, "GET", "/api/applications", None).await;
    let a = &v["applications"][0];
    assert_eq!(a["valeur_courante"], "2.0");
    assert_eq!(a["dernier"]["statut"], "succeeded");
    assert_eq!(a["dernier"]["acteur"], "op");
}
