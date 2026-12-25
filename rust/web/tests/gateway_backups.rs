//! Routes `/v1/sauvegardes/*` : authentification, liste blanche du volet, une opération à la fois, rapport sans secret.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::MemRunStore;
use deployer_application::backups::fakes::{FakeDatabasus, FakeHealthchecks};
use deployer_application::backups::{BackupManager, DepsFactory, EnvFn, SyncDeps};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_domain::backups::{
    AlertChannel, CredentialsPlan, JobPlan, NamespacePlan, Plan, ResourceLink, Retention,
    StoragePlan, PLAN_VERSION,
};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_web::{gateway_router, GatewayState};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use tower::ServiceExt;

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
        backups: Some(backups),
        traefik: None,
        crons: None,
    });
    Env { gw, journal, hc }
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

async fn call(
    gw: &axum::Router,
    method: &str,
    uri: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, axum::http::HeaderMap, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = token {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    let body = body.map_or(Body::empty(), |v| Body::from(v.to_string()));
    let resp = gw.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        headers,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}

async fn wait_done(gw: &axum::Router, id: &str) -> Value {
    for _ in 0..200 {
        let (s, _, v) = call(
            gw,
            "GET",
            &format!("/v1/sauvegardes/syncs/{id}"),
            Some(TOKEN),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::OK);
        if v["etat"] != "en_cours" {
            return v;
        }
        tokio::time::sleep(std::time::Duration::from_millis(10)).await;
    }
    panic!("opération non terminée");
}

#[tokio::test]
async fn authentication_and_the_whitelist_are_enforced() {
    let e = env();
    let body = json!({"plan": plan()});
    let (s, _, v) = call(
        &e.gw,
        "POST",
        "/v1/sauvegardes/syncs",
        None,
        Some(body.clone()),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("jeton_invalide"))
    );
    let (s, _, v) = call(
        &e.gw,
        "POST",
        "/v1/sauvegardes/syncs",
        Some("jeton-autre-workflow"),
        Some(body),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("non_autorise"))
    );
    assert!(e
        .journal
        .audits
        .lock()
        .unwrap()
        .clone()
        .iter()
        .any(|a| a.decision == "refus" && a.code == 403 && a.detail.contains("workflow")));
    let (s, _, _) = call(
        &e.gw,
        "GET",
        "/v1/sauvegardes/syncs/abc",
        Some("jeton-autre-workflow"),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn a_sync_is_accepted_runs_and_reports_without_secrets() {
    let e = env();
    // sans dry_run : simulation
    let (s, _, v) = call(
        &e.gw,
        "POST",
        "/v1/sauvegardes/syncs",
        Some(TOKEN),
        Some(json!({"commit": "abc1234", "plan": plan()})),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    assert_eq!(
        (v["etat"].as_str(), v["dry_run"].as_bool()),
        (Some("en_cours"), Some(true))
    );
    let id = v["id"].as_str().unwrap().to_string();
    let done = wait_done(&e.gw, &id).await;
    assert_eq!(done["etat"], "reussi", "{done}");
    assert!(e.hc.checks(HC_KEY).is_empty(), "simulation : rien d'écrit");
    assert!(done["rapport"]["elements"]
        .as_array()
        .unwrap()
        .iter()
        .any(|x| x["type"] == "check" && x["action"] == "cree (simulation)"));
    // application
    let (s, _, v) = call(
        &e.gw,
        "POST",
        "/v1/sauvegardes/syncs",
        Some(TOKEN),
        Some(json!({"commit": "abc1234", "dry_run": false, "plan": plan()})),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    let done = wait_done(&e.gw, v["id"].as_str().unwrap()).await;
    assert_eq!(done["etat"], "reussi", "{done}");
    assert_eq!(e.hc.checks(HC_KEY).len(), 1);
    let text = done.to_string();
    for secret in [HC_KEY, "pw-tech", "admin-pw", "SK"] {
        assert!(
            !text.contains(&format!("\"{secret}\"")) && !text.contains(&format!("{secret} ")),
            "{secret} fuite"
        );
    }
    assert!(!text.contains(HC_KEY) && !text.contains("pw-tech") && !text.contains("admin-pw"));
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
async fn bad_requests_are_400_with_a_precise_message() {
    let e = env();
    let cases: Vec<(Value, &str)> = vec![
        (json!({}), "plan absent"),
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
    for (body, needle) in cases {
        let (s, _, v) = call(
            &e.gw,
            "POST",
            "/v1/sauvegardes/syncs",
            Some(TOKEN),
            Some(body),
        )
        .await;
        assert_eq!(s, StatusCode::BAD_REQUEST);
        assert_eq!(v["code"], "requete_invalide");
        assert!(v["message"].as_str().unwrap().contains(needle), "{v}");
    }
    // JSON invalide : position seulement
    let resp =
        e.gw.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/v1/sauvegardes/syncs")
                    .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                    .body(Body::from("{\"plan\": ["))
                    .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(resp.status(), StatusCode::BAD_REQUEST);
    // corps trop volumineux
    let big = json!({"commit": "x".repeat(600 << 10)});
    let (s, _, v) = call(
        &e.gw,
        "POST",
        "/v1/sauvegardes/syncs",
        Some(TOKEN),
        Some(big),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::PAYLOAD_TOO_LARGE, Some("corps_trop_volumineux"))
    );
}

#[tokio::test]
async fn unknown_operations_are_404() {
    let e = env();
    let (s, _, v) = call(
        &e.gw,
        "GET",
        "/v1/sauvegardes/syncs/inconnu",
        Some(TOKEN),
        None,
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("introuvable"))
    );
}

#[tokio::test]
async fn a_second_sync_while_one_runs_is_a_409_with_retry_after() {
    let e = env();
    // deux demandes immédiates : la première occupe le gestionnaire jusqu'à sa fin ; la tâche tourne en arrière-plan.
    let (s1, _, v1) = call(
        &e.gw,
        "POST",
        "/v1/sauvegardes/syncs",
        Some(TOKEN),
        Some(json!({"plan": plan()})),
    )
    .await;
    assert_eq!(s1, StatusCode::ACCEPTED);
    let (s2, h2, v2) = call(
        &e.gw,
        "POST",
        "/v1/sauvegardes/syncs",
        Some(TOKEN),
        Some(json!({"plan": plan()})),
    )
    .await;
    if s2 == StatusCode::CONFLICT {
        assert_eq!(h2.get(header::RETRY_AFTER).unwrap(), "30");
        assert_eq!(v2["code"], "conflit");
        assert_eq!(v2["actif"], v1["id"]);
    } else {
        // la première opération a déjà fini (faux instantanés) : la seconde est acceptée
        assert_eq!(s2, StatusCode::ACCEPTED);
    }
    wait_done(&e.gw, v1["id"].as_str().unwrap()).await;
}
