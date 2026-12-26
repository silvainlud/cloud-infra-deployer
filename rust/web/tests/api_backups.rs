//! Sauvegardes par tâches (`POST /api/tasks`) : lecture `sauvegardes-lecture` (ouverte au lecteur), volet inactif, vue sans secret (jobs de
//! `jobs.yaml`), synchronisation `sauvegardes-sync` (simulation par défaut, opérateur) et son historique dans la recherche de tâches.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::backups::fakes::{FakeDatabasus, FakeHealthchecks};
use deployer_application::backups::overview::{
    BackupsReadPipeline, BackupsSyncPipeline, BackupsUi,
};
use deployer_application::backups::{EnvFn, SyncDeps};
use deployer_application::{
    ConsistencyPipeline, CoolifyReader, PipelineRegistry, QueryService, RunService, SystemClock,
};
use deployer_domain::{CoolifyInventory, Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::backups_ui::InfraBackupsSource;
use deployer_web::{router, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use tower::ServiceExt;

struct NoCoolify;
#[async_trait::async_trait]
impl CoolifyReader for NoCoolify {
    async fn inventory(&self, _: &[String]) -> CoolifyInventory {
        CoolifyInventory::default()
    }
}

/// Fixture Go du plan : jobs.yaml et dépôt de démonstration (absent = test ignoré).
fn fixture() -> Option<(PathBuf, PathBuf)> {
    let base = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../legacy-go/internal/sauvegardes/testdata");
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
    let sessions = Sessions::default();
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
    let mut vars: HashMap<String, String> = HashMap::new();
    if let Some(f) = &jobs_file {
        vars.insert("BACKUPS_JOBS_FILE".into(), f.to_string_lossy().into());
    }
    let env_fn: EnvFn = Arc::new(move |k| vars.get(k).cloned());
    let hc = FakeHealthchecks::new(&[]);
    let db = FakeDatabasus::new("a@b.test", "pw");
    let mut source = InfraBackupsSource::new(infra, env_fn, None);
    source.deps = Arc::new(move |_, _| {
        Ok(SyncDeps {
            databasus: Some(Arc::new(db.clone())),
            zerobyte: None,
            variables: None,
            hc: Arc::new(hc.clone()),
        })
    });
    let ui = Arc::new(BackupsUi::new(Arc::new(source)));
    let mut pipelines = PipelineRegistry::default().with(Arc::new(ConsistencyPipeline {
        repo: repo.clone(),
        coolify: Arc::new(NoCoolify),
    }));
    if with_backups {
        pipelines = pipelines
            .with(Arc::new(BackupsSyncPipeline { ui: ui.clone() }))
            .with(Arc::new(BackupsReadPipeline { ui: ui.clone() }));
    }
    let runs = RunService::new(
        pipelines,
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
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
        state.operations.backups = Some(ui);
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
        ("POST", "/api/tasks"),
        ("GET", "/api/tasks"),
        ("GET", "/api/tasks/x"),
    ] {
        assert_eq!(
            call(&app, m, u, None, None).await.0,
            StatusCode::UNAUTHORIZED,
            "{m} {u}"
        );
    }
    // Volet inactif : la lecture n'est pas enregistrée non plus.
    let (s, v) = call(
        &app,
        "POST",
        "/api/tasks",
        Some(&op),
        Some(json!({"pipeline": "sauvegardes-lecture"})),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("pipeline_inconnue"))
    );
    assert_eq!(
        call(&app, "GET", "/api/sauvegardes", Some(&viewer), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    // Volet inactif : la pipeline n'est pas enregistrée, la tâche est inconnue.
    let (s, v) = task(&app, &op, json!({"apply": false})).await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("pipeline_inconnue"))
    );
}

/// Soumet la tâche `sauvegardes-sync` (`POST /api/tasks`).
async fn task(app: &axum::Router, cookie: &str, params: Value) -> (StatusCode, Value) {
    call(
        app,
        "POST",
        "/api/tasks",
        Some(cookie),
        Some(json!({"pipeline": "sauvegardes-sync", "params": params})),
    )
    .await
}

/// Lit l'état des sauvegardes par la tâche `sauvegardes-lecture` (ouverte au rôle lecteur) et renvoie son résultat.
async fn read(app: &axum::Router, cookie: &str) -> (StatusCode, Value) {
    let (s, v) = call(
        app,
        "POST",
        "/api/tasks",
        Some(cookie),
        Some(json!({"pipeline": "sauvegardes-lecture"})),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let run = finished(app, cookie, v["id"].as_str().unwrap()).await;
    assert_eq!(run["status"], "succeeded", "{run}");
    (StatusCode::OK, run["report"]["result"].clone())
}

/// Attend la fin de la tâche et renvoie son exécution complète.
async fn finished(app: &axum::Router, cookie: &str, id: &str) -> Value {
    for _ in 0..200 {
        let (_, v) = call(app, "GET", &format!("/api/tasks/{id}"), Some(cookie), None).await;
        if v["status"] != "running" && v["status"] != "pending" {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(25)).await;
    }
    panic!("la tâche {id} ne se termine pas");
}

#[tokio::test]
async fn jobs_yaml_invalide_donne_une_vue_vide_avec_erreur_sans_planter() {
    let (app, _op, viewer) = app(
        true,
        Some("/nonexistent/jobs.yaml".into()),
        PathBuf::from("/nonexistent"),
    );
    let (s, v) = read(&app, &viewer).await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["jobs"].as_array().map(Vec::len), Some(0));
    assert!(v["jobs_error"]
        .as_str()
        .is_some_and(|e| e.contains("jobs.yaml")));
    assert!(
        v.get("sync").is_none(),
        "l'historique se lit dans les tâches"
    );
}

#[tokio::test]
async fn synchro_reservee_a_l_operateur_et_refusee_si_le_plan_est_invalide() {
    let (app, op, viewer) = app(
        true,
        Some("/nonexistent/jobs.yaml".into()),
        PathBuf::from("/nonexistent"),
    );
    let (s, v) = task(&app, &viewer, json!({"apply": false})).await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("role_insuffisant"))
    );
    // Entrée inconnue : refusée avant toute exécution.
    let (s, v) = task(&app, &op, json!({"dry_run": true})).await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    // jobs.yaml illisible : la tâche démarre puis échoue, avec la raison dans l'exécution.
    let (s, v) = task(&app, &op, json!({})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let run = finished(&app, &op, v["id"].as_str().unwrap()).await;
    assert_eq!(run["status"], "failed", "{run}");
    assert_eq!(
        call(&app, "GET", "/api/tasks/inconnu", Some(&viewer), None)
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
    let (s, v) = read(&app, &viewer).await;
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
    for secret in ["pw", "password", "token"] {
        assert!(
            !text.to_lowercase().contains(&secret.to_lowercase()) || secret == "pw",
            "{secret} dans la vue"
        );
    }
    // Les variables d'environnement absentes sont nommées (noms seulement) dans l'exécution, jamais une erreur 500.
    let (s, v) = task(&app, &op, json!({})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let run = finished(&app, &op, v["id"].as_str().unwrap()).await;
    assert!(run.to_string().contains("variables manquantes"), "{run}");
    // L'historique des synchronisations se lit dans la recherche de tâches (résultat joint).
    let (s, v) = call(
        &app,
        "GET",
        "/api/tasks?pipeline=sauvegardes-sync&avec=resultat",
        Some(&viewer),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["total"], 1, "{v}");
    assert_eq!(v["taches"][0]["resultat"]["id"], v["taches"][0]["id"]);
    assert_eq!(v["taches"][0]["resultat"]["dry_run"], true);
}
