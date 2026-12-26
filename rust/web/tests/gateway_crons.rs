//! Tâche `crons-synchronisation` (workflow GitHub) : authentification, bloc `crons` de la ressource, une synchronisation par ressource,
//! URL de ping réservées au dépôt qui a lancé la demande, aucun secret dans l'audit ni dans l'historique.

mod common;

use async_trait::async_trait;
use axum::http::StatusCode;
use chrono::Utc;
use common::{finished, gateway, send, submit};
use deployer_adapters::MemRunStore;
use deployer_application::backups::fakes::FakeHealthchecks;
use deployer_application::backups::{
    BackupError, Channel, Check, EnvFn, HealthchecksFactory, HealthchecksPort, Spec,
};
use deployer_application::crons::CronsManager;
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::github_pipelines::CronsPipeline;
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, RunService, SystemClock};
use deployer_domain::crons::{validate, CronsFile, Options, Plan};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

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

fn service(resources: ResourcesConfig, journal: Arc<MemJournal>) -> Arc<DeploymentService> {
    let verifier = StaticVerifier::default()
        .with("bon", claims("riftbound-tracker-batch", "deploy.yml"))
        .with(
            "autre-workflow",
            claims("riftbound-tracker-batch", "build.yml"),
        )
        .with("autre-depot", claims("riftbound-api", "deploy.yml"));
    Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(resources),
            verifier: Arc::new(verifier),
            coolify: HashMap::from([(
                "project".to_string(),
                Arc::new(FakeCoolify::new()) as Arc<dyn CoolifyDeployer>,
            )]),
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            journal,
            options: ServiceOptions::default(),
        })
        .unwrap(),
    )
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
    let service = service(resources, journal.clone());
    let mut pipeline = CronsPipeline::new(service.clone(), Arc::new(crons));
    pipeline.poll = std::time::Duration::from_millis(5);
    let runs = RunService::new(
        PipelineRegistry::default().with(Arc::new(pipeline)),
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    Env {
        gw: gateway(service, runs),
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

fn params(p: &Plan, extra: Value) -> Value {
    let mut d = json!({"commit": "abc1234", "plan": p});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        d[k] = v;
    }
    d
}

const SYNC: &str = "crons-synchronisation";

#[tokio::test]
async fn the_pipeline_is_absent_without_the_crons_block() {
    let runs = RunService::new(
        PipelineRegistry::default(),
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    let gw = gateway(
        service(ResourcesConfig::parse(YAML).unwrap(), Default::default()),
        runs,
    );
    let r = submit(&gw, Some("bon"), SYNC, &json!({})).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn authorization_is_uniform_and_creates_nothing() {
    let e = env(true, true);
    let c = params(&plan(BATCH), json!({}));
    let r = submit(&e.gw, None, SYNC, &c).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    for tok in ["autre-workflow", "autre-depot"] {
        let r = submit(&e.gw, Some(tok), SYNC, &c).await;
        let t = r.json.to_string();
        assert!(
            r.status == StatusCode::FORBIDDEN && !t.contains("workflow") && !t.contains("dépôt"),
            "{tok} : {} {t}",
            r.status
        );
    }
    let other = BATCH.replace("riftbound-batch", "riftbound-api");
    let r = submit(&e.gw, Some("bon"), SYNC, &params(&plan(&other), json!({}))).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN, "ressource sans bloc crons");
    let r = send(&e.gw, "GET", "/api/tasks/x", Some("autre-depot"), None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    assert!(e.hc.checks(KEY).is_empty());
}

#[tokio::test]
async fn dry_run_by_default_then_apply_with_ping_urls_for_the_owner_only() {
    let e = env(true, true);
    let p = plan(BATCH);
    let r = submit(&e.gw, Some("bon"), SYNC, &params(&p, json!({}))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json);
    let done = finished(&e.gw, "bon", r.json["id"].as_str().unwrap()).await;
    assert_eq!(
        done.json["resultat"]["dry_run"], true,
        "simulation par défaut"
    );
    assert!(
        done.json["resultat"]["etat"] == "reussi" && e.hc.checks(KEY).is_empty(),
        "{}",
        done.json
    );
    let r = submit(
        &e.gw,
        Some("bon"),
        SYNC,
        &params(&p, json!({"dry_run": false})),
    )
    .await;
    assert!(
        r.status == StatusCode::ACCEPTED && !r.json.to_string().contains("ping.example"),
        "{} {}",
        r.status,
        r.json
    );
    let id = r.json["id"].as_str().unwrap().to_string();
    let done = finished(&e.gw, "bon", &id).await;
    assert!(
        done.json["resultat"]["etat"] == "reussi" && e.hc.checks(KEY).len() == 2,
        "{}",
        done.json
    );
    // Le dépôt appelant relit les URL de ping dans le résultat de sa tâche…
    let t = done.json.to_string();
    assert!(
        t.contains("\"url_ping\":\"https://ping.example.test/ping/00000000-0000-0000-0000-"),
        "{t}"
    );
    assert!(!t.contains("ping//") && !t.contains(KEY), "{t}");
    // …mais elles ne sont ni dans la tâche enregistrée (visible de l'interface), ni lisibles par un autre dépôt.
    let full = send(&e.gw, "GET", &format!("/api/tasks/{id}"), Some("bon"), None).await;
    assert!(!full.json.to_string().contains("url_ping"), "{}", full.json);
    assert!(
        !full.json.to_string().contains("ping.example"),
        "{}",
        full.json
    );
    // Le rapport par cron (sans URL) est enregistré : la page Crons le lit avec `GET /api/tasks?pipeline=…&avec=resultat`.
    assert_eq!(
        full.json["report"]["result"]["rapport"]["elements"]
            .as_array()
            .map(Vec::len),
        Some(2),
        "{}",
        full.json
    );
    for tok in ["autre-depot"] {
        for path in [
            format!("/api/tasks/{id}"),
            format!("/api/tasks/{id}/result"),
        ] {
            let r = send(&e.gw, "GET", &path, Some(tok), None).await;
            assert!(
                r.status == StatusCode::NOT_FOUND && !r.json.to_string().contains("url_ping"),
                "{tok} {path} : {} {}",
                r.status,
                r.json
            );
        }
    }
    // ni URL, ni UUID, ni clé dans l'audit
    let audits = format!("{:?}", e.journal.audits.lock().unwrap());
    for secret in ["ping.example.test", "00000000-0000-0000", KEY, "url_ping"] {
        assert!(!audits.contains(secret), "« {secret} » dans l'audit");
    }
    assert!(audits.contains("plan_sha256"));
    // purge par défaut : un cron retiré disparaît (2 → 1)
    let one = plan(&BATCH.replace("  news:\n    nom: Actualités\n    periode: 1h\n", ""));
    let r = submit(
        &e.gw,
        Some("bon"),
        SYNC,
        &params(&one, json!({"dry_run": false})),
    )
    .await;
    let done = finished(&e.gw, "bon", r.json["id"].as_str().unwrap()).await;
    assert!(
        done.json["resultat"]["etat"] == "reussi" && e.hc.checks(KEY).len() == 1,
        "{}",
        done.json
    );
}

/// Soumet et rend le refus : à l'admission (statut HTTP) ou, après l'exécution, dans le résultat (`erreur.statut`).
async fn refusal(e: &Env, p: Value) -> (u16, String) {
    let r = submit(&e.gw, Some("bon"), SYNC, &p).await;
    if r.status != StatusCode::ACCEPTED {
        return (r.status.as_u16(), r.json.to_string());
    }
    let done = finished(&e.gw, "bon", r.json["id"].as_str().unwrap()).await;
    let status = done.json["resultat"]["erreur"]["statut"]
        .as_u64()
        .unwrap_or(0) as u16;
    (status, done.json.to_string())
}

#[tokio::test]
async fn bad_plans_and_inputs_are_refused() {
    let e = env(true, true);
    let p = plan(BATCH);
    let mut forged = p.clone();
    forged.crons[0].slug = "db-keycloak".into();
    forged.sha256 = forged.compute();
    let (s, t) = refusal(&e, params(&forged, json!({}))).await;
    assert!(s == 400 && t.contains("slug"), "{s} {t}");
    let mut bad = p.clone();
    bad.sha256 = "0".repeat(64);
    assert_eq!(refusal(&e, params(&bad, json!({}))).await.0, 400);
    let many = format!(
        "{BATCH}  a1:\n    nom: a1\n    periode: 1h\n  a2:\n    nom: a2\n    periode: 1h\n"
    );
    let (s, t) = refusal(&e, params(&plan(&many), json!({}))).await;
    assert!(s == 400 && t.contains("maximum"), "{s} {t}");
    let big = json!({"commit": "a".repeat(70 << 10), "plan": {"ressource": "riftbound-batch"}});
    for (name, b) in [
        ("sans plan", json!({"commit": "x"})),
        ("sans ressource", json!({"plan": {"version": 1}})),
        ("trop gros", big),
        (
            "champ inconnu",
            json!({"nouveau_champ": 1, "plan": {"ressource": "riftbound-batch"}}),
        ),
    ] {
        let (s, t) = refusal(&e, b).await;
        assert!(s == 422, "{name} : {s} {t}");
    }
    assert!(
        e.hc.checks(KEY).is_empty(),
        "rien n'est créé en simulation ou en refus"
    );
}

#[tokio::test]
async fn the_gateway_needs_the_healthchecks_key_of_the_namespace() {
    let e = env(true, false);
    let (s, t) = refusal(&e, params(&plan(BATCH), json!({}))).await;
    assert!(
        s == 400 && t.contains("HC_API_KEY_MEDIA") && !t.contains(KEY),
        "{s} {t}"
    );
}

#[tokio::test]
async fn one_synchronization_per_resource() {
    let e = env(false, true);
    let p = plan(BATCH);
    let r = submit(&e.gw, Some("bon"), SYNC, &params(&p, json!({}))).await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let r2 = submit(&e.gw, Some("bon"), SYNC, &params(&p, json!({}))).await;
    assert!(
        r2.status == StatusCode::CONFLICT && r2.json["code"] == "deja_en_cours",
        "{} {}",
        r2.status,
        r2.json
    );
    // une autre ressource n'est pas bloquée par la première : la clé d'exclusion est par ressource
    e.open.store(true, Ordering::SeqCst);
    finished(&e.gw, "bon", r.json["id"].as_str().unwrap()).await;
}
