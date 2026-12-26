//! Client GitHub contre un faux serveur HTTP local : déroulé de l'API, garde-fous et erreurs sans jeton.

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use deployer_adapters::GithubPullRequests;
use deployer_application::confirmations::{
    FileChange, Proposal, PublishError, PullRequestPublisher,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "ghp_secret_token_value";

#[derive(Default)]
struct Fake {
    /// « MÉTHODE chemin » dans l'ordre.
    calls: Mutex<Vec<String>>,
    bodies: Mutex<Vec<(String, Value)>>,
    auth_ok: Mutex<bool>,
    /// Contenu distant de `BACKUPS.md`.
    remote_file: Mutex<String>,
    /// Statut renvoyé par `POST /pulls`.
    pulls_status: Mutex<u16>,
    ref_status: Mutex<u16>,
}

type S = Arc<Fake>;

fn note(s: &S, h: &HeaderMap, call: String, body: Option<Value>) {
    s.calls.lock().unwrap().push(call.clone());
    if let Some(b) = body {
        s.bodies.lock().unwrap().push((call, b));
    }
    let ok =
        h.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"));
    *s.auth_ok.lock().unwrap() = ok;
}

async fn serve(fake: S) -> String {
    let app = Router::new()
        .route("/repos/o/r/git/ref/heads/main", get(|State(s): State<S>, h: HeaderMap| async move {
            note(&s, &h, "GET ref main".into(), None);
            Json(json!({"object": {"sha": "base111"}}))
        }))
        .route("/repos/o/r/git/commits/base111", get(|State(s): State<S>, h: HeaderMap| async move {
            note(&s, &h, "GET commit base".into(), None);
            Json(json!({"tree": {"sha": "tree111"}}))
        }))
        .route("/repos/o/r/contents/{*path}", get(|State(s): State<S>, h: HeaderMap, Path(p): Path<String>, Query(q): Query<HashMap<String, String>>| async move {
            note(&s, &h, format!("GET contents {p} ref={}", q.get("ref").cloned().unwrap_or_default()), None);
            s.remote_file.lock().unwrap().clone()
        }))
        .route("/repos/o/r/git/trees", post(|State(s): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
            note(&s, &h, "POST trees".into(), Some(b));
            Json(json!({"sha": "tree222"}))
        }))
        .route("/repos/o/r/git/commits", post(|State(s): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
            note(&s, &h, "POST commits".into(), Some(b));
            Json(json!({"sha": "commit222"}))
        }))
        .route("/repos/o/r/git/refs", post(|State(s): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
            note(&s, &h, "POST refs".into(), Some(b));
            let st = *s.ref_status.lock().unwrap();
            (StatusCode::from_u16(st).unwrap(), Json(json!({"message": "Reference already exists"})))
        }))
        .route("/repos/o/r/git/refs/heads/{*b}", delete(|State(s): State<S>, h: HeaderMap, Path(b): Path<String>| async move {
            note(&s, &h, format!("DELETE ref {b}"), None);
            StatusCode::NO_CONTENT
        }))
        .route("/repos/o/r/pulls", post(|State(s): State<S>, h: HeaderMap, Json(b): Json<Value>| async move {
            note(&s, &h, "POST pulls".into(), Some(b));
            let st = *s.pulls_status.lock().unwrap();
            (StatusCode::from_u16(st).unwrap(), Json(json!({"html_url": "https://github.com/o/r/pull/7", "number": 7, "message": "Validation Failed"})))
        }))
        .with_state(fake);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    format!("http://{addr}")
}

fn fake() -> S {
    let f = Fake::default();
    *f.remote_file.lock().unwrap() = "avant\n".into();
    *f.pulls_status.lock().unwrap() = 201;
    *f.ref_status.lock().unwrap() = 201;
    Arc::new(f)
}

fn proposal(branch: &str) -> Proposal {
    Proposal {
        branch: branch.into(),
        title: "Titre".into(),
        body: "Corps".into(),
        commit_message: "docs: test".into(),
        changes: vec![FileChange {
            path: "BACKUPS.md".into(),
            before: "avant\n".into(),
            after: "après\n".into(),
        }],
    }
}

#[tokio::test]
async fn creates_one_commit_a_branch_and_a_pull_request_never_touching_main() {
    let f = fake();
    let url = serve(f.clone()).await;
    let gh = GithubPullRequests::new(&url, "o/r", "main", Some(TOKEN.into()));
    let pr = gh
        .propose(&proposal("confirmations/20261225-200000"))
        .await
        .unwrap();
    assert_eq!(
        (pr.number, pr.url.as_str()),
        (7, "https://github.com/o/r/pull/7")
    );
    assert!(*f.auth_ok.lock().unwrap(), "le jeton est envoyé en Bearer");
    let calls = f.calls.lock().unwrap().clone();
    assert_eq!(
        calls,
        [
            "GET ref main",
            "GET commit base",
            "GET contents BACKUPS.md ref=base111",
            "POST trees",
            "POST commits",
            "POST refs",
            "POST pulls"
        ]
    );
    let bodies = f.bodies.lock().unwrap().clone();
    let get = |k: &str| bodies.iter().find(|(c, _)| c == k).unwrap().1.clone();
    assert_eq!(get("POST trees")["base_tree"], "tree111");
    assert_eq!(get("POST trees")["tree"][0]["content"], "après\n");
    assert_eq!(get("POST commits")["parents"], json!(["base111"]));
    assert_eq!(
        get("POST refs")["ref"],
        "refs/heads/confirmations/20261225-200000"
    );
    assert_eq!(get("POST pulls")["base"], "main");
    assert_eq!(get("POST pulls")["head"], "confirmations/20261225-200000");
}

#[tokio::test]
async fn refuses_to_write_the_base_branch_or_a_foreign_prefix() {
    let f = fake();
    let url = serve(f.clone()).await;
    let gh = GithubPullRequests::new(&url, "o/r", "main", Some(TOKEN.into()));
    for b in [
        "main",
        "release",
        "autre/x",
        "liens-coolify/../main",
        "confirmations/../main",
    ] {
        assert!(
            matches!(gh.propose(&proposal(b)).await, Err(PublishError::Remote(_))),
            "{b}"
        );
    }
    assert!(f.calls.lock().unwrap().is_empty(), "aucun appel réseau");
}

#[tokio::test]
async fn accepts_the_four_allowed_branch_prefixes() {
    for b in [
        "liens-coolify/20261226-142301",
        "liens-keycloak/20261226-142301",
        "confirmations/x",
        "conformite/x",
    ] {
        let f = fake();
        let url = serve(f.clone()).await;
        let gh = GithubPullRequests::new(&url, "o/r", "main", Some(TOKEN.into()));
        let r = gh.propose(&proposal(b)).await;
        assert!(r.is_ok(), "{b} : {r:?}");
    }
}

#[tokio::test]
async fn a_remote_file_that_changed_creates_nothing() {
    let f = fake();
    *f.remote_file.lock().unwrap() = "modifié ailleurs\n".into();
    let url = serve(f.clone()).await;
    let gh = GithubPullRequests::new(&url, "o/r", "main", Some(TOKEN.into()));
    let e = gh.propose(&proposal("confirmations/x")).await.unwrap_err();
    assert!(
        matches!(&e, PublishError::Diverged(m) if m.contains("git pull")),
        "{e:?}"
    );
    assert!(!f
        .calls
        .lock()
        .unwrap()
        .iter()
        .any(|c| c.starts_with("POST")));
}

#[tokio::test]
async fn a_failed_pull_request_removes_the_orphan_branch_and_never_leaks_the_token() {
    let f = fake();
    *f.pulls_status.lock().unwrap() = 403;
    let url = serve(f.clone()).await;
    let gh = GithubPullRequests::new(&url, "o/r", "main", Some(TOKEN.into()));
    let e = gh.propose(&proposal("confirmations/x")).await.unwrap_err();
    let PublishError::Remote(m) = e else { panic!() };
    assert!(m.contains("403") && m.contains("Pull requests"), "{m}");
    assert!(!m.contains(TOKEN));
    assert!(f
        .calls
        .lock()
        .unwrap()
        .contains(&"DELETE ref confirmations/x".to_string()));
}

#[tokio::test]
async fn an_existing_branch_is_reported() {
    let f = fake();
    *f.ref_status.lock().unwrap() = 422;
    let url = serve(f.clone()).await;
    let gh = GithubPullRequests::new(&url, "o/r", "main", Some(TOKEN.into()));
    let PublishError::Remote(m) = gh.propose(&proposal("confirmations/x")).await.unwrap_err()
    else {
        panic!()
    };
    assert!(m.contains("422"), "{m}");
    assert!(!f.calls.lock().unwrap().iter().any(|c| c == "POST pulls"));
}

#[tokio::test]
async fn status_explains_a_missing_token_or_a_bad_repo_without_exposing_anything() {
    let none = GithubPullRequests::new("http://x", "o/r", "main", None);
    let s = none.status();
    assert!(!s.disponible && s.raison.unwrap().contains("DEPLOY_GITHUB_TOKEN"));
    assert!(matches!(
        none.propose(&proposal("confirmations/x")).await,
        Err(PublishError::Unavailable(_))
    ));
    let bad = GithubPullRequests::new("http://x", "pas-un-depot", "main", Some(TOKEN.into()));
    assert!(bad.status().raison.unwrap().contains("DEPLOY_GITHUB_REPO"));
    let ok = GithubPullRequests::new("http://x", "o/r", "main", Some(TOKEN.into())).status();
    assert!(ok.disponible);
    assert!(!serde_json::to_string(&ok).unwrap().contains(TOKEN));
}
