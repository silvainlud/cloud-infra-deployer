//! Clusters en modèle périmétré : l'administrateur « tout le catalogue » (groupe universel tel que le mapper l'émet) lance l'aperçu et
//! atteint la validation du redémarrage ; l'éligibilité affichée est celle de l'admission (aucun groupe de session, aucune règle fantôme).

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use deployer_adapters::oidc::{OidcClient, OidcConfig};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::cluster::*;
use deployer_application::keycloak::MemAudit;
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::access::defaults::default_groups;
use deployer_domain::access::AccessGrants;
use deployer_domain::cluster::{Cluster, ModeEcriture};
use deployer_domain::{Identity, Policy};
use deployer_web::auth::{Session, SessionAccess};
use deployer_web::cluster_api::ClusterWeb;
use deployer_web::{router, AccessModel, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::sync::Arc;
use tower::ServiceExt;

const KEYCLOAK: &str = include_str!("../../../docs/rust/exemples/clusters/keycloak.yaml");

fn repo_fixture() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    for p in [
        "src/data2/keycloak/keycloak",
        "src/data2/keycloak/database",
        "src/project/keycloak/keycloak",
        "src/project/keycloak/database",
    ] {
        let dir = d.path().join(p);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("compose.yaml"),
            "services:\n  s:\n    image: x:1\n",
        )
        .unwrap();
    }
    d
}

struct Env {
    app: axum::Router,
    sessions: Sessions,
    _repo: tempfile::TempDir,
}

async fn env() -> Env {
    let dir = repo_fixture();
    let repo = Arc::new(FsInfraRepo::new(dir.path()));
    let monde = Monde::default();
    for (u, h, g) in [
        ("data2/keycloak/keycloak", "100.64.0.14", true),
        ("project/keycloak/keycloak", "100.64.0.12", true),
        ("data2/keycloak/database", "100.64.0.15", false),
        ("project/keycloak/database", "100.64.0.13", false),
    ] {
        monde
            .membre(&format!("u-{u}"), h)
            .groupe(&format!("u-{u}"), "kc", g);
    }
    let def = Cluster::depuis_yaml("keycloak", KEYCLOAK, &[]).unwrap();
    let audit = Arc::new(MemAudit::default());
    let store = Arc::new(MemRunStore::default());
    let service = ClusterService::new(
        Arc::new(FakeDepotClusters::new(vec![def])),
        Arc::new(FakeCoolifyCluster(monde.clone())),
        Arc::new(FakeControles(monde.clone())),
        audit.clone(),
        store.clone(),
        Arc::new(SystemClock),
        ConfigCluster {
            mode: ModeEcriture::Ecriture,
            modes: Default::default(),
        },
    );
    service.rafraichir().await;
    let cw = Arc::new(ClusterWeb::new(
        service,
        audit,
        vec!["deployer-keycloak-admin".into()],
        Arc::new(|_| None),
        std::time::Duration::from_secs(600),
    ));
    let sessions = Sessions::default().with_model(AccessModel::Perimetres);
    let runs = RunService::new(
        deployer_web::cluster_api::register(PipelineRegistry::default(), &cw),
        store,
        Arc::new(SystemClock),
    );
    let mut state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo, runs.clone()),
        runs,
        auth: AuthMode::Oidc(Arc::new(OidcClient::new(OidcConfig {
            issuer: "https://auth.example.test/realms/x".into(),
            client_id: "deployer".into(),
            client_secret: None,
            redirect_url: "https://d.example.test/auth/callback".into(),
            groups_claim: "groups".into(),
        }))),
        policy: Policy::default(),
        sessions: sessions.clone(),
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    };
    state.operations.clusters = Some(cw);
    Env {
        app: router(state),
        sessions,
        _repo: dir,
    }
}

fn login(e: &Env, groupes: Value) -> String {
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
    let claim = json!({"version": 1, "groupes": groupes});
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

fn default_group(key: &str) -> Value {
    let g = default_groups().into_iter().find(|g| g.key == key).unwrap();
    let roles: Vec<&str> = g.permissions.iter().map(|p| p.as_str()).collect();
    json!([{"id": key, "groupe": g.name, "perimetre": "tous", "universel": true, "roles": roles}])
}

async fn call(
    e: &Env,
    method: &str,
    uri: &str,
    sid: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder()
        .method(method)
        .uri(uri)
        .header(header::COOKIE, format!("deployer_session={sid}"))
        .header("x-requested-with", "deployer");
    if body.is_some() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    let r = e
        .app
        .clone()
        .oneshot(
            b.body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
                .unwrap(),
        )
        .await
        .unwrap();
    let s = r.status();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    (s, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

#[tokio::test]
async fn administrator_can_preview_and_reach_the_restart_validation_without_any_session_group() {
    let e = env().await;
    let sid = login(&e, default_group("administrator"));
    let (st, v) = call(&e, "GET", "/api/clusters/keycloak", &sid, None).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["peut_lancer"], true, "{v}");
    assert!(v["raison_refus"].is_null());
    let (st, v) = call(&e, "GET", "/api/clusters", &sid, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["clusters"][0]["peut_lancer"], true, "{v}");
    // aperçu : admis (aucun rôle_cluster_insuffisant)
    let (st, v) = call(
        &e,
        "POST",
        "/api/tasks",
        &sid,
        Some(json!({"pipeline": "cluster-redemarrage", "params": {"cluster": "keycloak", "apercu": true}})),
    )
    .await;
    assert_ne!(v["code"], "role_cluster_insuffisant", "{st} {v}");
    assert_ne!(v["code"], "droit_manquant", "{st} {v}");
    // redémarrage : admis, il reste la validation Keycloak (step-up)
    let (_, v) = call(
        &e,
        "POST",
        "/api/tasks",
        &sid,
        Some(json!({"pipeline": "cluster-redemarrage", "params": {"cluster": "keycloak", "confirmation": "redemarrer"}})),
    )
    .await;
    assert_eq!(v["code"], "step_up_requis", "{v}");
}

#[tokio::test]
async fn viewer_and_partial_scope_get_a_precise_reason() {
    let e = env().await;
    let sid = login(&e, default_group("viewer"));
    let (_, v) = call(&e, "GET", "/api/clusters/keycloak", &sid, None).await;
    assert_eq!(v["peut_lancer"], false, "{v}");
    assert!(
        v["raison_refus"]
            .as_str()
            .unwrap()
            .contains("clusters.operate"),
        "{v}"
    );
    // un seul périmètre : le cluster couvre deux serveurs, mais une seule stack `keycloak` : couverte
    let partiel = login(
        &e,
        json!([{"id": "a", "groupe": "A", "perimetre": "autre", "roles": ["clusters.read", "clusters.operate"]}]),
    );
    let (st, _) = call(&e, "GET", "/api/clusters/keycloak", &partiel, None).await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "hors périmètre : rien n'est révélé"
    );
}
