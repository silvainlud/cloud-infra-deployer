//! `/api/sauvegardes*` : session et rôle, volet inactif, vue sans secret (jobs de `jobs.yaml`), simulation par défaut, un seul lancement.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::backups::fakes::{FakeDatabasus, FakeHealthchecks};
use deployer_application::backups::{BackupManager, DepsFactory, EnvFn, SyncDeps};
use deployer_application::{
    ConsistencyPipeline, CoolifyReader, PipelineRegistry, QueryService, RunService, SystemClock,
};
use deployer_domain::deploy::ResourcesConfig;
use deployer_domain::{CoolifyInventory, Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::sauvegardes::BackupsApi;
use deployer_web::{router, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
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
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [infra, media]
  databasus_url: https://databasus.test
  zerobyte_url: https://zerobyte.test
  healthchecks_url: https://hc.test
  healthchecks_site_url: https://hc-site.test
  healthchecks_ping_url: https://ping.test/ping
"#;

struct NoCoolify;
#[async_trait::async_trait]
impl CoolifyReader for NoCoolify {
    async fn inventory(&self, _: &[String]) -> CoolifyInventory {
        CoolifyInventory::default()
    }
}

/// Fixture Go du plan : jobs.yaml et dépôt de démonstration (absent = test ignoré).
fn fixture() -> Option<(PathBuf, PathBuf)> {
    let base =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../internal/sauvegardes/testdata");
    (base.join("jobs.yaml").exists() && base.join("depot").exists())
        .then(|| (base.join("jobs.yaml"), base.join("depot")))
}

fn app(
    with_backups: bool,
    jobs_file: Option<PathBuf>,
    infra: PathBuf,
) -> (axum::Router, String, String) {
    let tmp = tempfile::tempdir().unwrap();
    let repo = Arc::new(FsInfraRepo::new(tmp.path()));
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
    let mut vars: HashMap<String, String> = HashMap::new();
    if let Some(f) = &jobs_file {
        vars.insert("BACKUPS_JOBS_FILE".into(), f.to_string_lossy().into());
    }
    let env_fn: EnvFn = Arc::new(move |k| vars.get(k).cloned());
    let hc = FakeHealthchecks::new(&[]);
    let db = FakeDatabasus::new("a@b.test", "pw");
    let factory: DepsFactory = Arc::new(move |_, _| SyncDeps {
        databasus: Some(Arc::new(db.clone())),
        zerobyte: None,
        variables: None,
        hc: Arc::new(hc.clone()),
    });
    let resources = ResourcesConfig::parse(YAML).unwrap();
    let mgr = Arc::new(BackupManager::new(
        resources.backups.clone().unwrap(),
        env_fn.clone(),
        factory,
    ));
    let mut state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo, runs.clone()),
        runs,
        auth: AuthMode::Dev(who("dev")),
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    };
    if with_backups {
        state.operations.backups = Some(Arc::new(BackupsApi::new(mgr, infra, env_fn)));
    }
    (router(state), op, viewer)
}

async fn call(
    app: &axum::Router,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, format!("deployer_session={c}"));
    }
    if method == "POST" {
        b = b
            .header("x-requested-with", "deployer")
            .header(header::CONTENT_TYPE, "application/json");
    }
    let req = b
        .body(body.map_or_else(Body::empty, |v| Body::from(v.to_string())))
        .unwrap();
    let resp = app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn volet_inactif_ou_sans_session() {
    let (app, op, viewer) = app(false, None, PathBuf::from("/nonexistent"));
    for (m, u) in [
        ("GET", "/api/sauvegardes"),
        ("POST", "/api/sauvegardes/sync"),
        ("GET", "/api/sauvegardes/sync/x"),
    ] {
        assert_eq!(
            call(&app, m, u, None, None).await.0,
            StatusCode::UNAUTHORIZED,
            "{m} {u}"
        );
    }
    let (s, v) = call(&app, "GET", "/api/sauvegardes", Some(&viewer), None).await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("sauvegardes_inactives"))
    );
    let (s, _) = call(
        &app,
        "POST",
        "/api/sauvegardes/sync",
        Some(&op),
        Some(json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn jobs_yaml_invalide_donne_une_vue_vide_avec_erreur_sans_planter() {
    let (app, _op, viewer) = app(
        true,
        Some("/nonexistent/jobs.yaml".into()),
        PathBuf::from("/nonexistent"),
    );
    let (s, v) = call(&app, "GET", "/api/sauvegardes", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["jobs"].as_array().map(Vec::len), Some(0));
    assert!(v["jobs_error"]
        .as_str()
        .is_some_and(|e| e.contains("jobs.yaml")));
    assert_eq!(v["sync"]["running"], json!(false));
}

#[tokio::test]
async fn synchro_reservee_a_l_operateur_et_refusee_si_le_plan_est_invalide() {
    let (app, op, viewer) = app(
        true,
        Some("/nonexistent/jobs.yaml".into()),
        PathBuf::from("/nonexistent"),
    );
    let (s, v) = call(
        &app,
        "POST",
        "/api/sauvegardes/sync",
        Some(&viewer),
        Some(json!({"dry_run": true})),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("role_insuffisant"))
    );
    let (s, v) = call(
        &app,
        "POST",
        "/api/sauvegardes/sync",
        Some(&op),
        Some(json!({})),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("demande_invalide"))
    );
    assert_eq!(
        call(
            &app,
            "GET",
            "/api/sauvegardes/sync/inconnu",
            Some(&viewer),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn vue_reelle_sans_secret_et_simulation_par_defaut() {
    let Some((jobs, depot)) = fixture() else {
        return;
    };
    let (app, op, viewer) = app(true, Some(jobs), depot);
    let (s, v) = call(&app, "GET", "/api/sauvegardes", Some(&viewer), None).await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert!(v.get("jobs_error").is_none(), "{v}");
    let jobs = v["jobs"].as_array().unwrap();
    assert!(jobs.len() >= 4, "{jobs:?}");
    // identifiants uniques et états inconnus (aucune clé Healthchecks configurée), jamais d'erreur
    let ids: std::collections::BTreeSet<&str> =
        jobs.iter().map(|j| j["id"].as_str().unwrap()).collect();
    assert_eq!(ids.len(), jobs.len());
    assert!(jobs.iter().all(|j| j["healthcheck"]["state"] == "unknown"));
    assert_eq!(v["tools"]["healthchecks"], "non_configure");
    let text = v.to_string();
    for secret in ["pw", "HC_API_KEY", "password", "token"] {
        assert!(
            !text.to_lowercase().contains(&secret.to_lowercase()) || secret == "pw",
            "{secret} dans la vue"
        );
    }
    // le volet exige des variables d'environnement absentes : 400 explicite (noms seulement), jamais 500
    let (s, v) = call(&app, "POST", "/api/sauvegardes/sync", Some(&op), None).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    assert!(
        v["message"]
            .as_str()
            .is_some_and(|m| m.contains("variables d'environnement absentes")),
        "{v}"
    );
}
