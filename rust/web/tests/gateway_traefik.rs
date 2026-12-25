//! Routes `/v1/traefik/*` : authentification, claims propres à chaque volet, verrou global, idempotence, corps strict.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::{FakeTraefikCoolify, MemRunStore};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::traefik::TraefikManager;
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_domain::traefik::TraefikConfig;
use deployer_web::{gateway_router, GatewayState};
use http_body_util::BodyExt;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

const RESOURCES: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  api-prod:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
"#;

const TRAEFIK: &str = r#"
version: 1
projet_coolify: "proj12345678"
environnement: production
image: ghcr.io/silvainlud/traefik-writer:v1.0.0
cibles:
  project: { serveur: "srvproject01" }
  data2: { serveur: "srvdata2000" }
depots: [silvainlud/cloud-infra]
refs: [refs/heads/main]
environnements: [infra-traefik]
workflows: [".github/workflows/sync-traefik.yml@refs/heads/main"]
proxy:
  workflows: [".github/workflows/sync-proxy.yml@refs/heads/main"]
  environnements: [infra-proxy]
  ordre: [data2, project]
  cibles:
    data2: {}
    project: {}
"#;

// « http: {} »
const LOT: &str =
    r#"{"commit":"abc1234","cibles":{"project":{"fichiers":{"a.yml":"aHR0cDoge30K"}}}}"#;

fn claims(workflow: &str, environment: &str) -> Claims {
    Claims {
        repository: "silvainlud/cloud-infra".into(),
        git_ref: "refs/heads/main".into(),
        environment: environment.into(),
        repository_owner_id: "1".into(),
        job_workflow_ref: format!(
            "silvainlud/cloud-infra/.github/workflows/{workflow}@refs/heads/main"
        ),
        actor: "silvainlud".into(),
        ..Default::default()
    }
}

struct Env {
    gw: axum::Router,
    fake: Arc<FakeTraefikCoolify>,
    journal: Arc<MemJournal>,
    _root: tempfile::TempDir,
}

fn env(with_traefik: bool) -> Env {
    let root = tempfile::tempdir().unwrap();
    let fake = Arc::new(FakeTraefikCoolify::new(root.path(), 3));
    let mut m = TraefikManager::new(TraefikConfig::parse(TRAEFIK).unwrap(), fake.clone(), None);
    m.interval = std::time::Duration::from_millis(1);
    let resources = ResourcesConfig::parse(RESOURCES).unwrap();
    let journal = Arc::new(MemJournal::default());
    let verifier = StaticVerifier::default()
        .with("bon", claims("sync-traefik.yml", "infra-traefik"))
        .with("mauvais", claims("sync-traefik.yml", "production"))
        .with("proxy", claims("sync-proxy.yml", "infra-proxy"));
    let service = DeploymentService::new(ServiceParts {
        config: Arc::new(resources),
        verifier: Arc::new(verifier),
        coolify: HashMap::from([(
            "project".to_string(),
            Arc::new(FakeCoolify::new()) as Arc<dyn CoolifyDeployer>,
        )]),
        clock: Arc::new(ManualClock::new(Utc::now())),
        state_store: Arc::new(MemStateStore::default()),
        runs: Arc::new(MemRunStore::default()),
        journal: journal.clone(),
        options: ServiceOptions::default(),
    })
    .unwrap();
    let gw = gateway_router(GatewayState {
        service: Arc::new(service),
        version: "t".into(),
        backups: None,
        traefik: with_traefik.then(|| Arc::new(m)),
        crons: None,
    });
    Env {
        gw,
        fake,
        journal,
        _root: root,
    }
}

async fn call(
    gw: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: &str,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let resp = gw
        .clone()
        .oneshot(b.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

#[tokio::test]
async fn routes_are_absent_without_configuration() {
    let e = env(false);
    let (s, ..) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("bon"), LOT).await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn authentication_and_pinned_claims() {
    let e = env(true);
    let (s, _, v) = call(&e.gw, "POST", "/v1/traefik/syncs", None, LOT).await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("jeton_invalide"))
    );
    let (s, ..) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("inconnu"), LOT).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    let (s, _, v) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("mauvais"), LOT).await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("non_autorise"))
    );
    assert!(
        !v.to_string().contains("environnement"),
        "la raison ne doit pas fuiter : {v}"
    );
    assert!(e
        .journal
        .audits
        .lock()
        .unwrap()
        .iter()
        .any(|a| a.decision == "refus" && a.code == 403 && a.detail.contains("environnement")));
}

#[tokio::test]
async fn a_second_operation_gets_409_and_an_identical_replay_gets_200() {
    let e = env(true);
    e.fake.block_creations();
    let (s, _, v) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("bon"), LOT).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let id = v["id"].as_str().unwrap().to_string();
    let other =
        r#"{"commit":"def5678","cibles":{"project":{"fichiers":{"a.yml":"aHR0cDoge30K"}}}}"#;
    let (s, h, v2) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("bon"), other).await;
    assert_eq!(s, StatusCode::CONFLICT);
    assert!(
        h.contains_key(header::RETRY_AFTER) && v2["actif"] == id.as_str(),
        "{v2}"
    );
    let (s, ..) = call(
        &e.gw,
        "POST",
        "/v1/traefik/restaurations",
        Some("bon"),
        r#"{"cible":"project","entree":"20261222T100000Z-abc"}"#,
    )
    .await;
    assert_eq!(s, StatusCode::CONFLICT);
    let (s, _, v3) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("bon"), LOT).await;
    assert_eq!((s, v3["id"].as_str()), (StatusCode::OK, Some(id.as_str())));
    let (s, _, st) = call(&e.gw, "GET", "/v1/traefik/etat", Some("bon"), "").await;
    assert!(s == StatusCode::OK && st["verrou"] == true, "{st}");
    let (s, _, op) = call(
        &e.gw,
        "GET",
        &format!("/v1/traefik/syncs/{id}"),
        Some("bon"),
        "",
    )
    .await;
    assert_eq!((s, op["etat"].as_str()), (StatusCode::OK, Some("en_cours")));
    e.fake.unblock();
    for _ in 0..500 {
        let (_, _, op) = call(
            &e.gw,
            "GET",
            &format!("/v1/traefik/syncs/{id}"),
            Some("bon"),
            "",
        )
        .await;
        if op["etat"] != "en_cours" {
            assert_eq!(op["etat"], "reussi", "{op}");
            assert_eq!(op["cibles"]["project"]["resultat"]["ecrits"][0], "a.yml");
            return;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("opération non terminée");
}

#[tokio::test]
async fn invalid_bodies_are_400_and_unknown_operations_404() {
    let e = env(true);
    for (name, body) in [
        (
            "nom piégé",
            r#"{"commit":"c","fichiers":{"../x.yml":"YTogMQo="}}"#,
        ),
        (
            "champ inconnu",
            r#"{"commit":"c","chemin":"/etc","cibles":{}}"#,
        ),
        ("cible inconnue", r#"{"commit":"c","cibles":["x"]}"#),
        (
            "base64 invalide",
            r#"{"commit":"c","cibles":{"project":{"fichiers":{"a.yml":"%%%"}}}}"#,
        ),
        (
            "nom de fichier refusé",
            r#"{"commit":"c","cibles":{"project":{"fichiers":{"../x.yml":"YTogMQo="}}}}"#,
        ),
        ("aucune cible", r#"{"commit":"c","cibles":{}}"#),
    ] {
        let (s, _, v) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("bon"), body).await;
        assert_eq!(s, StatusCode::BAD_REQUEST, "{name} : {v}");
    }
    let (s, ..) = call(
        &e.gw,
        "GET",
        "/v1/traefik/syncs/syn_inconnu",
        Some("bon"),
        "",
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
    let (s, ..) = call(
        &e.gw,
        "POST",
        "/v1/traefik/restaurations",
        Some("bon"),
        r#"{"cible":"project"}"#,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
    let (s, ..) = call(
        &e.gw,
        "POST",
        "/v1/traefik/restaurations",
        Some("bon"),
        r#"{"cible":"inconnue","entree":"x"}"#,
    )
    .await;
    assert_eq!(s, StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_body_over_512_kib_is_413() {
    let e = env(true);
    let big = format!(r#"{{"commit":"{}"}}"#, "a".repeat(600 << 10));
    let (s, _, v) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("bon"), &big).await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::PAYLOAD_TOO_LARGE, Some("corps_trop_volumineux"))
    );
}

#[tokio::test]
async fn the_proxy_part_has_its_own_claims() {
    let e = env(true);
    let body = r#"{"commit":"c","configurations":{"project":"name: x"}}"#;
    // les claims du volet fichiers n'ouvrent pas le volet proxy
    let (s, ..) = call(&e.gw, "POST", "/v1/traefik/proxy", Some("bon"), body).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // compose invalide avec les bons claims : 400, validé avant toute écriture
    let (s, _, v) = call(&e.gw, "POST", "/v1/traefik/proxy", Some("proxy"), body).await;
    assert_eq!(s, StatusCode::BAD_REQUEST, "{v}");
    // et inversement
    let (s, ..) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("proxy"), LOT).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, ..) = call(
        &e.gw,
        "GET",
        "/v1/traefik/proxy/syn_inconnu",
        Some("proxy"),
        "",
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_files_operation_is_not_readable_through_the_proxy_route() {
    let e = env(true);
    let (_, _, v) = call(&e.gw, "POST", "/v1/traefik/syncs", Some("bon"), LOT).await;
    let id = v["id"].as_str().unwrap();
    let (s, ..) = call(
        &e.gw,
        "GET",
        &format!("/v1/traefik/proxy/{id}"),
        Some("proxy"),
        "",
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn every_declared_traefik_route_is_actually_served() {
    let e = env(true);
    for (method, path) in deployer_web::gateway::ROUTES
        .iter()
        .filter(|(_, p)| p.starts_with("/v1/traefik"))
    {
        let (s, ..) = call(&e.gw, method, &path.replace("{id}", "x"), None, "").await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{method} {path}");
    }
}
