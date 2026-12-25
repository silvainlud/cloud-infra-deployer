//! Routes `/v1/crons/*` : authentification, bloc `crons` de la ressource, une synchronisation par ressource, URL de ping réservées au
//! dépôt qui a lancé la demande, aucun secret dans l'audit.

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::MemRunStore;
use deployer_application::backups::fakes::FakeHealthchecks;
use deployer_application::backups::{
    BackupError, Channel, Check, EnvFn, HealthchecksFactory, HealthchecksPort, Spec,
};
use deployer_application::crons::CronsManager;
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_domain::crons::{validate, CronsFile, Options, Plan};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_web::{gateway_router, GatewayState};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use tower::ServiceExt;

const YAML: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  riftbound-batch:
    serveur: project
    uuid: "dddddddddddddddddddddddd"
    depots: [silvainlud/riftbound-tracker-batch]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
    crons:
      namespace: media
      maximum: 3
      workflows: [".github/workflows/deploy.yml@refs/heads/main"]
  riftbound-api:
    serveur: project
    uuid: "eeeeeeeeeeeeeeeeeeeeeeee"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [infra, media]
  databasus_url: https://databasus.example.test
  healthchecks_url: https://hc.example.test
  healthchecks_ping_url: https://ping.example.test/ping/
"#;
const KEY: &str = "CLE-MEDIA-SECRETE";
const BATCH: &str = "
version: 1
ressource: riftbound-batch
crons:
  prices:
    nom: Prix
    cron: \"0 6 * * *\"
  news:
    nom: Actualités
    periode: 1h
";

fn claims(repo: &str, workflow: &str) -> Claims {
    Claims {
        repository: format!("silvainlud/{repo}"),
        git_ref: "refs/heads/main".into(),
        environment: "production".into(),
        repository_owner_id: "1".into(),
        job_workflow_ref: format!("silvainlud/{repo}/.github/workflows/{workflow}@refs/heads/main"),
        actor: "silvainlud".into(),
        ..Default::default()
    }
}

/// Client Healthchecks dont `list` attend l'ouverture d'une porte (pour tenir une synchronisation en cours).
struct Gated {
    inner: Arc<dyn HealthchecksPort>,
    open: Arc<AtomicBool>,
}

#[async_trait]
impl HealthchecksPort for Gated {
    async fn list(&self) -> Result<Vec<Check>, BackupError> {
        while !self.open.load(Ordering::SeqCst) {
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        self.inner.list().await
    }
    async fn channels(&self) -> Result<Vec<Channel>, BackupError> {
        self.inner.channels().await
    }
    async fn read(&self, s: &str) -> Result<Option<Check>, BackupError> {
        self.inner.read(s).await
    }
    async fn upsert(&self, s: &Spec) -> Result<(Check, bool), BackupError> {
        self.inner.upsert(s).await
    }
    async fn read_uuid(&self, u: &str) -> Result<Option<Check>, BackupError> {
        self.inner.read_uuid(u).await
    }
    async fn update(&self, u: &str, s: &Spec) -> Result<Check, BackupError> {
        self.inner.update(u, s).await
    }
    async fn pause(&self, u: &str) -> Result<(), BackupError> {
        self.inner.pause(u).await
    }
    async fn delete(&self, u: &str) -> Result<(), BackupError> {
        self.inner.delete(u).await
    }
}

struct GatedFactory {
    fake: FakeHealthchecks,
    open: Arc<AtomicBool>,
}

impl HealthchecksFactory for GatedFactory {
    fn client(&self, k: &str) -> Arc<dyn HealthchecksPort> {
        Arc::new(Gated {
            inner: self.fake.client(k),
            open: self.open.clone(),
        })
    }
}

struct Env {
    gw: axum::Router,
    journal: Arc<MemJournal>,
    hc: FakeHealthchecks,
    open: Arc<AtomicBool>,
}

fn env(open: bool, with_key: bool) -> Env {
    let hc = FakeHealthchecks::new(&[KEY]);
    hc.add_channel(
        KEY,
        "11111111-0000-4000-8000-000000000001",
        "Email",
        "email",
    );
    let open = Arc::new(AtomicBool::new(open));
    let resources = ResourcesConfig::parse(YAML).unwrap();
    let vars: HashMap<String, String> = if with_key {
        HashMap::from([("HC_API_KEY_MEDIA".into(), KEY.into())])
    } else {
        HashMap::new()
    };
    let env_fn: EnvFn = Arc::new(move |k| vars.get(k).cloned());
    let crons = CronsManager::new(
        resources.clone(),
        env_fn,
        Arc::new(GatedFactory {
            fake: hc.clone(),
            open: open.clone(),
        }),
    )
    .unwrap();
    let journal = Arc::new(MemJournal::default());
    let verifier = StaticVerifier::default()
        .with("bon", claims("riftbound-tracker-batch", "deploy.yml"))
        .with(
            "autre-workflow",
            claims("riftbound-tracker-batch", "build.yml"),
        )
        .with("autre-depot", claims("riftbound-api", "deploy.yml"));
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
        traefik: None,
        crons: Some(Arc::new(crons)),
    });
    Env {
        gw,
        journal,
        hc,
        open,
    }
}

fn plan(y: &str) -> Plan {
    let r = validate(&CronsFile::parse(y).unwrap(), &Options::default());
    assert!(r.ok(), "{:?}", r.diagnostics);
    r.plan.unwrap()
}

async fn call(
    gw: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<String>,
) -> (StatusCode, axum::http::HeaderMap, String) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let resp = gw
        .clone()
        .oneshot(b.body(body.map_or(Body::empty(), Body::from)).unwrap())
        .await
        .unwrap();
    let (s, h) = (resp.status(), resp.headers().clone());
    (
        s,
        h,
        String::from_utf8(
            resp.into_body()
                .collect()
                .await
                .unwrap()
                .to_bytes()
                .to_vec(),
        )
        .unwrap(),
    )
}

fn body(p: &Plan, extra: Value) -> String {
    let mut d = json!({"commit": "abc1234", "plan": p});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        d[k] = v;
    }
    d.to_string()
}

async fn wait_done(gw: &axum::Router, id: &str) -> Value {
    for _ in 0..300 {
        let (s, _, t) = call(
            gw,
            "GET",
            &format!("/v1/crons/syncs/{id}"),
            Some("bon"),
            None,
        )
        .await;
        let v: Value = serde_json::from_str(&t).unwrap_or(Value::Null);
        if s == StatusCode::OK && v["etat"] != "en_cours" {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("opération non terminée");
}

#[tokio::test]
async fn routes_are_absent_without_the_crons_block() {
    let st = GatewayState {
        service: e_service(),
        version: "t".into(),
        backups: None,
        traefik: None,
        crons: None,
    };
    let (s, _, _) = call(
        &gateway_router(st),
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some("{}".into()),
    )
    .await;
    assert_eq!(s, StatusCode::NOT_FOUND);
}

fn e_service() -> Arc<DeploymentService> {
    Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
            verifier: Arc::new(StaticVerifier::default()),
            coolify: HashMap::from([(
                "project".to_string(),
                Arc::new(FakeCoolify::new()) as Arc<dyn CoolifyDeployer>,
            )]),
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            runs: Arc::new(MemRunStore::default()),
            journal: Arc::new(MemJournal::default()),
            options: ServiceOptions::default(),
        })
        .unwrap(),
    )
}

#[tokio::test]
async fn authorization_is_uniform_and_creates_nothing() {
    let e = env(true, true);
    let c = body(&plan(BATCH), json!({}));
    let (s, ..) = call(&e.gw, "POST", "/v1/crons/syncs", None, Some(c.clone())).await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    for tok in ["autre-workflow", "autre-depot"] {
        let (s, _, t) = call(&e.gw, "POST", "/v1/crons/syncs", Some(tok), Some(c.clone())).await;
        assert!(
            s == StatusCode::FORBIDDEN && !t.contains("workflow") && !t.contains("dépôt"),
            "{tok} : {s} {t}"
        );
    }
    let other = BATCH.replace("riftbound-batch", "riftbound-api");
    let (s, ..) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&plan(&other), json!({}))),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN, "ressource sans bloc crons");
    let (s, ..) = call(&e.gw, "GET", "/v1/crons/syncs/x", Some("autre-depot"), None).await;
    assert!(s == StatusCode::NOT_FOUND || s == StatusCode::FORBIDDEN);
    assert!(e.hc.checks(KEY).is_empty());
}

#[tokio::test]
async fn dry_run_by_default_then_apply_with_ping_urls_for_the_owner_only() {
    let e = env(true, true);
    let p = plan(BATCH);
    let (s, _, t) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&p, json!({}))),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{t}");
    let v: Value = serde_json::from_str(&t).unwrap();
    assert_eq!(v["dry_run"], true, "simulation par défaut");
    let done = wait_done(&e.gw, v["id"].as_str().unwrap()).await;
    assert!(
        done["etat"] == "reussi" && e.hc.checks(KEY).is_empty(),
        "{done}"
    );
    let (s, _, t) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&p, json!({"dry_run": false}))),
    )
    .await;
    assert!(
        s == StatusCode::ACCEPTED && !t.contains("ping.example"),
        "{s} {t}"
    );
    let id = serde_json::from_str::<Value>(&t).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let done = wait_done(&e.gw, &id).await;
    assert!(
        done["etat"] == "reussi" && e.hc.checks(KEY).len() == 2,
        "{done}"
    );
    let (_, _, t) = call(
        &e.gw,
        "GET",
        &format!("/v1/crons/syncs/{id}"),
        Some("bon"),
        None,
    )
    .await;
    assert!(
        t.contains("\"url_ping\":\"https://ping.example.test/ping/00000000-0000-0000-0000-"),
        "{t}"
    );
    assert!(!t.contains("ping//") && !t.contains(KEY), "{t}");
    for tok in ["autre-depot", "autre-workflow"] {
        let (s, _, t) = call(
            &e.gw,
            "GET",
            &format!("/v1/crons/syncs/{id}"),
            Some(tok),
            None,
        )
        .await;
        assert!(
            s != StatusCode::OK && !t.contains("url_ping"),
            "{tok} : {s} {t}"
        );
    }
    // ni URL, ni UUID, ni clé dans l'audit
    let audits = format!("{:?}", e.journal.audits.lock().unwrap());
    for secret in ["ping.example.test", "00000000-0000-0000", KEY, "url_ping"] {
        assert!(!audits.contains(secret), "« {secret} » dans l'audit");
    }
    assert!(audits.contains("plan_sha256"));
    // purge par défaut : un cron retiré disparaît (2 → 1)
    let one = plan(&BATCH.replace("  news:\n    nom: Actualités\n    periode: 1h\n", ""));
    let (_, _, t) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&one, json!({"dry_run": false}))),
    )
    .await;
    let id = serde_json::from_str::<Value>(&t).unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    let done = wait_done(&e.gw, &id).await;
    assert!(
        done["etat"] == "reussi" && e.hc.checks(KEY).len() == 1,
        "{done}"
    );
}

#[tokio::test]
async fn bad_plans_and_bodies_are_refused() {
    let e = env(true, true);
    let p = plan(BATCH);
    let mut forged = p.clone();
    forged.crons[0].slug = "db-keycloak".into();
    forged.sha256 = forged.compute();
    let (s, _, t) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&forged, json!({}))),
    )
    .await;
    assert!(
        s == StatusCode::BAD_REQUEST && t.contains("slug"),
        "{s} {t}"
    );
    let mut bad = p.clone();
    bad.sha256 = "0".repeat(64);
    assert_eq!(
        call(
            &e.gw,
            "POST",
            "/v1/crons/syncs",
            Some("bon"),
            Some(body(&bad, json!({})))
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let many = format!(
        "{BATCH}  a1:\n    nom: a1\n    periode: 1h\n  a2:\n    nom: a2\n    periode: 1h\n"
    );
    let (s, _, t) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&plan(&many), json!({}))),
    )
    .await;
    assert!(
        s == StatusCode::BAD_REQUEST && t.contains("maximum"),
        "{s} {t}"
    );
    let big = format!("{{\"x\":\"{}\"}}", "a".repeat(70 << 10));
    for (name, b) in [
        ("vide", String::new()),
        ("pas du JSON", "{".into()),
        ("sans plan", r#"{"commit":"x"}"#.into()),
        ("sans ressource", r#"{"plan":{"version":1}}"#.into()),
        ("trop gros", big),
    ] {
        let (s, ..) = call(&e.gw, "POST", "/v1/crons/syncs", Some("bon"), Some(b)).await;
        assert!(
            s == StatusCode::BAD_REQUEST || s == StatusCode::PAYLOAD_TOO_LARGE,
            "{name} : {s}"
        );
    }
    // champ inconnu (autre version de l'action) : toléré, le plan est revalidé
    let mut d: Value = serde_json::from_str(&body(&p, json!({}))).unwrap();
    d["nouveau_champ"] = json!(1);
    assert_eq!(
        call(
            &e.gw,
            "POST",
            "/v1/crons/syncs",
            Some("bon"),
            Some(d.to_string())
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    assert!(
        e.hc.checks(KEY).is_empty(),
        "rien n'est créé en simulation ou en refus"
    );
}

#[tokio::test]
async fn the_gateway_needs_the_healthchecks_key_of_the_namespace() {
    let e = env(true, false);
    let (s, _, t) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&plan(BATCH), json!({}))),
    )
    .await;
    assert!(
        s == StatusCode::BAD_REQUEST && t.contains("HC_API_KEY_MEDIA") && !t.contains(KEY),
        "{s} {t}"
    );
}

#[tokio::test]
async fn one_synchronization_per_resource() {
    let e = env(false, true);
    let p = plan(BATCH);
    let (s, ..) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&p, json!({}))),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let (s, h, t) = call(
        &e.gw,
        "POST",
        "/v1/crons/syncs",
        Some("bon"),
        Some(body(&p, json!({}))),
    )
    .await;
    assert!(
        s == StatusCode::CONFLICT && h.contains_key(header::RETRY_AFTER) && t.contains("conflit"),
        "{s} {t}"
    );
    e.open.store(true, Ordering::SeqCst);
}
