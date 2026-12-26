//! Le deployer qui se redéploie lui-même : point de reprise avant le déclenchement, arrêt brutal simulé (le runtime du « premier
//! processus » est abandonné), redémarrage sur la même base SQLite, reprise de la tâche ; tâches sans point de reprise interrompues ;
//! verrou de ressource libéré automatiquement ou à la main.

use async_trait::async_trait;
use chrono::Utc;
use deployer_adapters::{SqliteDb, SqliteDeployStateStore, SqliteRunStore};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, RunService, SystemClock};
use deployer_domain::deploy::ResourcesConfig;
use deployer_domain::{Run, RunStatus, Trigger};
use serde_json::json;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const SELF_UUID: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";
const YAML: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  deployer:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/cloud-infra-deployer]
    environnements: [production]
    variable: { nom: TAG_VERSION, valeur: '^v?[0-9.]+$', rollback: true }
    delai_deploiement: 100
    delai_sante: 50
  autre:
    serveur: project
    uuid: "bbbbbbbbbbbbbbbbbbbbbbbb"
    depots: [silvainlud/autre]
    environnements: [production]
    variable: { nom: TAG, valeur: '^[0-9.]+$' }
"#;

/// `/healthz` simulé : la version que le service en cours annonce.
struct Healthz(Mutex<String>);

#[async_trait]
impl SelfProbe for Healthz {
    async fn healthz_version(&self) -> Result<String, String> {
        Ok(self.0.lock().unwrap().clone())
    }
}

struct Boot {
    runs: Arc<RunService>,
    service: Arc<DeploymentService>,
    db: SqliteDb,
    recovered: usize,
}

/// Démarre « un processus » : ouvre la base, reprend ses lignes (comme `open_storage`), assemble services et répartiteur.
fn boot(path: &std::path::Path, coolify: &Arc<FakeCoolify>, version: &str) -> Boot {
    let db = SqliteDb::open(path).unwrap().with_instance("deployer");
    let recovered = db.recover_own(Utc::now()).unwrap();
    let mut map: HashMap<String, Arc<dyn CoolifyDeployer>> = HashMap::new();
    map.insert("project".into(), coolify.clone());
    let service = Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
            verifier: Arc::new(StaticVerifier::default()),
            coolify: map,
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(SqliteDeployStateStore::new(db.clone())),
            journal: Arc::new(MemJournal::default()),
            options: ServiceOptions::default(),
        })
        .unwrap()
        .with_identity(SelfIdentity {
            resource_uuid: Some(SELF_UUID.into()),
            container_name: None,
            version: version.into(),
            probe: Arc::new(Healthz(Mutex::new(version.into()))),
        }),
    );
    let mut deploy = github_pipelines::DeployPipeline::new(service.clone());
    deploy.poll = Duration::from_millis(5);
    let runs = RunService::new(
        PipelineRegistry::default()
            .with(Arc::new(deploy))
            .with(Arc::new(UnlockPipeline {
                service: service.clone(),
            })),
        Arc::new(SqliteRunStore::new(db.clone())),
        Arc::new(SystemClock),
    );
    Boot {
        runs,
        service,
        db,
        recovered,
    }
}

fn operator() -> Trigger {
    Trigger {
        kind: "manual".into(),
        actor: "Ludwig".into(),
    }
}

fn coolify() -> Arc<FakeCoolify> {
    let c = Arc::new(FakeCoolify::new());
    c.set_env_value(SELF_UUID, "TAG_VERSION", "v1.0.0");
    c.set_env_value("bbbbbbbbbbbbbbbbbbbbbbbb", "TAG", "1");
    c
}

async fn settled(b: &Boot, id: &str) -> Run {
    for _ in 0..600 {
        let r = b.runs.get(id).await.unwrap();
        if r.status != RunStatus::Running {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("la tâche ne se termine pas : {:?}", b.runs.get(id).await);
}

/// Premier processus : lance le redéploiement, attend le point de reprise dans la base, puis est « tué » (runtime abandonné sans arrêt propre).
fn first_process_killed_after_trigger(
    path: &std::path::Path,
    coolify: &Arc<FakeCoolify>,
) -> String {
    let rt = tokio::runtime::Runtime::new().unwrap();
    let id = rt.block_on(async {
        let b = boot(path, coolify, "1.0.0");
        coolify.set_status("in_progress", "");
        let id = b
            .runs
            .submit(
                github_pipelines::DEPLOY,
                operator(),
                json!({"ressource": "deployer", "valeur": "v1.1.0"}),
            )
            .await
            .unwrap();
        // le point de reprise est dans la base avant que Coolify ne soit déclenché
        for _ in 0..300 {
            let r = SqliteRunStore::new(b.db.clone());
            use deployer_application::RunStore;
            if let Some(run) = r.get(&id).await.unwrap() {
                if run.resume.is_some() && coolify.calls().iter().any(|c| c.starts_with("deploy "))
                {
                    return id;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("point de reprise absent");
    });
    // kill -9 : plus aucune tâche, plus de battement, aucune écriture de fin.
    // attend l'arrêt réel des threads : une tâche zombie ne doit plus écrire après la « mort » du processus.
    rt.shutdown_timeout(Duration::from_secs(5));
    id
}

#[test]
fn the_checkpoint_is_written_before_coolify_is_triggered() {
    let d = tempfile::tempdir().unwrap();
    let c = coolify();
    let id = first_process_killed_after_trigger(&d.path().join("d.db"), &c);
    let calls = c.calls();
    let set = calls.iter().position(|x| x.starts_with("set_env")).unwrap();
    let deploy = calls.iter().position(|x| x.starts_with("deploy ")).unwrap();
    assert!(set < deploy);
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        use deployer_application::RunStore;
        let db = SqliteDb::open(d.path().join("d.db")).unwrap();
        let run = SqliteRunStore::new(db).get(&id).await.unwrap().unwrap();
        let point = run.resume.unwrap();
        assert_eq!(point.step, "redeploiement-declenche");
        assert_eq!(point.expected_version, "v1.1.0");
        assert_eq!(point.resource, "deployer");
        assert_eq!(run.status, RunStatus::Running);
    });
}

#[test]
fn killed_then_restarted_on_the_new_version_the_task_succeeds() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("d.db");
    let c = coolify();
    let id = first_process_killed_after_trigger(&path, &c);
    // Coolify termine le déploiement ; la nouvelle version démarre.
    c.set_status("finished", "running:healthy");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let b = boot(&path, &c, "1.1.0");
        assert_eq!(
            b.recovered, 0,
            "le run au point de reprise n'est pas interrompu"
        );
        // en attendant la reprise, le verrou tient toujours
        assert!(b.service.lock_holder("deployer").is_some());
        let points = b.runs.resume_pending().await.unwrap();
        assert_eq!(points.len(), 1);
        assert!(b
            .service
            .release_orphans(
                &points
                    .iter()
                    .map(|p| p.deployment_id.clone())
                    .collect::<Vec<_>>(),
                "perdu"
            )
            .is_empty());
        let run = settled(&b, &id).await;
        assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.report);
        let rep = run.report.unwrap();
        assert_eq!(rep.result["statut"], "termine");
        assert_eq!(rep.result["valeur"], "v1.1.0");
        assert_eq!(rep.result["ancienne_valeur"], "v1.0.0");
        assert!(rep
            .steps
            .iter()
            .any(|s| s.name == "Reprise après redéploiement"));
        assert!(
            rep.steps.iter().any(|s| s.name == "Déclenchement"),
            "étapes d'avant la coupure gardées"
        );
        assert!(run.events.iter().any(|e| e.step == "Reprise"));
        assert!(run.resume.is_none());
        // la ligne est enregistrée avant la libération du verrou : on attend la fin de la conclusion.
        for _ in 0..300 {
            if b.service.lock_holder("deployer").is_none() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(b.service.lock_holder("deployer").is_none(), "verrou libéré");
        // un nouveau déploiement est de nouveau possible (la clé d'exclusion se libère juste après l'enregistrement de la ligne)
        let mut next = None;
        for _ in 0..300 {
            next = Some(
                b.runs
                    .submit(
                        github_pipelines::DEPLOY,
                        operator(),
                        json!({"ressource": "deployer", "valeur": "v1.2.0"}),
                    )
                    .await,
            );
            if next.as_ref().is_some_and(|r| r.is_ok()) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(next.unwrap().is_ok());
    });
}

#[test]
fn killed_then_restarted_on_the_wrong_version_the_task_fails_with_the_cause() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("d.db");
    let c = coolify();
    let id = first_process_killed_after_trigger(&path, &c);
    c.set_status("finished", "running:healthy");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        // Coolify dit « terminé » mais le service qui répond est toujours l'ancien
        let b = boot(&path, &c, "1.0.0");
        b.runs.resume_pending().await.unwrap();
        let run = settled(&b, &id).await;
        assert_eq!(run.status, RunStatus::Failed);
        let rep = run.report.unwrap();
        assert!(
            rep.findings
                .iter()
                .any(|f| f.message.contains("1.0.0") && f.message.contains("1.1.0")),
            "{:?}",
            rep.findings
        );
        assert!(b.service.lock_holder("deployer").is_none());
    });
}

#[test]
fn killed_then_coolify_failed_the_task_fails() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("d.db");
    let c = coolify();
    let id = first_process_killed_after_trigger(&path, &c);
    c.set_status("failed", "");
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let b = boot(&path, &c, "1.0.0");
        b.runs.resume_pending().await.unwrap();
        let run = settled(&b, &id).await;
        assert_eq!(run.status, RunStatus::Failed);
        assert_eq!(run.report.unwrap().result["statut"], "echec");
    });
}

#[test]
fn another_task_killed_without_checkpoint_becomes_interrupted_and_frees_the_lock() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("d.db");
    let c = coolify();
    let rt = tokio::runtime::Runtime::new().unwrap();
    // une autre ressource : aucun point de reprise ; Coolify ne termine jamais
    let id = rt.block_on(async {
        let b = boot(&path, &c, "1.0.0");
        c.set_status("in_progress", "");
        let id = b
            .runs
            .submit(
                github_pipelines::DEPLOY,
                operator(),
                json!({"ressource": "autre", "valeur": "2"}),
            )
            .await
            .unwrap();
        b.runs.spawn_snapshots(Duration::from_millis(10));
        for _ in 0..300 {
            if c.calls().iter().any(|x| x.starts_with("deploy ")) {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        tokio::time::sleep(Duration::from_millis(80)).await;
        id
    });
    // attend l'arrêt réel des threads : une tâche zombie ne doit plus écrire après la « mort » du processus.
    rt.shutdown_timeout(Duration::from_secs(5));
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let b = boot(&path, &c, "1.0.0");
        assert_eq!(b.recovered, 1);
        assert!(b.runs.resume_pending().await.unwrap().is_empty());
        assert!(
            b.service.lock_holder("autre").is_some(),
            "verrou resté posé par la tâche disparue"
        );
        assert_eq!(b.service.release_orphans(&[], "service redémarré").len(), 1);
        assert!(b.service.lock_holder("autre").is_none());
        let run = b.runs.get(&id).await.unwrap();
        assert_eq!(run.status, RunStatus::Interrupted);
        let rep = run.report.unwrap();
        assert!(rep.summary.starts_with("interrompue"));
        assert!(rep.findings.iter().any(|f| f.code == "tache-interrompue"));
        assert!(run
            .events
            .iter()
            .any(|e| e.step == "reprise" && e.message.contains("redémarré")));
        // la traçabilité d'avant la coupure est conservée (instantané périodique)
        assert!(
            rep.steps.iter().any(|s| s.name == "Déclenchement"),
            "{:?}",
            rep.steps
        );
        assert!(run.events.iter().any(|e| e.step == "Demande"));
    });
}

#[test]
fn a_graceful_stop_interrupts_running_tasks_but_not_the_one_waiting_for_its_resume() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("d.db");
    let c = coolify();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let b = boot(&path, &c, "1.0.0");
        c.set_status("in_progress", "");
        let autre = b
            .runs
            .submit(
                github_pipelines::DEPLOY,
                operator(),
                json!({"ressource": "autre", "valeur": "2"}),
            )
            .await
            .unwrap();
        let moi = b
            .runs
            .submit(
                github_pipelines::DEPLOY,
                operator(),
                json!({"ressource": "autre", "valeur": "3"}),
            )
            .await;
        // une seule tâche de déploiement à la fois par ressource : la seconde est refusée avec la tâche détentrice nommée
        let msg = moi.unwrap_err().to_string();
        assert!(msg.contains(&autre) && msg.contains("/runs/"), "{msg}");
        let n = b.runs.interrupt_running("arrêt du service demandé").await;
        assert_eq!(n, 1);
        let run = b.runs.get(&autre).await.unwrap();
        assert_eq!(run.status, RunStatus::Interrupted);
        assert!(run.report.unwrap().summary.contains("arrêt du service"));
        assert!(
            b.service.lock_holder("autre").is_none(),
            "verrou libéré avec la tâche"
        );
    });
}

#[test]
fn unlock_interrupts_the_holder_frees_the_lock_and_is_traced() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("d.db");
    let c = coolify();
    let rt = tokio::runtime::Runtime::new().unwrap();
    rt.block_on(async {
        let b = boot(&path, &c, "1.0.0");
        c.set_status("in_progress", "");
        let held = b
            .runs
            .submit(
                github_pipelines::DEPLOY,
                operator(),
                json!({"ressource": "autre", "valeur": "2"}),
            )
            .await
            .unwrap();
        for _ in 0..300 {
            if b.service
                .lock_holder("autre")
                .is_some_and(|r| !r.deploy_uuid.is_empty())
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        // le verrou dit qui le tient
        let apps = b.service.applications().await;
        let v = apps
            .iter()
            .find(|a| a.alias == "autre")
            .unwrap()
            .verrou
            .clone()
            .unwrap();
        assert_eq!(v.tache, held);
        // un nouveau déploiement est refusé avec la tâche détentrice et la façon de débloquer
        let err = b.service.start_manual("autre", "3", "x").await.unwrap_err();
        match err {
            DeployError::Locked { message, run_id } => {
                assert_eq!(run_id, held);
                assert!(message.contains("déjà en cours") && message.contains("Débloquer"));
            }
            e => panic!("{e:?}"),
        }
        let unlock = b
            .runs
            .submit(UNLOCK, operator(), json!({"ressource": "autre"}))
            .await
            .unwrap();
        let run = settled(&b, &unlock).await;
        assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.report);
        let res = run.report.unwrap().result;
        assert_eq!(res["debloque"], true);
        assert_eq!(res["tache"], held);
        assert_eq!(res["tache_interrompue"], true);
        let holder = b.runs.get(&held).await.unwrap();
        assert_eq!(holder.status, RunStatus::Interrupted);
        assert!(holder
            .events
            .iter()
            .any(|e| e.message.contains("interrompue manuellement par Ludwig")));
        assert!(b.service.lock_holder("autre").is_none());
        // rien à débloquer la seconde fois
        let again = b
            .runs
            .submit(UNLOCK, operator(), json!({"ressource": "autre"}))
            .await
            .unwrap();
        assert_eq!(
            settled(&b, &again).await.report.unwrap().result["debloque"],
            false
        );
        // et la ressource se déploie de nouveau
        assert!(b.service.start_manual("autre", "3", "x").await.is_ok());
    });
}
