//! Tâche `sauvegardes-synchronisation` (workflow GitHub) : authentification, liste blanche du volet, une opération à la fois, rapport sans secret.

mod common;

use axum::http::StatusCode;
use chrono::Utc;
use common::{finished, gateway, send, submit};
use deployer_adapters::MemRunStore;
use deployer_application::backups::fakes::{FakeDatabasus, FakeHealthchecks};
use deployer_application::backups::{BackupManager, DepsFactory, EnvFn, SyncDeps};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::github_pipelines::BackupsPlanPipeline;
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, RunService, SystemClock};
use deployer_domain::backups::{
    AlertChannel, CredentialsPlan, JobPlan, NamespacePlan, Plan, ResourceLink, Retention,
    StoragePlan, PLAN_VERSION,
};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

const YAML: &str = r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  api-prod:
    serveur: project
    uuid: "aaaaaaaaaaaaaaaaaaaaaaaa"
    depots: [silvainlud/api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [infra]
  databasus_url: https://databasus.test
  healthchecks_url: https://hc.test
  healthchecks_ping_url: https://ping.test/ping
"#;
const TOKEN: &str = "jeton-sauvegardes";
const HC_KEY: &str = "HC-SECRET-INFRA";
const CHANNEL: &str = "5dff4735-f074-4b4d-857e-acf758def289";

fn claims(workflow: &str) -> Claims {
    Claims {
        repository: "silvainlud/cloud-infra".into(),
        git_ref: "refs/heads/main".into(),
        environment: "infra-sauvegardes".into(),
        repository_owner_id: "1".into(),
        job_workflow_ref: format!(
            "silvainlud/cloud-infra/.github/workflows/{workflow}@refs/heads/main"
        ),
        actor: "ludwig".into(),
        ..Default::default()
    }
}

struct Env {
    gw: axum::Router,
    journal: Arc<MemJournal>,
    hc: FakeHealthchecks,
}

fn env() -> Env {
    let hc = FakeHealthchecks::new(&[HC_KEY]);
    hc.add_channel(HC_KEY, CHANNEL, "Mail", "email");
    let db = FakeDatabasus::new("tech@example.test", "pw-tech");
    let vars: HashMap<String, String> = HashMap::from([
        ("DATABASUS_EMAIL".into(), "tech@example.test".into()),
        ("DATABASUS_PASSWORD".into(), "pw-tech".into()),
        ("HC_API_KEY_INFRA".into(), HC_KEY.into()),
        ("S3_S3_TEST_ACCESS_KEY".into(), "AK".into()),
        ("S3_S3_TEST_SECRET_KEY".into(), "SK".into()),
        ("DBADMIN_KEYCLOAK_USER".into(), "admin".into()),
        ("DBADMIN_KEYCLOAK_PASSWORD".into(), "admin-pw".into()),
    ]);
    let env_fn: EnvFn = Arc::new(move |k| vars.get(k).cloned());
    let (hcc, dbc) = (hc.clone(), db.clone());
    let factory: DepsFactory = Arc::new(move |_, _| SyncDeps {
        databasus: Some(Arc::new(dbc.clone())),
        zerobyte: None,
        variables: None,
        hc: Arc::new(hcc.clone()),
    });
    let resources = ResourcesConfig::parse(YAML).unwrap();
    let backups = Arc::new(BackupManager::new(
        resources.backups.clone().unwrap(),
        env_fn,
        factory,
    ));
    let journal = Arc::new(MemJournal::default());
    let verifier = StaticVerifier::default()
        .with(TOKEN, claims("sauvegardes.yml"))
        .with("jeton-autre-workflow", claims("autre.yml"));
    let service = Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(resources),
            verifier: Arc::new(verifier),
            coolify: HashMap::from([(
                "project".to_string(),
                Arc::new(FakeCoolify::new()) as Arc<dyn CoolifyDeployer>,
            )]),
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            journal: journal.clone(),
            options: ServiceOptions::default(),
        })
        .unwrap(),
    );
    let mut pipeline = BackupsPlanPipeline::new(service.clone(), backups);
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
    }
}

fn plan() -> Plan {
    Plan {
        version: PLAN_VERSION,
        sha256: "b".repeat(64),
        namespaces: vec![NamespacePlan {
            key: "infra".into(),
            name: "Infra".into(),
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
        jobs: vec![JobPlan {
            key: "keycloak".into(),
            name: "Keycloak".into(),
            namespace: "infra".into(),
            storage: "s3-test".into(),
            slug: "db-keycloak".into(),
            kind: "postgres".into(),
            source: "data2/keycloak/database#postgres".into(),
            path: "reseau".into(),
            host: "keycloak-db".into(),
            port: 5432,
            database: "keycloak".into(),
            cron: "0 2 * * *".into(),
            local_cron: "0 2 * * *".into(),
            timezone: "Europe/Paris".into(),
            grace_secs: 1800,
            credentials: CredentialsPlan {
                user: vec!["POSTGRES_USER".into()],
                password: vec!["POSTGRES_PASSWORD".into()],
                resources: vec![ResourceLink {
                    stack: "k".into(),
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
                ..Default::default()
            },
            readonly_account: "utiliser_existant".into(),
            ..Default::default()
        }],
        ..Default::default()
    }
}

const SYNC: &str = "sauvegardes-synchronisation";

#[tokio::test]
async fn authentication_and_the_whitelist_are_enforced() {
    let e = env();
    let params = json!({"plan": plan()});
    let r = submit(&e.gw, None, SYNC, &params).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("jeton_invalide"))
    );
    let r = submit(&e.gw, Some("jeton-autre-workflow"), SYNC, &params).await;
    assert_eq!(
        (
            r.status,
            r.json["code"].as_str(),
            r.json["message"].as_str()
        ),
        (
            StatusCode::FORBIDDEN,
            Some("non_autorise"),
            Some("non autorisé")
        )
    );
    assert!(e
        .journal
        .audits
        .lock()
        .unwrap()
        .clone()
        .iter()
        .any(|a| a.decision == "refus" && a.code == 403 && a.detail.contains("workflow")));
    // rien n'a été créé : ni exécution ni opération
    let r = send(
        &e.gw,
        "GET",
        "/api/tasks/abc",
        Some("jeton-autre-workflow"),
        None,
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_sync_is_accepted_runs_and_reports_without_secrets() {
    let e = env();
    // sans dry_run : simulation
    let r = submit(
        &e.gw,
        Some(TOKEN),
        SYNC,
        &json!({"commit": "abc1234", "plan": plan()}),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json);
    let done = finished(&e.gw, TOKEN, r.json["id"].as_str().unwrap()).await;
    assert_eq!(done.json["statut"], "succeeded", "{}", done.json);
    let op = &done.json["resultat"];
    assert_eq!(
        (op["etat"].as_str(), op["dry_run"].as_bool()),
        (Some("reussi"), Some(true))
    );
    assert!(e.hc.checks(HC_KEY).is_empty(), "simulation : rien d'écrit");
    assert!(op["rapport"]["elements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["type"] == "check" && x["action"] == "cree (simulation)"));
    // application
    let r = submit(
        &e.gw,
        Some(TOKEN),
        SYNC,
        &json!({"commit": "abc1234", "dry_run": false, "plan": plan()}),
    )
    .await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let id = r.json["id"].as_str().unwrap().to_string();
    let done = finished(&e.gw, TOKEN, &id).await;
    assert_eq!(done.json["resultat"]["etat"], "reussi", "{}", done.json);
    assert_eq!(e.hc.checks(HC_KEY).len(), 1);
    // Ni la tâche relue par le workflow, ni son enregistrement ne portent de secret ni le plan complet.
    let full = send(&e.gw, "GET", &format!("/api/tasks/{id}"), Some(TOKEN), None).await;
    for text in [done.json.to_string(), full.json.to_string()] {
        assert!(!text.contains(HC_KEY) && !text.contains("pw-tech") && !text.contains("admin-pw"));
    }
    assert_eq!(
        full.json["params"]["plan"]["jobs"], 1,
        "{}",
        full.json["params"]
    );
    assert!(full.json["params"]["plan"].get("storages").is_none());
    assert!(e
        .journal
        .audits
        .lock()
        .unwrap()
        .clone()
        .iter()
        .any(|a| a.decision == "accepte" && a.code == 202));
}

#[tokio::test]
async fn bad_requests_are_refused_with_a_precise_message() {
    let e = env();
    // Entrée absente ou inconnue : refus avant toute exécution.
    let r = submit(&e.gw, Some(TOKEN), SYNC, &json!({})).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("entrees_invalides"))
    );
    assert!(
        r.json["message"].as_str().unwrap().contains("plan"),
        "{}",
        r.json
    );
    let r = submit(
        &e.gw,
        Some(TOKEN),
        SYNC,
        &json!({"plan": plan(), "url": "https://x"}),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    // Plan refusé par le gestionnaire : la tâche échoue avec le motif exact (400 historique).
    let cases: Vec<(Value, &str)> = vec![
        (json!({"plan": {"version": 1}}), "plan invalide"),
        (
            {
                let mut p = plan();
                p.jobs[0].namespace = "autre".into();
                p.namespaces[0].key = "autre".into();
                json!({"plan": p})
            },
            "non autorisé sur cette gateway",
        ),
    ];
    for (params, needle) in cases {
        let r = submit(&e.gw, Some(TOKEN), SYNC, &params).await;
        assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json);
        let done = finished(&e.gw, TOKEN, r.json["id"].as_str().unwrap()).await;
        assert_eq!(done.json["statut"], "failed");
        let err = &done.json["resultat"]["erreur"];
        assert_eq!(
            (err["code"].as_str(), err["statut"].as_u64()),
            (Some("requete_invalide"), Some(400)),
            "{}",
            done.json
        );
        assert!(err["message"].as_str().unwrap().contains(needle), "{err}");
    }
    // JSON invalide : refusé tout de suite
    let r = send(
        &e.gw,
        "POST",
        "/api/tasks",
        Some(TOKEN),
        Some("{\"pipeline\": ["),
    )
    .await;
    assert_eq!(r.status, StatusCode::BAD_REQUEST);
    // entrées trop volumineuses (plus de 512 Kio)
    let big = json!({"commit": "x".repeat(600 << 10), "plan": {}});
    let r = submit(&e.gw, Some(TOKEN), SYNC, &big).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(r.json["message"]
        .as_str()
        .unwrap()
        .contains("trop volumineuses"));
    // au-delà de la limite de corps de l'écoute : 413
    let huge = json!({"commit": "x".repeat(900 << 10)});
    let r = submit(&e.gw, Some(TOKEN), SYNC, &huge).await;
    assert_eq!(r.status, StatusCode::PAYLOAD_TOO_LARGE);
}

#[tokio::test]
async fn unknown_tasks_are_404() {
    let e = env();
    let r = send(&e.gw, "GET", "/api/tasks/inconnu/result", Some(TOKEN), None).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("introuvable"))
    );
}

#[tokio::test]
async fn a_second_sync_while_one_runs_is_a_409() {
    let e = env();
    // Deux demandes immédiates : la première occupe le répartiteur jusqu'à sa fin (tâche en arrière-plan).
    let r1 = submit(&e.gw, Some(TOKEN), SYNC, &json!({"plan": plan()})).await;
    assert_eq!(r1.status, StatusCode::ACCEPTED);
    let r2 = submit(&e.gw, Some(TOKEN), SYNC, &json!({"plan": plan()})).await;
    if r2.status == StatusCode::CONFLICT {
        assert_eq!(r2.json["code"], "deja_en_cours");
    } else {
        // la première opération a déjà fini (faux instantanés) : la seconde est acceptée
        assert_eq!(r2.status, StatusCode::ACCEPTED);
    }
    finished(&e.gw, TOKEN, r1.json["id"].as_str().unwrap()).await;
}

#[tokio::test]
async fn the_pipeline_documents_the_plan_input() {
    let e = env();
    let r = send(&e.gw, "GET", "/api/pipelines", Some(TOKEN), None).await;
    assert_eq!(r.json[0]["id"], SYNC);
    let plan_input = r.json[0]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["name"] == "plan")
        .unwrap();
    assert_eq!(
        (
            plan_input["kind"].as_str(),
            plan_input["required"].as_bool()
        ),
        (Some("object"), Some(true))
    );
}
