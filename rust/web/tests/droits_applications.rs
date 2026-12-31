//! Page Applications en modèle `Perimetres` : alias résolus par `.coolify.yaml` (serveur + uuid, le nom d'équipe n'est pas comparé),
//! lecture admise dès un périmètre puis restreinte à la portée de l'appelant, actions refusées avec un message qui dit pourquoi.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::access::AccessGrants;
use deployer_domain::deploy::ResourcesConfig;
use deployer_domain::{Identity, Policy};
use deployer_web::auth::{Session, SessionAccess};
use deployer_web::{router, AccessModel, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

const YAML: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  losc-api:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/losc]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$', rollback: true }
  rcl-api:
    serveur: project
    uuid: "bbbbbbbbbbbbbbbbbbbbbbbb"
    depots: [silvainlud/rcl]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$', rollback: true }
"#;

struct Env {
    app: axum::Router,
    sessions: Sessions,
    _repo: tempfile::TempDir,
}

fn env() -> Env {
    let dir = tempfile::tempdir().unwrap();
    let w = |rel: &str, t: &str| {
        let p = dir.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    };
    for path in ["src/project/losc/api", "src/project/rcl"] {
        w(
            &format!("{path}/compose.yaml"),
            "services:\n  s:\n    image: docker.io/x/s:1\n",
        );
    }
    // Comme le dépôt réel : le nom d'équipe du .coolify.yaml (« projet ») n'est pas le suffixe d'environnement de ressources.yaml (« PROJECT »).
    w(
        "src/project/losc/.coolify.yaml",
        "version: 1\nserveur: project\ncoolify: projet\nprojet: { nom: L, uuid: p1 }\nenvironnement: { nom: production, uuid: e1 }\nressources:\n  api: { uuid: aaaaaaaaaaaaaaaaaaaaaaaa, type: application, nom: backend }\n",
    );
    w(
        "src/project/rcl/.coolify.yaml",
        "version: 1\nserveur: project\ncoolify: projet\nprojet: { nom: R, uuid: p2 }\nenvironnement: { nom: production, uuid: e2 }\nressources:\n  .: { uuid: bbbbbbbbbbbbbbbbbbbbbbbb, type: application, nom: rcl }\n",
    );
    let coolify = Arc::new(FakeCoolify::new());
    for u in ["aaaaaaaaaaaaaaaaaaaaaaaa", "bbbbbbbbbbbbbbbbbbbbbbbb"] {
        coolify.set_env_value(u, "IMAGE_TAG", "1.0");
    }
    coolify.set_status("finished", "running:healthy");
    let service = Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
            verifier: Arc::new(StaticVerifier::default()),
            coolify: HashMap::from([(
                "project".to_string(),
                coolify as Arc<dyn deployer_application::deploy::CoolifyDeployer>,
            )]),
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            journal: Arc::new(MemJournal::default()),
            options: ServiceOptions::default(),
        })
        .unwrap(),
    );
    let runs = RunService::new(
        PipelineRegistry::default()
            .with(Arc::new(github_pipelines::DeployPipeline::new(
                service.clone(),
            )))
            .with(Arc::new(UnlockPipeline {
                service: service.clone(),
            }))
            .with(Arc::new(ReadApplicationsPipeline {
                service: Some(service.clone()),
                problem: None,
                coolify_urls: Default::default(),
            })),
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    let repo = Arc::new(FsInfraRepo::new(dir.path()));
    let sessions = Sessions::default().with_model(AccessModel::Perimetres);
    let mut state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo, runs.clone()),
        runs,
        auth: AuthMode::Dev(Identity {
            subject: "dev".into(),
            name: "dev".into(),
            email: None,
            picture: None,
            groups: vec![],
        }),
        policy: Policy::default(),
        sessions: sessions.clone(),
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    };
    state.operations.deployments = Some(service);
    Env {
        app: router(state),
        sessions,
        _repo: dir,
    }
}

fn login(e: &Env, scope: &str, roles: &[&str]) -> String {
    let id = e.sessions.create(Session {
        identity: Identity {
            subject: "u".into(),
            name: "u".into(),
            email: None,
            picture: None,
            groups: vec![],
        },
        role: None,
    });
    let claim = serde_json::json!({"version": 1, "groupes": [{"id": "g", "groupe": "g", "perimetre": scope, "roles": roles}]});
    let (grants, parsed) =
        AccessGrants::from_claim(Some(&claim), Utc::now() + Duration::minutes(30));
    assert!(parsed.unwrap().issues.is_empty());
    e.sessions.set_access(
        &id,
        SessionAccess {
            grants,
            subject: "u".into(),
            refresh_token: None,
            issues: vec![],
        },
    );
    id
}

async fn call(
    e: &Env,
    sid: &str,
    method: &str,
    uri: &str,
    body: Option<serde_json::Value>,
) -> (StatusCode, serde_json::Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, format!("deployer_session={sid}"))
        .header("x-requested-with", "deployer");
    let body = match body {
        Some(v) => {
            b = b.header(header::CONTENT_TYPE, "application/json");
            Body::from(v.to_string())
        }
        None => Body::empty(),
    };
    let r = e.app.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let st = r.status();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    (st, serde_json::from_slice(&bytes).unwrap_or_default())
}

async fn read_apps(e: &Env, sid: &str) -> (StatusCode, serde_json::Value) {
    let (st, v) = call(e, sid, "POST", "/api/tasks", Some(serde_json::json!({"pipeline": "applications-lecture", "params": {"alias_autorises": ["rcl-api"]}}))).await;
    if st != StatusCode::ACCEPTED {
        return (st, v);
    }
    let url = v["resultat"].as_str().unwrap().to_string();
    for _ in 0..200 {
        let (s, v) = call(e, sid, "GET", &url, None).await;
        if s == StatusCode::OK {
            return (s, v);
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("résultat indisponible");
}

#[tokio::test]
async fn reading_applications_is_admitted_on_one_scope_and_limited_to_it() {
    let e = env();
    let losc = login(&e, "losc", &["applications.read", "executions.read"]);
    let (st, v) = read_apps(&e, &losc).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    let aliases: Vec<_> = v["resultat"]["applications"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["alias"].as_str().unwrap().to_string())
        .collect();
    // la valeur « alias_autorises » du client est écrasée : seul le périmètre de l'appelant compte
    assert_eq!(aliases, vec!["losc-api".to_string()], "{v}");
    let all = login(&e, "tous", &["applications.read", "executions.read"]);
    let (_, v) = read_apps(&e, &all).await;
    assert_eq!(v["resultat"]["applications"].as_array().unwrap().len(), 2);
    // sans droit de lecture des applications : refus
    let none = login(&e, "losc", &["diagram.read", "executions.read"]);
    let (st, v) = read_apps(&e, &none).await;
    assert_eq!(
        (st, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("droit_manquant")),
        "{v}"
    );
}

#[tokio::test]
async fn actions_resolve_their_stack_and_explain_refusals() {
    let e = env();
    let losc = login(
        &e,
        "losc",
        &[
            "applications.read",
            "applications.operate",
            "executions.read",
        ],
    );
    let unlock = |alias: &str| {
        Some(serde_json::json!({"pipeline": "deblocage-ressource", "params": {"ressource": alias}}))
    };
    let (st, v) = call(&e, &losc, "POST", "/api/tasks", unlock("losc-api")).await;
    assert_eq!(
        st,
        StatusCode::ACCEPTED,
        "ressource du périmètre acceptée : {v}"
    );
    let (st, v) = call(&e, &losc, "POST", "/api/tasks", unlock("rcl-api")).await;
    assert_eq!(
        (st, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("perimetre_non_couvert")),
        "{v}"
    );
    assert!(
        !v.to_string().contains("rcl"),
        "aucune stack hors droits nommée : {v}"
    );
    let (st, v) = call(&e, &losc, "POST", "/api/tasks", unlock("inconnu")).await;
    assert_eq!(
        (st, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("impact_indetermine")),
        "{v}"
    );
    let reader = login(&e, "losc", &["applications.read", "executions.read"]);
    let (st, v) = call(&e, &reader, "POST", "/api/tasks", unlock("losc-api")).await;
    assert_eq!(
        (
            st,
            v["code"].as_str(),
            v["message"]
                .as_str()
                .map(|m| m.contains("applications.operate"))
        ),
        (StatusCode::FORBIDDEN, Some("droit_manquant"), Some(true)),
        "{v}"
    );
}
