//! État agrégé et synchronisation lancée depuis l'interface, avec les faux en mémoire.

use async_trait::async_trait;
use deployer_application::backups::fakes::{FakeDatabasus, FakeHealthchecks};
use deployer_application::backups::overview::{
    BackupsSource, BackupsSyncPipeline, BackupsUi, Loaded, Reach, PIPELINE_ID,
};
use deployer_application::backups::{
    synchronize, BackupError, EnvFn, Report, SyncDeps, SyncOptions,
};
use deployer_application::operations::MemOperationStore;
use deployer_application::{AppError, PipelineRegistry, RunService, RunStore, SystemClock};
use deployer_domain::backups::{
    AlertChannel, CredentialsPlan, JobPlan, NamespacePlan, Plan, ResourceLink, Retention,
    StoragePlan, PLAN_VERSION,
};
use deployer_domain::{Run, RunStatus, Trigger};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

const KEY: &str = "HCAPI-INFRA-SECRET";
const CHANNEL: &str = "5dff4735-f074-4b4d-857e-acf758def289";

fn plan() -> Plan {
    let job = |key: &str, db: &str| JobPlan {
        key: key.into(),
        name: format!("Sauvegarde {key}"),
        namespace: "infra".into(),
        storage: "s3-test".into(),
        slug: format!("db-{key}"),
        kind: "postgres".into(),
        source: format!("data2/{key}/database#db"),
        path: "reseau".into(),
        host: format!("{key}-db"),
        port: 5432,
        database: db.into(),
        cron: "0 2 * * *".into(),
        local_cron: "0 2 * * *".into(),
        timezone: "Europe/Paris".into(),
        grace_secs: 1800,
        credentials: CredentialsPlan {
            user: vec!["POSTGRES_USER".into()],
            password: vec!["POSTGRES_PASSWORD".into()],
            resources: vec![ResourceLink {
                stack: key.into(),
                server: "data2".into(),
                kind: "service".into(),
                uuid: "abcdef1234".into(),
            }],
            ..Default::default()
        },
        channels_defined: true,
        channels: vec![AlertChannel {
            id: CHANNEL.into(),
            name: String::new(),
            kind: "email".into(),
        }],
        retention: Retention {
            daily: 7,
            weekly: 4,
            ..Default::default()
        },
        readonly_account: "creer".into(),
        ..Default::default()
    };
    Plan {
        version: PLAN_VERSION,
        sha256: "a".repeat(64),
        databasus_url: "https://databasus.test".into(),
        healthchecks_url: "https://hc.test".into(),
        healthchecks_ping_url: "https://ping.test/ping".into(),
        healthchecks_site_url: "https://hc.test".into(),
        namespaces: vec![NamespacePlan {
            key: "infra".into(),
            name: "Infra".into(),
            workspace: "Silvain.EU | Infra".into(),
            healthchecks_project_id: "00000000-0000-0000-0000-000000000001".into(),
            ..Default::default()
        }],
        storages: vec![StoragePlan {
            key: "s3-test".into(),
            kind: "s3".into(),
            endpoint: "https://s3.test".into(),
            region: "us-east-1".into(),
            bucket: "databasus".into(),
            path_style: true,
            ..Default::default()
        }],
        jobs: vec![job("keycloak", "keycloak"), job("immich", "immich")],
        ..Default::default()
    }
}

fn env() -> EnvFn {
    let mut m = BTreeMap::new();
    for (k, v) in [
        ("DATABASUS_EMAIL", "tech@example.test"),
        ("DATABASUS_PASSWORD", "MDP-TECHNIQUE-SECRET"),
        ("HC_API_KEY_INFRA", KEY),
        ("S3_S3_TEST_ACCESS_KEY", "S3-ACCES-SECRET"),
        ("S3_S3_TEST_SECRET_KEY", "S3-SECRET-SECRET"),
        ("DBADMIN_KEYCLOAK_USER", "admin"),
        ("DBADMIN_KEYCLOAK_PASSWORD", "ADMIN-DB-SECRET"),
        ("DBADMIN_IMMICH_USER", "admin"),
        ("DBADMIN_IMMICH_PASSWORD", "ADMIN-DB-SECRET"),
    ] {
        m.insert(k.to_string(), v.to_string());
    }
    Arc::new(move |k| m.get(k).cloned())
}

#[derive(Clone)]
struct Fixture {
    db: FakeDatabasus,
    hc: FakeHealthchecks,
}

fn fixture() -> Fixture {
    let hc = FakeHealthchecks::new(&[KEY]);
    hc.add_channel(KEY, CHANNEL, "Mail", "email");
    Fixture {
        db: FakeDatabasus::new("tech@example.test", "MDP-TECHNIQUE-SECRET"),
        hc,
    }
}

struct Source(Fixture);

#[async_trait]
impl BackupsSource for Source {
    async fn load(&self, _op: &str) -> Result<Loaded, String> {
        Ok(Loaded {
            plan: plan(),
            inactive: vec![],
            deps: SyncDeps {
                databasus: Some(Arc::new(self.0.db.clone())),
                zerobyte: None,
                variables: None,
                hc: Arc::new(self.0.hc.clone()),
            },
            env: env(),
        })
    }
}

/// Applique le plan une fois pour que les faux contiennent les bases et les checks.
async fn seeded() -> Fixture {
    let f = fixture();
    let mut r = Report::default();
    let l = Source(f.clone()).load("seed").await.unwrap();
    let opts = SyncOptions {
        dry_run: false,
        delete_orphans: false,
        env: env(),
        op: "seed".into(),
    };
    synchronize(&l.plan, &l.deps, &opts, &mut r)
        .await
        .unwrap_or_else(|e| panic!("{e}\n{:#?}", r.elements));
    f
}

#[tokio::test]
async fn view_aggregates_tool_state_healthchecks_and_orphans() {
    let f = seeded().await;
    f.db.set_last_backup("Sauvegarde keycloak", Some("2026-12-25T02:00:00Z"), None);
    f.db.set_last_backup(
        "Sauvegarde immich",
        Some("2026-12-24T02:00:00Z"),
        Some("connexion refusée"),
    );
    f.hc.set_status(KEY, "db-keycloak", "up", "2026-12-25T02:00:05Z");
    f.hc.set_status(KEY, "db-immich", "down", "2026-12-24T02:00:05Z");
    let ui = BackupsUi::new(Arc::new(Source(f)));
    let v = ui.view().await;
    assert_eq!(v.tools.databasus, Reach::Ok);
    assert_eq!(v.tools.healthchecks, Reach::Ok);
    assert_eq!(v.tools.zerobyte, Reach::NotConfigured);
    assert!(v.indisponible.is_empty());
    assert_eq!(v.namespaces[0].id, "infra");
    let k = v.jobs.iter().find(|j| j.id == "database/keycloak").unwrap();
    assert_eq!(k.last_run.state, "ok");
    assert_eq!(k.healthcheck.state, "up");
    assert_eq!(
        k.healthcheck.last_ping.as_deref(),
        Some("2026-12-25T02:00:05Z")
    );
    assert_eq!(k.retention, "7 j · 4 sem.");
    assert_eq!(k.stack.as_deref(), Some("data2/keycloak"));
    assert_eq!(
        k.healthcheck
            .url
            .as_deref()
            .map(|u| u.starts_with("https://hc.test/checks/")),
        Some(true)
    );
    let i = v.jobs.iter().find(|j| j.id == "database/immich").unwrap();
    assert_eq!(i.last_run.state, "echec");
    assert_eq!(i.last_run.detail.as_deref(), Some("connexion refusée"));
    assert_eq!(i.healthcheck.state, "down");
    assert!(!v.sync.running && v.sync.last.is_none());
    // pas de secret dans la vue
    let json = serde_json::to_string(&v).unwrap();
    for s in [
        "MDP-TECHNIQUE-SECRET",
        KEY,
        "ADMIN-DB-SECRET",
        "S3-SECRET-SECRET",
    ] {
        assert!(!json.contains(s), "{s}");
    }
}

#[tokio::test]
async fn an_unreachable_tool_is_a_section_not_a_global_error() {
    let f = seeded().await;
    f.hc.fail_with(Some(BackupError::Timeout));
    f.db.fail_with(Some(BackupError::Timeout));
    let v = BackupsUi::new(Arc::new(Source(f))).view().await;
    assert_eq!(v.tools.databasus, Reach::Unreachable);
    assert_eq!(v.tools.healthchecks, Reach::Unreachable);
    assert!(v.indisponible["databasus"].contains("délai dépassé"));
    assert!(v.indisponible.contains_key("healthchecks"));
    assert_eq!(v.jobs.len(), 2);
    assert!(v
        .jobs
        .iter()
        .all(|j| j.healthcheck.state == "unknown" && j.last_run.state == "unknown"));
}

#[tokio::test]
async fn unmanaged_leftovers_are_reported_as_orphans() {
    let f = seeded().await;
    let mut c = f.hc.checks(KEY)[0].clone();
    c.slug = "db-ancien".into();
    c.uuid = "uuid-ancien".into();
    f.hc.seed(KEY, c);
    let v = BackupsUi::new(Arc::new(Source(f))).view().await;
    assert!(
        v.orphans
            .iter()
            .any(|o| o.kind == "check" && o.key == "db-ancien"),
        "{:?}",
        v.orphans
    );
}

#[derive(Default)]
struct MemRuns(Mutex<Vec<Run>>);

#[async_trait]
impl RunStore for MemRuns {
    async fn save(&self, run: &Run) -> Result<(), AppError> {
        let mut g = self.0.lock().unwrap();
        g.retain(|r| r.id != run.id); // enregistrement idempotent par id, comme les vrais stockages
        g.push(run.clone());
        Ok(())
    }
    async fn get(&self, id: &str) -> Result<Option<Run>, AppError> {
        Ok(self.0.lock().unwrap().iter().find(|r| r.id == id).cloned())
    }
    async fn list(&self, _l: usize) -> Result<Vec<Run>, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }
}

fn runs(ui: &Arc<BackupsUi>) -> (Arc<RunService>, Arc<MemRuns>) {
    let store = Arc::new(MemRuns::default());
    let svc = RunService::new(
        PipelineRegistry::default().with(Arc::new(BackupsSyncPipeline { ui: ui.clone() })),
        store.clone(),
        Arc::new(SystemClock),
    );
    (svc, store)
}

fn trigger() -> Trigger {
    Trigger {
        kind: "manual".into(),
        actor: "alice".into(),
    }
}

async fn wait(svc: &Arc<RunService>, id: &str) -> Run {
    for _ in 0..200 {
        let r = svc.get(id).await.unwrap();
        if r.status != RunStatus::Running {
            return r;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    panic!("run trop long");
}

#[tokio::test]
async fn sync_is_a_simulation_by_default_with_traces_and_a_ui_report() {
    let f = fixture();
    let ui = Arc::new(BackupsUi::new(Arc::new(Source(f.clone()))));
    let (svc, _) = runs(&ui);
    let id = svc
        .submit(PIPELINE_ID, trigger(), serde_json::Value::Null)
        .await
        .unwrap();
    let run = wait(&svc, &id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert!(run
        .events
        .iter()
        .any(|l| l.step.starts_with("Synchronisation")));
    assert!(
        f.db.writes().is_empty() && f.hc.writes().is_empty(),
        "simulation sans écriture"
    );
    let op = ui.sync_op(&id).unwrap();
    assert!(op.dry_run);
    assert_eq!(op.state, "reussi");
    assert_eq!(op.run_id, id);
    let els = &op.report.clone().unwrap().elements;
    assert!(els
        .iter()
        .any(|e| e.action == "cree (simulation)" && e.kind == "base"));
    assert_eq!(op.commit, "web:alice");
    let s = ui.view().await.sync;
    assert!(!s.running);
    assert_eq!(s.history[0].id, id);
    assert_eq!(s.last.unwrap().id, id);
}

#[tokio::test]
async fn applying_writes_and_a_second_launch_while_running_is_refused() {
    let f = fixture();
    let ui = Arc::new(BackupsUi::new(Arc::new(Source(f.clone()))));
    let (svc, _) = runs(&ui);
    let params = serde_json::json!({"apply": true});
    let id = svc
        .submit(PIPELINE_ID, trigger(), params.clone())
        .await
        .unwrap();
    match svc.submit(PIPELINE_ID, trigger(), params).await {
        Err(deployer_application::TaskError::Busy(_)) => {}
        other => panic!("409 attendu, obtenu {other:?}"),
    }
    let run = wait(&svc, &id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    assert!(!f.db.writes().is_empty() && !f.hc.writes().is_empty());
    assert!(!ui.sync_op(&id).unwrap().dry_run);
    // le secret n'apparaît jamais dans les traces
    let traces = format!("{run:?}");
    for s in ["MDP-TECHNIQUE-SECRET", KEY, "ADMIN-DB-SECRET"] {
        assert!(!traces.contains(s), "{s}");
    }
}

#[tokio::test]
async fn a_failed_sync_fails_the_run_and_keeps_the_report() {
    let f = fixture();
    f.db.fail_with(Some(BackupError::Timeout));
    let ui = Arc::new(BackupsUi::new(Arc::new(Source(f))));
    let (svc, _) = runs(&ui);
    let id = svc
        .submit(PIPELINE_ID, trigger(), serde_json::Value::Null)
        .await
        .unwrap();
    let run = wait(&svc, &id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let op = ui.sync_op(&id).unwrap();
    assert_eq!(op.state, "echec");
    assert!(!op.error.is_empty());
    assert!(!ui.sync_state().running, "le verrou est relâché");
}

#[tokio::test]
async fn syncs_are_persisted_and_an_interrupted_one_fails_after_restart() {
    let f = fixture();
    let store: Arc<MemOperationStore> = Arc::default();
    let ui = Arc::new(BackupsUi::new(Arc::new(Source(f.clone()))).with_store(store.clone()));
    let (svc, _) = runs(&ui);
    let id = svc
        .submit(PIPELINE_ID, trigger(), serde_json::Value::Null)
        .await
        .unwrap();
    wait(&svc, &id).await;
    // simule un arrêt pendant une opération
    let json = serde_json::json!({"id":"zz","etat":"en_cours","dry_run":false,"commit":"","debut":"2026-12-25T00:00:00Z"}).to_string();
    use deployer_application::operations::{OperationStore, KIND_BACKUPS_UI};
    store.save(
        KIND_BACKUPS_UI,
        "zz",
        "2026-12-25T00:00:00Z".parse().unwrap(),
        &json,
    );
    let again = BackupsUi::new(Arc::new(Source(f))).with_store(store);
    assert_eq!(again.sync_op(&id).unwrap().state, "reussi");
    let z = again.sync_op("zz").unwrap();
    assert_eq!(z.state, "echec");
    assert!(z.error.contains("redémarrage"));
}

#[tokio::test]
async fn launch_refuses_missing_secrets_by_name_and_a_concurrent_run() {
    use deployer_application::backups::overview::SyncParams;
    use deployer_application::backups::LaunchError;
    let f = fixture();
    let ui = Arc::new(BackupsUi::new(Arc::new(Source(f))));
    let (svc, _) = runs(&ui);
    let apply = SyncParams {
        apply: true,
        delete_orphans: false,
    };
    let first = ui.launch(&svc, "alice", apply.clone()).await.unwrap();
    assert_eq!(first.state, "en_cours");
    assert_eq!(first.commit, "web:alice");
    assert!(!first.dry_run);
    match ui.launch(&svc, "bob", apply.clone()).await {
        Err(LaunchError::Busy(_)) => {}
        other => panic!("409 attendu : {other:?}"),
    }
    wait(&svc, &first.id).await;
    assert_eq!(ui.sync_op(&first.id).unwrap().state, "reussi");

    struct NoSecrets(Fixture);
    #[async_trait]
    impl BackupsSource for NoSecrets {
        async fn load(&self, op: &str) -> Result<Loaded, String> {
            let mut l = Source(self.0.clone()).load(op).await?;
            l.env = Arc::new(|_| None);
            Ok(l)
        }
    }
    let ui = Arc::new(BackupsUi::new(Arc::new(NoSecrets(fixture()))));
    let (svc, _) = runs(&ui);
    match ui.launch(&svc, "alice", apply).await {
        Err(LaunchError::BadRequest(m)) => {
            assert!(
                m.contains("DATABASUS_PASSWORD") && m.contains("HC_API_KEY_INFRA"),
                "{m}"
            );
        }
        other => panic!("400 attendu : {other:?}"),
    }
}

/// Verrou inter-processus : le proxy GitHub tient déjà une synchronisation, celle de l'interface échoue sans toucher aux outils.
#[tokio::test]
async fn a_sync_held_by_the_other_process_fails_the_run_with_a_clear_reason() {
    use deployer_application::backups::overview::SyncParams;
    use deployer_application::operations::{MemOperationStore, OperationStore};
    use deployer_domain::RunStatus;
    struct Held(MemOperationStore);
    impl OperationStore for Held {
        fn save(&self, k: &str, i: &str, s: chrono::DateTime<chrono::Utc>, j: &str) {
            self.0.save(k, i, s, j)
        }
        fn load(&self, k: &str, l: usize) -> Vec<String> {
            self.0.load(k, l)
        }
        fn acquire(&self, _: &str, _: &str, _: i64) -> Result<(), String> {
            Err("une synchronisation est déjà en cours (verrou « sauvegardes » tenu par « gateway »)".into())
        }
    }
    let f = fixture();
    let ui = Arc::new(
        BackupsUi::new(Arc::new(Source(f))).with_store(Arc::new(Held(Default::default()))),
    );
    let (svc, _) = runs(&ui);
    let op = ui
        .launch(
            &svc,
            "alice",
            SyncParams {
                apply: true,
                delete_orphans: false,
            },
        )
        .await
        .unwrap();
    let run = wait(&svc, &op.id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let text = format!("{:?}", run.report.map(|r| r.summary));
    assert!(text.contains("tenu par"), "{text}");
}

/// Étapes fines d'une synchronisation : une par action réelle, avec durée, nombre d'éléments et éléments (type, clé, action).
#[tokio::test]
async fn a_sync_run_publishes_one_step_per_real_action_with_its_elements() {
    let f = fixture();
    let ui = Arc::new(BackupsUi::new(Arc::new(Source(f))));
    let (svc, _) = runs(&ui);
    let id = svc
        .submit(PIPELINE_ID, trigger(), serde_json::Value::Null)
        .await
        .unwrap();
    let run = wait(&svc, &id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{run:?}");
    let steps = run.report.clone().unwrap().steps;
    let names: Vec<&str> = steps.iter().map(|s| s.name.as_str()).collect();
    assert_eq!(
        names,
        [
            "Lecture de jobs.yaml et des stacks",
            "Contrôle de la configuration des outils",
            "Connexion à Databasus",
            "Version de Databasus",
            "Lecture des espaces de travail Databasus",
            "Healthchecks · infra",
            "Databasus · infra",
            "Bilan de la synchronisation",
        ]
    );
    assert!(steps.iter().all(|s| s.started_at.is_some()));
    let plan = &steps[0];
    assert!(plan.items >= 2 && plan.elements.iter().all(|e| e.action == "lu"));
    let dbs = steps
        .iter()
        .find(|s| s.name == "Databasus · infra")
        .unwrap();
    assert!(
        dbs.items > 0
            && dbs
                .elements
                .iter()
                .any(|e| e.kind == "base" && e.action == "cree (simulation)")
    );
    let hc = steps
        .iter()
        .find(|s| s.name == "Healthchecks · infra")
        .unwrap();
    assert!(hc.elements.iter().any(|e| e.kind == "check"));
    // Les éléments sont aussi dans la trace (type, clé, action), sans secret.
    assert!(run
        .events
        .iter()
        .any(|e| e.step == "Databasus · infra" && e.message.starts_with("base ")));
    assert!(!format!("{run:?}").contains("MDP-TECHNIQUE-SECRET"));
}

/// L'élément en échec est nommé (type, clé, namespace, cause) dans l'erreur du run, dans l'étape de bilan et dans les traces.
#[tokio::test]
async fn a_failed_element_is_named_with_its_cause_in_the_run() {
    let f = fixture();
    struct NoEnv(Fixture);
    #[async_trait]
    impl BackupsSource for NoEnv {
        async fn load(&self, op: &str) -> Result<Loaded, String> {
            let mut l = Source(self.0.clone()).load(op).await?;
            let inner = l.env.clone();
            l.env = Arc::new(move |k| {
                if k.starts_with("DBADMIN_") {
                    None
                } else {
                    inner(k)
                }
            });
            Ok(l)
        }
    }
    let ui = Arc::new(BackupsUi::new(Arc::new(NoEnv(f))));
    let (svc, _) = runs(&ui);
    let op = ui
        .launch(
            &svc,
            "alice",
            deployer_application::backups::overview::SyncParams {
                apply: true,
                delete_orphans: false,
            },
        )
        .await
        .unwrap();
    let run = wait(&svc, &op.id).await;
    assert_eq!(run.status, RunStatus::Failed, "{run:?}");
    let steps = run.report.clone().unwrap().steps;
    let bilan = steps
        .iter()
        .find(|s| s.name == "Bilan de la synchronisation")
        .unwrap();
    assert_eq!(bilan.status, deployer_domain::StepStatus::Failed);
    let failed: Vec<_> = bilan
        .elements
        .iter()
        .filter(|e| e.action == "echec")
        .collect();
    assert!(
        !failed.is_empty()
            && !failed[0].kind.is_empty()
            && !failed[0].key.is_empty()
            && !failed[0].detail.is_empty()
    );
    assert!(run
        .events
        .iter()
        .any(|e| e.level == deployer_domain::Level::Error && e.message.contains(&failed[0].key)));
}
