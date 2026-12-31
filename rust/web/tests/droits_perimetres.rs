//! Droits par périmètre appliqués côté serveur (modèle `Perimetres`) : docs/rust/DROITS-PERIMETRES.md §3, §5, §7.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::access::AccessGrants;
use deployer_domain::{Identity, Policy};
use deployer_web::auth::{Session, SessionAccess};
use deployer_web::{router, AccessModel, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;

struct NoCoolify;
#[async_trait::async_trait]
impl deployer_application::CoolifyReader for NoCoolify {
    async fn inventory(&self, _: &[String]) -> deployer_domain::CoolifyInventory {
        Default::default()
    }
}

fn repo_fixture() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let w = |rel: &str, t: &str| {
        let p = d.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    };
    for (path, svc) in [
        ("src/project/losc/api", "api"),
        ("src/project/losc/front", "front"),
        ("src/data2/rcl", "web"),
        ("src/data2/secret", "web"),
    ] {
        w(
            &format!("{path}/compose.yaml"),
            &format!("services:\n  {svc}:\n    image: docker.io/x/{svc}:1\n"),
        );
    }
    w(
        "diagrammes/reseau.yaml",
        "serveurs: {data2: d, project: p}\nexternes: {utilisateurs: U, cloudflare: CF}\nflux:\n  - {de: utilisateurs, vers: project/losc/front, via: public, usage: public-losc}\n  - {de: project/losc/front, vers: project/losc/api, via: local}\n  - {de: cloudflare, vers: data2/secret, via: public, usage: secret-usage}\n  - {de: project/losc/api, vers: data2/rcl, via: tailnet}\n",
    );
    d
}

struct Env {
    app: axum::Router,
    sessions: Sessions,
    _repo: tempfile::TempDir,
}

fn env() -> Env {
    let dir = repo_fixture();
    let repo = Arc::new(FsInfraRepo::new(dir.path()));
    let sessions = Sessions::default().with_model(AccessModel::Perimetres);
    let runs = RunService::new(
        PipelineRegistry::default(),
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    let _ = NoCoolify;
    let state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo.clone(), runs.clone()),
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
    Env {
        app: router(state),
        sessions,
        _repo: dir,
    }
}

/// Session avec les droits d'un claim donné, valable `minutes` (négatif : déjà expirée).
fn login(e: &Env, groupes: serde_json::Value, minutes: i64) -> String {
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
    let claim = serde_json::json!({"version": 1, "groupes": groupes});
    let (grants, parsed) =
        AccessGrants::from_claim(Some(&claim), Utc::now() + Duration::minutes(minutes));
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

async fn get(e: &Env, path: &str, sid: Option<&str>) -> (StatusCode, serde_json::Value) {
    let mut r = Request::get(path);
    if let Some(s) = sid {
        r = r.header(header::COOKIE, format!("deployer_session={s}"));
    }
    let resp = e
        .app
        .clone()
        .oneshot(r.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
    )
}

fn grp(id: &str, scope: serde_json::Value, roles: &[&str]) -> serde_json::Value {
    serde_json::json!({"id": id, "groupe": id, "perimetre": scope, "roles": roles})
}

#[tokio::test]
async fn diagram_shows_only_the_scope_and_never_hidden_links() {
    let e = env();
    let sid = login(
        &e,
        serde_json::json!([grp("a", "losc".into(), &["diagram.read"])]),
        5,
    );
    let (st, body) = get(&e, "/api/diagram", Some(&sid)).await;
    assert_eq!(st, StatusCode::OK);
    let text = body.to_string();
    assert!(text.contains("project/losc/api") && text.contains("public-losc"));
    for hidden in [
        "data2/secret",
        "secret-usage",
        "cloudflare",
        "data2/rcl",
        "\"data2\"",
    ] {
        assert!(!text.contains(hidden), "{hidden} révélé : {text}");
    }
    let flux = body["diagram"]["flux"].as_array().unwrap();
    assert_eq!(
        flux.len(),
        2,
        "le lien losc → rcl a une extrémité masquée : {flux:?}"
    );
}

#[tokio::test]
async fn all_scope_still_hides_nothing_resolved_but_global_rights_do_not_open_the_diagram() {
    let e = env();
    let all = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["diagram.read"])]),
        5,
    );
    let (st, body) = get(&e, "/api/diagram", Some(&all)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["diagram"]["flux"].as_array().unwrap().len(), 4);
    let global = login(
        &e,
        serde_json::json!([grp(
            "g",
            serde_json::Value::Null,
            &["admin.traefik", "admin.pipelines"]
        )]),
        5,
    );
    assert_eq!(
        get(&e, "/api/diagram", Some(&global)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&e, "/api/diagram/status", Some(&global)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&e, "/api/icones", Some(&global)).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn global_sections_need_their_own_global_right() {
    let e = env();
    let scoped = login(
        &e,
        serde_json::json!([grp(
            "a",
            "tous".into(),
            &["applications.operate", "diagram.read"]
        )]),
        5,
    );
    for path in [
        "/api/traefik",
        "/api/pipelines",
        "/api/confirmations",
        "/api/conformite/coolify",
    ] {
        assert_eq!(
            get(&e, path, Some(&scoped)).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let admin = login(
        &e,
        serde_json::json!([grp(
            "g",
            serde_json::Value::Null,
            &["admin.traefik", "admin.pipelines"]
        )]),
        5,
    );
    assert_eq!(
        get(&e, "/api/traefik", Some(&admin)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        get(&e, "/api/pipelines", Some(&admin)).await.0,
        StatusCode::OK
    );
    // droit global présent : la route répond pour sa propre raison (fonction non configurée), pas par un 403
    let conf = login(
        &e,
        serde_json::json!([grp("g", serde_json::Value::Null, &["confirmations.read"])]),
        5,
    );
    assert_eq!(
        get(&e, "/api/confirmations", Some(&conf)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&e, "/api/traefik", Some(&conf)).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn no_session_expired_or_empty_rights_are_refused() {
    let e = env();
    assert_eq!(
        get(&e, "/api/diagram", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let expired = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["diagram.read"])]),
        -1,
    );
    // pas de jeton de renouvellement : session terminée, jamais de droits prolongés
    assert_eq!(
        get(&e, "/api/diagram", Some(&expired)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&e, "/api/diagram", Some(&expired)).await.0,
        StatusCode::UNAUTHORIZED
    );
    let none = login(&e, serde_json::json!([]), 5);
    assert_eq!(
        get(&e, "/api/diagram", Some(&none)).await.0,
        StatusCode::FORBIDDEN
    );
    // utilisateur sans aucun droit : /api/me répond (documentation accessible), sans droit
    let (st, me) = get(&e, "/api/me", Some(&none)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(me["acces"]["modele"], "perimetres");
    assert!(me["acces"]["globaux"].as_array().unwrap().is_empty());
}

#[tokio::test]
async fn routes_not_yet_classified_are_refused_in_the_new_model() {
    let e = env();
    let all = login(
        &e,
        serde_json::json!([
            grp(
                "a",
                "tous".into(),
                &[
                    "applications.operate",
                    "clusters.operate",
                    "keycloak.admin",
                    "docker-images.operate",
                    "crons.operate",
                    "backups.operate",
                    "executions.operate"
                ]
            ),
            grp(
                "g",
                serde_json::Value::Null,
                &["admin.traefik", "admin.pipelines", "access.manage"]
            )
        ]),
        5,
    );
    let (st, body) = get(&e, "/api/docker-images", Some(&all)).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(body["code"], "non_classee");
}

#[tokio::test]
async fn me_reports_scopes_without_cross_product() {
    let e = env();
    let sid = login(
        &e,
        serde_json::json!([
            grp("a", "losc".into(), &["applications.operate"]),
            grp("b", "autre".into(), &["applications.read"])
        ]),
        5,
    );
    let (_, me) = get(&e, "/api/me", Some(&sid)).await;
    let losc: Vec<_> = me["acces"]["perimetres"]["losc"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let autre: Vec<_> = me["acces"]["perimetres"]["autre"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(losc.contains(&"applications.operate") && losc.contains(&"applications.read"));
    assert_eq!(autre, vec!["applications.read"]);
}
