//! Tâches `traefik-synchronisation`, `traefik-restauration` et `traefik-proxy` (workflow GitHub) : authentification, claims propres à chaque
//! volet, verrou global, idempotence, entrées strictes.

mod common;

use axum::http::StatusCode;
use chrono::Utc;
use common::{finished, gateway, send, submit};
use deployer_adapters::{FakeTraefikCoolify, MemRunStore};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::github_pipelines::{
    TraefikProxyPipeline, TraefikRestorePipeline, TraefikSyncPipeline,
};
use deployer_application::deploy::*;
use deployer_application::traefik::TraefikManager;
use deployer_application::{PipelineRegistry, RunService, SystemClock};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_domain::traefik::TraefikConfig;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;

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
fn lot() -> Value {
    json!({"commit":"abc1234","cibles":{"project":{"fichiers":{"a.yml":"aHR0cDoge30K"}}}})
}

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
    let manager = Arc::new(m);
    let resources = ResourcesConfig::parse(RESOURCES).unwrap();
    let journal = Arc::new(MemJournal::default());
    let verifier = StaticVerifier::default()
        .with("bon", claims("sync-traefik.yml", "infra-traefik"))
        .with("mauvais", claims("sync-traefik.yml", "production"))
        .with("proxy", claims("sync-proxy.yml", "infra-proxy"));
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
    let mut registry = PipelineRegistry::default();
    if with_traefik {
        let poll = std::time::Duration::from_millis(5);
        let mut sync = TraefikSyncPipeline::new(service.clone(), manager.clone());
        sync.poll = poll;
        let mut restore = TraefikRestorePipeline::new(service.clone(), manager.clone());
        restore.poll = poll;
        let mut proxy = TraefikProxyPipeline::new(service.clone(), manager);
        proxy.poll = poll;
        registry = registry
            .with(Arc::new(sync))
            .with(Arc::new(restore))
            .with(Arc::new(proxy));
    }
    let runs = RunService::new(
        registry,
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    Env {
        gw: gateway(service, runs),
        fake,
        journal,
        _root: root,
    }
}

const SYNC: &str = "traefik-synchronisation";
const RESTORE: &str = "traefik-restauration";
const PROXY: &str = "traefik-proxy";

#[tokio::test]
async fn pipelines_are_absent_without_configuration() {
    let e = env(false);
    let r = submit(&e.gw, Some("bon"), SYNC, &lot()).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn authentication_and_pinned_claims() {
    let e = env(true);
    let r = submit(&e.gw, None, SYNC, &lot()).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("jeton_invalide"))
    );
    let r = submit(&e.gw, Some("inconnu"), SYNC, &lot()).await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    let r = submit(&e.gw, Some("mauvais"), SYNC, &lot()).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("non_autorise"))
    );
    assert!(
        !r.json.to_string().contains("environnement"),
        "la raison ne doit pas fuiter : {}",
        r.json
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
async fn a_second_operation_is_refused_while_one_runs_and_an_identical_replay_succeeds() {
    let e = env(true);
    e.fake.block_creations();
    let r = submit(&e.gw, Some("bon"), SYNC, &lot()).await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json);
    let id = r.json["id"].as_str().unwrap().to_string();
    // Verrou global : ni une autre synchronisation, ni une restauration, ni le proxy ne démarrent.
    let other =
        json!({"commit":"def5678","cibles":{"project":{"fichiers":{"a.yml":"aHR0cDoge30K"}}}});
    let r2 = submit(&e.gw, Some("bon"), SYNC, &other).await;
    assert_eq!(
        (r2.status, r2.json["code"].as_str()),
        (StatusCode::CONFLICT, Some("deja_en_cours"))
    );
    let r3 = submit(
        &e.gw,
        Some("bon"),
        RESTORE,
        &json!({"cible":"project","entree":"20261222T100000Z-abc"}),
    )
    .await;
    assert_eq!(r3.status, StatusCode::CONFLICT);
    let running = send(
        &e.gw,
        "GET",
        &format!("/api/tasks/{id}/result"),
        Some("bon"),
        None,
    )
    .await;
    assert_eq!(
        (running.status, running.json["termine"].as_bool()),
        (StatusCode::ACCEPTED, Some(false))
    );
    e.fake.unblock();
    let done = finished(&e.gw, "bon", &id).await;
    let op = &done.json["resultat"];
    assert_eq!(op["etat"], "reussi", "{}", done.json);
    assert_eq!(op["cibles"]["project"]["resultat"]["ecrits"][0], "a.yml");
    // Même demande après la fin : rejeu, la même opération est rendue (sans nouvelle écriture).
    let replay = submit(&e.gw, Some("bon"), SYNC, &lot()).await;
    let replay = finished(&e.gw, "bon", replay.json["id"].as_str().unwrap()).await;
    assert_eq!(replay.json["resultat"]["id"], op["id"]);
}

#[tokio::test]
async fn invalid_inputs_are_refused_before_any_execution() {
    let e = env(true);
    for (name, params) in [
        (
            "champ inconnu",
            json!({"commit":"c","chemin":"/etc","cibles":{}}),
        ),
        (
            "cibles du mauvais type",
            json!({"commit":"c","cibles":["x"]}),
        ),
        ("sans cibles", json!({"commit":"c"})),
    ] {
        let r = submit(&e.gw, Some("bon"), SYNC, &params).await;
        assert_eq!(
            r.status,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{name} : {}",
            r.json
        );
    }
    // restauration : les deux entrées sont obligatoires
    let r = submit(&e.gw, Some("bon"), RESTORE, &json!({"cible":"project"})).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    // lots refusés par le gestionnaire : la tâche échoue avec le motif et le code historique 400
    for (name, params) in [
        (
            "base64 invalide",
            json!({"commit":"c","cibles":{"project":{"fichiers":{"a.yml":"%%%"}}}}),
        ),
        (
            "nom de fichier refusé",
            json!({"commit":"c","cibles":{"project":{"fichiers":{"../x.yml":"YTogMQo="}}}}),
        ),
        ("aucune cible", json!({"commit":"c","cibles":{}})),
    ] {
        let r = submit(&e.gw, Some("bon"), SYNC, &params).await;
        let status = if r.status == StatusCode::ACCEPTED {
            let done = finished(&e.gw, "bon", r.json["id"].as_str().unwrap()).await;
            assert_eq!(done.json["statut"], "failed", "{name}");
            done.json["resultat"]["erreur"]["statut"].as_u64().unwrap() as u16
        } else {
            r.status.as_u16()
        };
        assert!(status == 400 || status == 422, "{name} : {status}");
    }
    let done = run_restore(&e, json!({"cible":"inconnue","entree":"x"})).await;
    assert_eq!(
        done.json["resultat"]["erreur"]["statut"], 400,
        "{}",
        done.json
    );
}

async fn run_restore(e: &Env, params: Value) -> common::Reply {
    common::run(&e.gw, "bon", RESTORE, &params).await
}

#[tokio::test]
async fn an_oversized_batch_is_refused() {
    let e = env(true);
    let big = json!({"commit": "a".repeat(600 << 10), "cibles": {}});
    let r = submit(&e.gw, Some("bon"), SYNC, &big).await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(r.json["message"]
        .as_str()
        .unwrap()
        .contains("trop volumineuses"));
}

#[tokio::test]
async fn the_proxy_part_has_its_own_claims() {
    let e = env(true);
    let params = json!({"commit":"c","configurations":{"project":"name: x"}});
    // les claims du volet fichiers n'ouvrent pas le volet proxy
    let r = submit(&e.gw, Some("bon"), PROXY, &params).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
    // compose invalide avec les bons claims : refusé avant toute écriture (400 historique)
    let done = common::run(&e.gw, "proxy", PROXY, &params).await;
    assert_eq!(done.json["statut"], "failed", "{}", done.json);
    assert_eq!(
        done.json["resultat"]["erreur"]["statut"], 400,
        "{}",
        done.json
    );
    // et inversement
    let r = submit(&e.gw, Some("proxy"), SYNC, &lot()).await;
    assert_eq!(r.status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn stored_params_summarize_the_batches() {
    let e = env(true);
    let r = submit(&e.gw, Some("bon"), SYNC, &lot()).await;
    let id = r.json["id"].as_str().unwrap().to_string();
    finished(&e.gw, "bon", &id).await;
    let full = send(&e.gw, "GET", &format!("/api/tasks/{id}"), Some("bon"), None).await;
    assert_eq!(
        full.json["params"],
        json!({"commit": "abc1234", "cibles": [{"cible": "project", "fichiers": 1}]})
    );
    assert!(!full.json.to_string().contains("aHR0cDoge30K"));
}
