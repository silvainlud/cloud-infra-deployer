//! Pipeline `deploiement` : changement de version d'une application depuis l'interface, via le répartiteur de tâches.

use chrono::Utc;
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, RunService, SystemClock, TaskError};
use deployer_domain::deploy::ResourcesConfig;
use deployer_domain::{RunStatus, Trigger};
use serde_json::json;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

const YAML: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  api-prod:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$', rollback: true }
    delai_deploiement: 100
    delai_sante: 50
"#;

struct Env {
    runs: Arc<RunService>,
    coolify: Arc<FakeCoolify>,
    service: Arc<DeploymentService>,
    history: Arc<MemRuns>,
}

fn env() -> Env {
    let coolify = Arc::new(FakeCoolify::new());
    coolify.set_env_value("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG", "1.0");
    let history = Arc::new(MemRuns::default());
    let mut map: HashMap<String, Arc<dyn CoolifyDeployer>> = HashMap::new();
    map.insert("project".into(), coolify.clone());
    let service = Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
            verifier: Arc::new(StaticVerifier::default()),
            coolify: map,
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            journal: Arc::new(MemJournal::default()),
            options: ServiceOptions::default(),
        })
        .unwrap(),
    );
    let mut pipeline = github_pipelines::DeployPipeline::new(service.clone());
    pipeline.poll = Duration::from_millis(5);
    let runs = RunService::new(
        PipelineRegistry::default().with(Arc::new(pipeline)),
        history.clone(),
        Arc::new(SystemClock),
    );
    Env {
        runs,
        coolify,
        service,
        history,
    }
}

fn operator() -> Trigger {
    Trigger {
        kind: "manual".into(),
        actor: "Ludwig".into(),
    }
}

async fn finished(e: &Env, id: &str) -> deployer_domain::Run {
    for _ in 0..400 {
        let r = e.runs.get(id).await.unwrap();
        if r.status != RunStatus::Running {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("la tâche ne se termine pas");
}

#[tokio::test]
async fn les_entrees_sont_validees_avant_la_creation_de_la_ligne() {
    let e = env();
    for (params, attendu) in [
        (json!({"valeur": "2.0"}), "entrée requise : ressource"),
        (json!({"ressource": "api-prod"}), "entrée requise : valeur"),
        (
            json!({"ressource": "inconnue", "valeur": "2.0"}),
            "ressource inconnue",
        ),
        (
            json!({"ressource": "api-prod", "valeur": "latest"}),
            "motif",
        ),
        (
            json!({"ressource": "api-prod", "valeur": "2.0", "x": 1}),
            "entrée inconnue : x",
        ),
    ] {
        match e
            .runs
            .submit(github_pipelines::DEPLOY, operator(), params)
            .await
        {
            Err(TaskError::Invalid(p)) => {
                assert!(p.join(" ").contains(attendu), "{p:?} / {attendu}")
            }
            autre => panic!("422 attendu, obtenu {autre:?}"),
        }
    }
    assert!(
        e.runs.list(10).await.unwrap().is_empty(),
        "aucune ligne créée"
    );
    assert!(e.coolify.calls().is_empty(), "Coolify intact");
}

#[tokio::test]
async fn deploiement_reussi_trace_et_resultat() {
    let e = env();
    e.coolify.set_status("finished", "running:healthy");
    let id = e
        .runs
        .submit(
            github_pipelines::DEPLOY,
            operator(),
            json!({"ressource": "api-prod", "valeur": " 2.0 "}),
        )
        .await
        .unwrap();
    let run = finished(&e, &id).await;
    assert_eq!(run.status, RunStatus::Succeeded, "{:?}", run.report);
    let rep = run.report.unwrap();
    assert_eq!(rep.result["ressource"], "api-prod");
    assert_eq!(rep.result["valeur"], "2.0");
    assert_eq!(rep.result["ancienne_valeur"], "1.0");
    assert_eq!(rep.result["sante"], "running:healthy");
    assert_eq!(rep.steps.len(), 2);
    assert!(run
        .events
        .iter()
        .any(|ev| ev.step == "Demande" && ev.message.contains("Ludwig")));
    assert_eq!(
        e.coolify
            .env("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG")
            .as_deref(),
        Some("2.0")
    );
    // une seule ligne d'historique : la tâche, pas un second run « deploiement »
    let all = e.history.0.lock().unwrap();
    assert!(
        all.iter().all(|r| r.pipeline == github_pipelines::DEPLOY),
        "{:?}",
        all.iter().map(|r| &r.pipeline).collect::<Vec<_>>()
    );
}

#[tokio::test]
async fn deploiement_echoue_si_coolify_echoue() {
    let e = env();
    e.coolify.set_status("failed", "");
    let id = e
        .runs
        .submit(
            github_pipelines::DEPLOY,
            operator(),
            json!({"ressource": "api-prod", "valeur": "2.0"}),
        )
        .await
        .unwrap();
    let run = finished(&e, &id).await;
    assert_eq!(run.status, RunStatus::Failed);
    let rep = run.report.unwrap();
    assert!(rep.findings.iter().any(|f| f.code == "deploiement-echec"));
    assert_eq!(rep.result["statut"], "echec");
}

#[tokio::test]
async fn refus_si_un_deploiement_est_deja_actif() {
    let e = env();
    // un premier déploiement reste « en cours » (Coolify ne termine pas)
    e.service
        .start_manual("api-prod", "2.0", "autre")
        .await
        .unwrap();
    let id = e
        .runs
        .submit(
            github_pipelines::DEPLOY,
            operator(),
            json!({"ressource": "api-prod", "valeur": "3.0"}),
        )
        .await
        .unwrap();
    let run = finished(&e, &id).await;
    assert_eq!(run.status, RunStatus::Failed);
    assert_eq!(
        run.report.unwrap().result["erreur"]["code"],
        "deja_en_cours"
    );
    assert_eq!(
        e.coolify
            .env("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG")
            .as_deref(),
        Some("2.0"),
        "la valeur n'a pas été écrasée"
    );
}

#[tokio::test]
async fn liste_des_applications_avec_valeur_courante() {
    let e = env();
    let apps = e.service.applications().await;
    assert_eq!(apps.len(), 1);
    assert_eq!(apps[0].alias, "api-prod");
    assert_eq!(apps[0].valeur_courante.as_deref(), Some("1.0"));
    assert_eq!(apps[0].variable, "IMAGE_TAG");
    assert_eq!(apps[0].coolify, "PROJECT");
    assert!(apps[0].rollback);
}
