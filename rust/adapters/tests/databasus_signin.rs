//! Connexion à Databasus : formats de réponse de `POST /api/v1/sessions` (v3.67.1 : jeton dans le corps ; v3.86.0 : cookie
//! `databasus_session`, aucun jeton dans le corps) et diagnostics d'erreur (jamais de valeur secrète).

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::Router;
use deployer_adapters::HttpDatabasus;
use deployer_application::backups::databasus::DatabasusPort;
use std::sync::{Arc, Mutex};

const SECRET: &str = "valeur-secrete-12345";

#[derive(Clone, Default)]
struct Fake {
    status: u16,
    content_type: &'static str,
    body: String,
    headers: Vec<(&'static str, String)>,
    /// En-têtes `Authorization` et `Cookie` reçus par `/system/version`.
    seen: Arc<Mutex<Vec<(String, String)>>>,
}

async fn sign_in(State(f): State<Fake>) -> Response {
    let mut r = Response::builder()
        .status(StatusCode::from_u16(f.status).unwrap())
        .header(header::CONTENT_TYPE, f.content_type);
    for (n, v) in &f.headers {
        r = r.header(*n, v);
    }
    r.body(axum::body::Body::from(f.body.clone())).unwrap()
}

async fn version(State(f): State<Fake>, h: HeaderMap) -> impl IntoResponse {
    let get = |n| {
        h.get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
            .to_string()
    };
    f.seen
        .lock()
        .unwrap()
        .push((get("authorization"), get("cookie")));
    (
        [(header::CONTENT_TYPE, "application/json")],
        r#"{"version":"3.86.0"}"#,
    )
}

async fn serve(f: Fake) -> (String, Fake) {
    let app = Router::new()
        .route("/api/v1/sessions", post(sign_in))
        .route("/api/v1/system/version", get(version))
        .with_state(f.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, f)
}

fn json_fake(status: u16, body: &str) -> Fake {
    Fake {
        status,
        content_type: "application/json",
        body: body.into(),
        ..Default::default()
    }
}

async fn connect(f: Fake) -> (Result<(), String>, Fake, String) {
    let (url, f) = serve(f).await;
    let db = HttpDatabasus::new(&url);
    let r = db
        .connect("tech@example.test", SECRET)
        .await
        .map_err(|e| e.to_string());
    if r.is_ok() {
        db.version().await.unwrap();
    }
    (r, f, url)
}

#[tokio::test]
async fn old_format_token_in_the_body_is_sent_as_bearer() {
    let (r, f, _) = connect(json_fake(
        200,
        &format!(r#"{{"outcome":"COMPLETED","userId":"u","email":"e","token":"{SECRET}"}}"#),
    ))
    .await;
    r.unwrap();
    let seen = f.seen.lock().unwrap().clone();
    assert_eq!(seen[0].0, format!("Bearer {SECRET}"));
}

#[tokio::test]
async fn v3_86_format_session_cookie_without_token_in_the_body() {
    let mut f = json_fake(200, r#"{"outcome":"COMPLETED","userId":"u-1"}"#);
    f.headers.push((
        "set-cookie",
        "databasus_session=cookie-secret-9; Path=/api; Max-Age=34560000; HttpOnly; Secure; SameSite=Strict".into(),
    ));
    let (r, f, _) = connect(f).await;
    r.unwrap();
    let seen = f.seen.lock().unwrap().clone();
    assert_eq!(seen[0].1, "databasus_session=cookie-secret-9");
    assert_eq!(seen[0].0, "", "pas de Bearer sans jeton");
}

#[tokio::test]
async fn token_without_outcome_is_accepted() {
    let (r, f, _) = connect(json_fake(200, &format!(r#"{{"token":"{SECRET}"}}"#))).await;
    r.unwrap();
    assert_eq!(f.seen.lock().unwrap()[0].0, format!("Bearer {SECRET}"));
}

#[tokio::test]
async fn token_returned_in_a_header_is_accepted() {
    let mut f = json_fake(200, r#"{"outcome":"COMPLETED"}"#);
    f.headers.push(("x-session-token", SECRET.into()));
    let (r, f, _) = connect(f).await;
    r.unwrap();
    assert_eq!(f.seen.lock().unwrap()[0].0, format!("Bearer {SECRET}"));
}

#[tokio::test]
async fn completed_without_any_session_lists_field_and_cookie_names_only() {
    let mut f = json_fake(
        200,
        r#"{"outcome":"COMPLETED","userId":"u-secret-id","autre":"x"}"#,
    );
    f.headers.push((
        "set-cookie",
        "tracking=valeur-cookie-secrete; Path=/".into(),
    ));
    let (r, _, _) = connect(f).await;
    let e = r.unwrap_err();
    assert!(e.contains("outcome « COMPLETED »"), "{e}");
    assert!(e.contains("jeton dans le corps : non"), "{e}");
    assert!(e.contains("autre, outcome, userId"), "{e}");
    assert!(e.contains("cookies reçus : tracking"), "{e}");
    assert!(
        !e.contains("u-secret-id") && !e.contains("valeur-cookie-secrete"),
        "{e}"
    );
    assert!(!e.contains("code par e-mail"), "{e}");
}

#[tokio::test]
async fn real_second_factor_is_named_explicitly() {
    for (outcome, needle) in [
        ("CODE_REQUIRED", "code envoyé par e-mail"),
        (
            "AUTHENTICATOR_CODE_REQUIRED",
            "application d'authentification",
        ),
        ("AUTHENTICATOR_SETUP_REQUIRED", "à configurer"),
    ] {
        let (r, _, _) = connect(json_fake(
            200,
            &format!(r#"{{"outcome":"{outcome}","pendingSignInId":"p"}}"#),
        ))
        .await;
        let e = r.unwrap_err();
        assert!(e.contains("second facteur") && e.contains(needle), "{e}");
    }
}

#[tokio::test]
async fn refused_credentials_turnstile_and_rate_limit_are_told_apart() {
    let mut p = json_fake(401, r#"{"code":"password_incorrect","detail":"mauvais"}"#);
    p.content_type = "application/problem+json";
    let e = connect(p).await.0.unwrap_err();
    assert!(
        e.contains("identifiants refusés") && e.contains("password_incorrect"),
        "{e}"
    );
    assert!(!e.contains(SECRET), "{e}");

    let e = connect(json_fake(
        400,
        r#"{"code":"validation_failed","errors":[{"field":"cloudflareTurnstileToken","detail":"required"}]}"#,
    ))
    .await
    .0
    .unwrap_err();
    assert!(e.contains("Turnstile"), "{e}");

    let e = connect(json_fake(429, r#"{"code":"too_many_requests"}"#))
        .await
        .0
        .unwrap_err();
    assert!(e.contains("trop de tentatives"), "{e}");

    let e = connect(json_fake(403, r#"{"code":"user_deactivated"}"#))
        .await
        .0
        .unwrap_err();
    assert!(e.contains("compte désactivé"), "{e}");
}

#[tokio::test]
async fn html_page_and_redirect_name_the_url_without_credentials() {
    let mut h = json_fake(200, "<!doctype html><html><body>Connexion</body></html>");
    h.content_type = "text/html";
    let (r, _, url) = connect(h).await;
    let e = r.unwrap_err();
    assert!(
        e.contains("page HTML") && e.contains("DATABASUS_URL"),
        "{e}"
    );
    assert!(e.contains(&url), "{e}");

    let mut redir = json_fake(302, "");
    redir.headers.push((
        "location",
        "https://sso.example.test/login?s=secret-q".into(),
    ));
    let (r, _, _) = connect(redir).await;
    let e = r.unwrap_err();
    assert!(e.contains("redirige") && e.contains("HTTP 302"), "{e}");
    assert!(!e.contains("secret-q"), "{e}");

    let mut t = json_fake(200, "pas du json");
    t.content_type = "text/plain";
    let e = connect(t).await.0.unwrap_err();
    assert!(e.contains("corps non JSON"), "{e}");
}

#[tokio::test]
async fn unknown_outcome_reports_the_outcome_and_presence_flags_only() {
    let (r, _, _) = connect(json_fake(200, r#"{"outcome":"MYSTERE","token":""}"#)).await;
    let e = r.unwrap_err();
    assert!(
        e.contains("MYSTERE")
            && e.contains("jeton dans le corps : non")
            && e.contains("cookie de session : non"),
        "{e}"
    );
}
