//! API de l'onglet « Confirmations » : rôles, en-tête CSRF, brouillon, proposition de pull request (publieur factice).

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::confirmations::fakes::{
    FakeConfigSource, FakePullRequests, MemDraftStore,
};
use deployer_application::confirmations::{ConfirmationService, PublishError};
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::{Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::{router, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const FLOWS: &str =
    "flux:\n  - de: a/x\n    vers: b/y\n    via: public\n    usage: Un\n    a_confirmer: true\n";
const NOTES: &str = "| disque | à confirmer |\n";

struct Ctx {
    app: axum::Router,
    op: String,
    viewer: String,
    github: Arc<FakePullRequests>,
}

fn ctx(github: FakePullRequests, with_service: bool) -> Ctx {
    let dir = tempfile::tempdir().unwrap();
    let repo = Arc::new(FsInfraRepo::new(dir.path()));
    let github = Arc::new(github);
    let service = with_service.then(|| {
        Arc::new(ConfirmationService::new(
            Arc::new(FakeConfigSource::with(&[
                ("diagrammes/reseau.yaml", FLOWS),
                ("BACKUPS.md", NOTES),
            ])),
            Arc::new(MemDraftStore::default()),
            github.clone(),
            Arc::new(SystemClock),
        ))
    });
    let mut pipelines = PipelineRegistry::default();
    if let Some(service) = &service {
        pipelines = pipelines.with(Arc::new(
            deployer_application::task_pipelines::ConfirmationsPrPipeline {
                service: service.clone(),
            },
        ));
    }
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
        picture: None,
        groups: vec![g.into()],
    };
    let op = sessions.create(Session {
        identity: who("admin"),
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
    state.operations.confirmations = service;
    Ctx {
        app: router(state),
        op,
        viewer,
        github,
    }
}

/// Demande la pull request par la tâche `confirmations-pull-request` et ramène le résultat sous l'ancienne forme :
/// `201` et le corps en cas de succès, sinon le code HTTP et l'erreur portés par le résultat.
async fn propose(c: &Ctx, cookie: Option<&str>, csrf: bool) -> (StatusCode, Value) {
    let (s, v) = call(
        c,
        "POST",
        "/api/tasks",
        cookie,
        csrf,
        Some(json!({"pipeline": "confirmations-pull-request"})),
    )
    .await;
    if s != StatusCode::ACCEPTED {
        return (s, v);
    }
    let id = v["id"].as_str().unwrap().to_string();
    for _ in 0..200 {
        let (s, r) = call(
            c,
            "GET",
            &format!("/api/tasks/{id}/result"),
            cookie,
            false,
            None,
        )
        .await;
        if s == StatusCode::OK {
            let res = &r["resultat"];
            return match res.get("erreur") {
                Some(e) => (
                    StatusCode::from_u16(e["statut"].as_u64().unwrap() as u16).unwrap(),
                    e.clone(),
                ),
                None => (StatusCode::CREATED, res.clone()),
            };
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("la tâche {id} ne se termine pas");
}

async fn call(
    c: &Ctx,
    method: &str,
    uri: &str,
    cookie: Option<&str>,
    csrf: bool,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(k) = cookie {
        b = b.header(header::COOKIE, format!("deployer_session={k}"));
    }
    if csrf {
        b = b.header("x-requested-with", "deployer");
    }
    let req = match body {
        Some(v) => b
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(v.to_string()))
            .unwrap(),
        None => b.body(Body::empty()).unwrap(),
    };
    let resp = c.app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn reading_needs_a_session_but_not_the_admin_role() {
    let c = ctx(FakePullRequests::default(), true);
    assert_eq!(
        call(&c, "GET", "/api/confirmations", None, false, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    let (s, v) = call(
        &c,
        "GET",
        "/api/confirmations",
        Some(&c.viewer),
        false,
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["elements"].as_array().unwrap().len(), 2);
    assert_eq!(v["elements"][0]["etat"], "en_attente");
    assert_eq!(v["publication"]["disponible"], true);
}

#[tokio::test]
async fn only_the_admin_decides_and_proposes_and_csrf_header_is_required() {
    let c = ctx(FakePullRequests::default(), true);
    let (_, v) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    let id = v["elements"][0]["id"].as_str().unwrap().to_string();
    let body = json!({"id": id, "decision": "confirme"});
    assert_eq!(
        call(
            &c,
            "PUT",
            "/api/confirmations/decision",
            Some(&c.viewer),
            true,
            Some(body.clone())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call(
            &c,
            "PUT",
            "/api/confirmations/decision",
            Some(&c.op),
            false,
            Some(body.clone())
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        propose(&c, Some(&c.viewer), true).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        propose(&c, Some(&c.op), false).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &c,
            "PUT",
            "/api/confirmations/decision",
            Some(&c.op),
            true,
            Some(json!({"id": id, "decision": "peut-etre"}))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        call(
            &c,
            "PUT",
            "/api/confirmations/decision",
            Some(&c.op),
            true,
            Some(json!({"id": "flux:inconnu:0", "decision": "confirme"}))
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        call(
            &c,
            "PUT",
            "/api/confirmations/decision",
            Some(&c.op),
            true,
            Some(body)
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(
        c.github.proposals.lock().unwrap().is_empty(),
        "rien n'est proposé avant la demande"
    );
}

#[tokio::test]
async fn draft_then_pull_request_end_to_end() {
    let c = ctx(FakePullRequests::default(), true);
    let (_, v) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    let (flux, note) = (
        v["elements"][0]["id"].as_str().unwrap().to_string(),
        v["elements"][1]["id"].as_str().unwrap().to_string(),
    );
    for (id, d) in [(&flux, "infirme"), (&note, "confirme")] {
        let (s, _) = call(
            &c,
            "PUT",
            "/api/confirmations/decision",
            Some(&c.op),
            true,
            Some(json!({"id": id, "decision": d})),
        )
        .await;
        assert_eq!(s, StatusCode::OK);
    }
    let (_, v) = call(
        &c,
        "GET",
        "/api/confirmations",
        Some(&c.viewer),
        false,
        None,
    )
    .await;
    assert_eq!(v["brouillon"]["a_proposer"], 2);
    assert_eq!(v["apercu"].as_array().unwrap().len(), 2);
    assert!(v["apercu"][0]["diff"].as_str().unwrap().contains("@@"));
    // « attente » retire la décision
    call(
        &c,
        "PUT",
        "/api/confirmations/decision",
        Some(&c.op),
        true,
        Some(json!({"id": note, "decision": "attente"})),
    )
    .await;
    let (_, v) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    assert_eq!(v["brouillon"]["a_proposer"], 1);
    let (s, pr) = propose(&c, Some(&c.op), true).await;
    assert_eq!(s, StatusCode::CREATED, "{pr}");
    assert_eq!(
        pr["url"],
        "https://github.com/silvainlud/cloud-infra/pull/1"
    );
    assert!(pr["branche"]
        .as_str()
        .unwrap()
        .starts_with("confirmations/"));
    let sent = c.github.proposals.lock().unwrap().clone();
    assert_eq!(sent.len(), 1);
    assert!(
        sent[0].body.contains("admin"),
        "la personne qui propose est nommée"
    );
    let (_, v) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    assert_eq!(
        v["elements"][0]["proposee"],
        "https://github.com/silvainlud/cloud-infra/pull/1"
    );
    // plus rien à proposer
    assert_eq!(propose(&c, Some(&c.op), true).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn without_a_token_the_proposal_is_refused_with_the_reason() {
    let c = ctx(FakePullRequests::unavailable(), true);
    let (_, v) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    assert_eq!(v["publication"]["disponible"], false);
    assert!(v["publication"]["raison"]
        .as_str()
        .unwrap()
        .contains("DEPLOY_GITHUB_TOKEN"));
    let id = v["elements"][0]["id"].as_str().unwrap();
    call(
        &c,
        "PUT",
        "/api/confirmations/decision",
        Some(&c.op),
        true,
        Some(json!({"id": id, "decision": "confirme"})),
    )
    .await;
    let (s, e) = propose(&c, Some(&c.op), true).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert_eq!(e["code"], "proposition_impossible");
}

#[tokio::test]
async fn a_github_failure_is_a_bad_gateway_and_keeps_the_draft() {
    let c = ctx(FakePullRequests::default(), true);
    *c.github.fail_with.lock().unwrap() = Some(PublishError::Remote("GitHub a répondu 502".into()));
    let (_, v) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    let id = v["elements"][0]["id"].as_str().unwrap();
    call(
        &c,
        "PUT",
        "/api/confirmations/decision",
        Some(&c.op),
        true,
        Some(json!({"id": id, "decision": "confirme"})),
    )
    .await;
    let (s, _) = propose(&c, Some(&c.op), true).await;
    assert_eq!(s, StatusCode::BAD_GATEWAY);
    let (_, v) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    assert_eq!(v["brouillon"]["a_proposer"], 1);
}

#[tokio::test]
async fn an_unconfigured_service_answers_404() {
    let c = ctx(FakePullRequests::default(), false);
    let (s, e) = call(&c, "GET", "/api/confirmations", Some(&c.op), false, None).await;
    assert_eq!(
        (s, e["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("confirmations_inactives"))
    );
}
