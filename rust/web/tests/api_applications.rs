//! Page Applications : lecture par la tâche `applications-lecture`, changement de version par `deploiement-application`, historique par
//! la recherche `GET /api/tasks` (plus de route `/api/applications`).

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
    env_with(true)
}

/// `active: false` : `ressources.yaml` absent, la lecture dit pourquoi.
fn env_with(active: bool) -> Env {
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
            journal: Arc::new(MemJournal::default()),
            options: ServiceOptions::default(),
        })
        .unwrap(),
    );
    let mut pipeline = DeployApplicationPipeline::new(service.clone());
    pipeline.poll = Duration::from_millis(5);
    let run_service = RunService::new(
        PipelineRegistry::default()
            .with(Arc::new(pipeline))
            .with(Arc::new(ReadApplicationsPipeline {
                service: active.then(|| service.clone()),
                problem: Some("ressources.yaml est absent du dépôt lu".into()),
                coolify_urls: [(
                    "PROJECT".to_string(),
                    "https://coolify.example.test".to_string(),
                )]
                .into(),
            })),
        runs,
        Arc::new(SystemClock),
    );
    let repo = Arc::new(FsInfraRepo::new("/nonexistent"));
    let sessions = Sessions::default();
    let who = |n: &str| Identity {
        subject: n.into(),
        name: n.into(),
        email: None,
        picture: None,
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

/// Soumet une tâche et attend son résultat (200) ; renvoie le corps du résultat.
async fn run_task(e: &Env, cookie: &str, pipeline: &str, params: &str) -> serde_json::Value {
    let task = format!(r#"{{"pipeline":"{pipeline}","params":{params}}}"#);
    let (s, v) = call(e, cookie, "POST", "/api/tasks", Some(&task)).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let result = v["resultat"].as_str().unwrap().to_string();
    for _ in 0..200 {
        let (s, v) = call(e, cookie, "GET", &result, None).await;
        if s == StatusCode::OK {
            return v;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("résultat indisponible");
}

#[tokio::test]
async fn la_lecture_est_une_tache_ouverte_au_lecteur() {
    let e = env();
    for cookie in [&e.operator, &e.viewer] {
        let v = run_task(&e, cookie, "applications-lecture", "{}").await;
        assert_eq!(v["statut"], "succeeded", "{v}");
        let a = &v["resultat"]["applications"][0];
        assert_eq!(a["alias"], "api-prod");
        assert_eq!(a["valeur_courante"], "1.0");
        assert_eq!(a["variable"], "IMAGE_TAG");
        assert_eq!(a["motif"], "^[0-9.]+$");
        assert_eq!(a["depots"][0]["url"], "https://github.com/silvainlud/api");
        assert_eq!(a["coolify_url"], "https://coolify.example.test");
    }
    // Les routes d'état d'origine n'existent plus.
    let (s, _) = call(&e, &e.operator, "GET", "/api/applications", None).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn sans_ressources_yaml_la_lecture_reussit_et_dit_pourquoi() {
    let e = env_with(false);
    let v = run_task(&e, &e.viewer, "applications-lecture", "{}").await;
    assert_eq!(v["statut"], "succeeded", "{v}");
    assert_eq!(v["resultat"]["actif"], false);
    assert_eq!(
        v["resultat"]["applications"].as_array().map(Vec::len),
        Some(0)
    );
    assert!(v["resultat"]["raison"]
        .as_str()
        .unwrap()
        .contains("ressources.yaml"));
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
    // État courant : relu par la tâche de lecture.
    let v = run_task(&e, &e.viewer, "applications-lecture", "{}").await;
    assert_eq!(v["resultat"]["applications"][0]["valeur_courante"], "2.0");
    // Historique : la recherche de tâches, filtrée par type et par ressource.
    let (s, v) = call(
        &e,
        &e.viewer,
        "GET",
        "/api/tasks?pipeline=deploiement-application&ressource=api-prod&statut=succeeded&avec=resultat",
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["total"], 1);
    let t = &v["taches"][0];
    assert_eq!(t["status"], "succeeded");
    assert_eq!(t["trigger"]["actor"], "op");
    assert_eq!(t["params"]["valeur"], "2.0");
    assert_eq!(t["resultat"]["valeur"], "2.0");
    let (_, v) = call(&e, &e.viewer, "GET", "/api/tasks?ressource=autre", None).await;
    assert_eq!(v["total"], 0);
}

#[tokio::test]
async fn la_recherche_filtre_trie_et_pagine() {
    let e = env();
    for _ in 0..3 {
        run_task(&e, &e.viewer, "applications-lecture", "{}").await;
    }
    run_task(
        &e,
        &e.operator,
        "deploiement-application",
        r#"{"ressource":"api-prod","valeur":"2.0"}"#,
    )
    .await;
    let get = |q: &str| {
        let q = format!("/api/tasks?{q}");
        let e = &e;
        async move { call(e, &e.viewer, "GET", &q, None).await }
    };
    let (_, v) = get("").await;
    assert_eq!(v["total"], 4);
    // Plusieurs types (OU) et un seul type.
    let (_, v) = get("pipeline=applications-lecture,deploiement-application").await;
    assert_eq!(v["total"], 4);
    let (_, v) = get("pipeline=applications-lecture").await;
    assert_eq!(v["total"], 3);
    // Origine et acteur.
    let (_, v) = get("origine=manual&acteur=lecteur").await;
    assert_eq!(v["total"], 3);
    // Recherche texte : sans casse, sur le type, l'auteur ou la ressource ; se cumule avec les autres filtres.
    let (_, v) = get("q=DEPLOIEMENT").await;
    assert_eq!(v["total"], 1);
    let (_, v) = get("q=api-prod").await;
    assert_eq!(v["total"], 1);
    let (_, v) = get("q=api-prod&pipeline=applications-lecture").await;
    assert_eq!(v["total"], 0);
    let (_, v) = get("q=introuvable-xyz").await;
    assert_eq!(v["total"], 0);
    // Pagination : total inchangé, page bornée.
    let (_, v) = get("pipeline=applications-lecture&limit=2&offset=2&ordre=asc").await;
    assert_eq!(
        (v["total"].as_u64(), v["taches"].as_array().map(Vec::len)),
        (Some(3), Some(1))
    );
    // Exclusion d'un type.
    let (_, v) = get("exclure=applications-lecture").await;
    assert_eq!(v["total"], 1);
    // Tri par type, puis plage de dates.
    let (_, v) = get("tri=pipeline&ordre=asc").await;
    assert_eq!(v["taches"][0]["pipeline"], "applications-lecture");
    let (_, v) = get("depuis=2999-01-01T00:00:00Z").await;
    assert_eq!(v["total"], 0);
    let (_, v) = get("avant=2999-01-01T00:00:00Z").await;
    assert_eq!(v["total"], 4);
    // Sans `avec=resultat`, pas de résultat ; avec, il est joint.
    let (_, v) = get("limit=1").await;
    assert!(v["taches"][0].get("resultat").is_none());
    let (_, v) = get("pipeline=deploiement-application&avec=resultat").await;
    assert_eq!(v["taches"][0]["resultat"]["valeur"], "2.0");
    // Filtres invalides : 400 `filtre_invalide`.
    for q in [
        "statut=nope",
        "tri=nope",
        "ordre=up",
        "depuis=hier",
        "avec=tout",
    ] {
        let (s, v) = get(q).await;
        assert_eq!(
            (s, v["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("filtre_invalide")),
            "{q}"
        );
    }
}
