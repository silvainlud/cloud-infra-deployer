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
        PipelineRegistry::default().with(Arc::new(deployer_application::ConsistencyPipeline {
            repo: repo.clone(),
            coolify: Arc::new(NoCoolify),
        })),
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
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
    let (st, body) = get(&e, "/api/step-up/abc", Some(&all)).await;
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

async fn post_task(e: &Env, sid: &str, pipeline: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::post("/api/tasks")
        .header(header::COOKIE, format!("deployer_session={sid}"))
        .header("x-requested-with", "deployer")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"pipeline": pipeline}).to_string(),
        ))
        .unwrap();
    let resp = e.app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn task_admission_is_classified_and_checked_per_impact() {
    let e = env();
    // lecteur d'exécutions seulement : ne lance rien
    let reader = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["executions.read"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &reader, "verification-coherence").await.0,
        StatusCode::FORBIDDEN
    );
    // pipeline non classée : refusée même avec tous les droits périmétrés et globaux
    let all = login(
        &e,
        serde_json::json!([
            grp(
                "a",
                "tous".into(),
                &[
                    "applications.operate",
                    "executions.operate",
                    "keycloak.admin",
                    "clusters.operate",
                    "crons.operate"
                ]
            ),
            grp(
                "g",
                serde_json::Value::Null,
                &["admin.pipelines", "admin.traefik", "access.manage"]
            )
        ]),
        5,
    );
    let (st, body) = post_task(&e, &all, "deploiement-retour-arriere").await;
    assert_eq!(
        (st, body["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("non_classee"))
    );
    // globale : droit global requis
    let admin = login(
        &e,
        serde_json::json!([grp("g", serde_json::Value::Null, &["admin.pipelines"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &admin, "verification-coherence").await.0,
        StatusCode::ACCEPTED
    );
    // opération sur tout le dépôt : un seul périmètre ne suffit pas, `tous` oui (la pipeline n'existe pas ici : 404 après admission)
    let losc = login(
        &e,
        serde_json::json!([grp("a", "losc".into(), &["backups.operate"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &losc, "sauvegardes-sync").await.0,
        StatusCode::FORBIDDEN
    );
    let tous = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["backups.operate"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &tous, "sauvegardes-sync").await.0,
        StatusCode::NOT_FOUND
    );
    let tout_sauf_un = login(
        &e,
        serde_json::json!([
            grp("a", "losc".into(), &["backups.operate"]),
            grp("b", "rcl".into(), &["backups.operate"])
        ]),
        5,
    );
    assert_eq!(
        post_task(&e, &tout_sauf_un, "sauvegardes-sync").await.0,
        StatusCode::FORBIDDEN,
        "secret n'est pas couvert"
    );
}

#[tokio::test]
async fn executions_are_filtered_before_count_and_hidden_by_id() {
    let e = env();
    let admin = login(
        &e,
        serde_json::json!([grp("g", serde_json::Value::Null, &["admin.pipelines"])]),
        5,
    );
    let (st, run) = post_task(&e, &admin, "verification-coherence").await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let id = run["id"].as_str().unwrap().to_string();

    // exécution globale : invisible pour un lecteur d'exécutions, même sur `tous`, y compris par identifiant et dans le total
    let tous = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["executions.read"])]),
        5,
    );
    let (st, list) = get(&e, "/api/tasks", Some(&tous)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["total"], 0);
    assert_eq!(
        get(&e, &format!("/api/tasks/{id}"), Some(&tous)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&e, &format!("/api/tasks/{id}/result"), Some(&tous))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // sans droit sur les exécutions : 403 (fonctionnalité), pas 404
    assert_eq!(
        get(&e, "/api/tasks", Some(&admin)).await.0,
        StatusCode::FORBIDDEN
    );

    // administrateur de pipelines + lecture des exécutions : voit les tâches globales
    let both = login(
        &e,
        serde_json::json!([
            grp("a", "losc".into(), &["executions.read"]),
            grp("g", serde_json::Value::Null, &["admin.pipelines"])
        ]),
        5,
    );
    let (_, list) = get(&e, "/api/tasks", Some(&both)).await;
    assert_eq!(list["total"], 1);
    assert_eq!(
        get(&e, &format!("/api/tasks/{id}"), Some(&both)).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn clusters_and_images_need_their_own_read_permission() {
    let e = env();
    let only_diagram = login(
        &e,
        serde_json::json!([grp("d", "losc".into(), &["diagram.read"])]),
        5,
    );
    for path in ["/api/clusters", "/api/clusters/keycloak", "/api/docker-images", "/api/depot", "/api/keycloak", "/api/keycloak/inventaire", "/api/keycloak/liens", "/api/keycloak/audit"] {
        let (st, body) = get(&e, path, Some(&only_diagram)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(body["code"], "droit_manquant", "{path}");
    }
}
