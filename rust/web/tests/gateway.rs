//! Écoute exposée à GitHub : l'API de tâches (`/api/tasks`) authentifiée par le jeton OIDC de GitHub Actions. Contrat HTTP (statuts, codes
//! d'erreur, en-têtes) du déploiement et de son retour arrière, avec des faux en mémoire. Les autres volets ont leurs fichiers.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::github_pipelines::{DeployPipeline, RollbackPipeline};
use deployer_application::deploy::*;
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_domain::{Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::{gateway_router, router, AppState, AuthMode, GatewayState, Sessions};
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
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$', rollback: true }
  autre:
    serveur: project
    uuid: "bbbbbbbbbbbbbbbbbbbbbbbb"
    depots: [silvainlud/autre]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
"#;
const TOKEN: &str = "jeton-github-de-test";
const OTHER: &str = "jeton-autre-depot";

struct Env {
    gw: axum::Router,
    ui: axum::Router,
    op_cookie: String,
    coolify: Arc<FakeCoolify>,
    verifier: Arc<StaticVerifier>,
    journal: Arc<MemJournal>,
}

fn claims(repo: &str) -> Claims {
    Claims {
        repository: format!("silvainlud/{repo}"),
        git_ref: "refs/heads/main".into(),
        environment: "production".into(),
        repository_owner_id: "1".into(),
        job_workflow_ref: format!("silvainlud/{repo}/.github/workflows/d.yml@refs/heads/main"),
        actor: "ludwig".into(),
        ..Default::default()
    }
}

fn env(rate_repo: usize) -> Env {
    let store = Arc::new(MemRunStore::default());
    let coolify = Arc::new(FakeCoolify::new());
    let journal = Arc::new(MemJournal::default());
    let verifier = Arc::new(
        StaticVerifier::default()
            .with(TOKEN, claims("api"))
            .with(OTHER, claims("autre")),
    );
    let service = Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
            verifier: verifier.clone(),
            coolify: HashMap::from([(
                "project".to_string(),
                coolify.clone() as Arc<dyn CoolifyDeployer>,
            )]),
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            journal: journal.clone(),
            options: ServiceOptions {
                rate_per_repository: rate_repo,
                ..Default::default()
            },
        })
        .unwrap(),
    );
    let mut deploy = DeployPipeline::new(service.clone());
    deploy.poll = std::time::Duration::from_millis(5);
    let mut rollback = RollbackPipeline::new(service.clone());
    rollback.poll = std::time::Duration::from_millis(5);
    let runs = RunService::new(
        PipelineRegistry::default()
            .with(Arc::new(deploy))
            .with(Arc::new(rollback))
            .with(Arc::new(deployer_application::ConsistencyPipeline {
                repo: Arc::new(FsInfraRepo::new("/nonexistent")),
                coolify: Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
            })),
        store,
        Arc::new(SystemClock),
    );
    let gw = gateway_router(GatewayState {
        service,
        runs: runs.clone(),
        version: "9.9.9".into(),
    });

    // Interface sur le même répartiteur et le même historique.
    let repo = Arc::new(FsInfraRepo::new("/nonexistent"));
    let sessions = Sessions::default();
    let who = Identity {
        subject: "op".into(),
        name: "op".into(),
        email: None,
        picture: None,
        groups: vec![],
    };
    let op_cookie = sessions.create(Session {
        identity: who.clone(),
        role: Some(Role::Operator),
    });
    let ui = router(AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo, runs.clone()),
        runs,
        auth: AuthMode::Dev(who),
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    });
    Env {
        gw,
        ui,
        op_cookie,
        coolify,
        verifier,
        journal,
    }
}

struct Reply {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    json: Value,
}

async fn send(
    app: &axum::Router,
    method: &str,
    uri: &str,
    auth: (Option<&str>, Option<&str>),
    body: Option<&str>,
) -> Reply {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = auth.0 {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    if let Some(c) = auth.1 {
        b = b
            .header(header::COOKIE, format!("deployer_session={c}"))
            .header("x-requested-with", "deployer");
    }
    let resp = app
        .clone()
        .oneshot(b.body(Body::from(body.unwrap_or("").to_string())).unwrap())
        .await
        .unwrap();
    let (status, headers) = (resp.status(), resp.headers().clone());
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    Reply {
        status,
        headers,
        json: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    }
}

fn params(res: &str, value: &str, key: &str) -> Value {
    json!({"ressource": res, "valeur": value, "cle_idempotence": key})
}

fn task(pipeline: &str, params: &Value) -> String {
    json!({"pipeline": pipeline, "params": params}).to_string()
}

/// Soumet une tâche de déploiement avec le jeton du dépôt `api`.
async fn deploy(e: &Env, res: &str, value: &str, key: &str) -> Reply {
    send(
        &e.gw,
        "POST",
        "/api/tasks",
        (Some(TOKEN), None),
        Some(&task("deploiement", &params(res, value, key))),
    )
    .await
}

/// Relit le résultat jusqu'à la fin de la tâche (200).
async fn finished(e: &Env, token: &str, id: &str) -> Reply {
    for _ in 0..1000 {
        let r = send(
            &e.gw,
            "GET",
            &format!("/api/tasks/{id}/result"),
            (Some(token), None),
            None,
        )
        .await;
        if r.status != StatusCode::ACCEPTED {
            return r;
        }
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
    panic!("tâche {id} non terminée");
}

#[tokio::test]
async fn healthz_reports_the_published_version_and_responses_are_never_cached() {
    let e = env(20);
    let r = send(&e.gw, "GET", "/healthz", (None, None), None).await;
    assert_eq!(
        (
            r.status,
            r.json["statut"].as_str(),
            r.json["version"].as_str()
        ),
        (StatusCode::OK, Some("ok"), Some("9.9.9"))
    );
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
    let r = send(&e.gw, "POST", "/api/tasks", (None, None), Some("{}")).await;
    assert_eq!(r.headers[header::CACHE_CONTROL], "no-store");
}

/// Diagnostic : le port du proxy ne parle jamais « session ». Un 401 `non_authentifie` (cookie requis) sur /api/tasks signifie que le
/// domaine public atteint l'interface (8080) au lieu du proxy (8081) : défaut de routage, pas de jeton.
#[tokio::test]
async fn the_proxy_port_never_answers_with_a_session_error_and_serves_no_ui_routes() {
    let e = env(20);
    let r = send(&e.gw, "GET", "/api/me", (None, None), None).await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    let r = send(
        &e.gw,
        "POST",
        "/api/tasks",
        (Some("mauvais"), None),
        Some("{}"),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNAUTHORIZED);
    assert_eq!(r.json["code"], "jeton_invalide");
    assert_ne!(r.json["code"], "non_authentifie");
}

#[tokio::test]
async fn a_missing_or_bad_token_is_a_uniform_401() {
    let e = env(20);
    for t in [None, Some("mauvais")] {
        let r = send(
            &e.gw,
            "POST",
            "/api/tasks",
            (t, None),
            Some(&task("deploiement", &params("api-prod", "1", "k"))),
        )
        .await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED);
        assert_eq!(
            r.json,
            json!({"code": "jeton_invalide", "message": "jeton absent ou invalide"})
        );
    }
    for path in [
        "/api/tasks/run-x",
        "/api/tasks/run-x/result",
        "/api/pipelines",
    ] {
        let r = send(&e.gw, "GET", path, (None, None), None).await;
        assert_eq!(r.status, StatusCode::UNAUTHORIZED, "{path}");
    }
}

#[tokio::test]
async fn unreachable_github_keys_are_a_retryable_503() {
    let e = env(20);
    *e.verifier.keys_down.lock().unwrap() = true;
    let r = deploy(&e, "api-prod", "1", "k").await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            Some("service_indisponible")
        )
    );
}

#[tokio::test]
async fn a_full_deployment_over_the_task_api_with_replay_conflict_and_rollback() {
    let e = env(20);
    e.coolify
        .set_env_value("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG", "1.0.0");
    let r = deploy(&e, "api-prod", "2.0.0", "k1").await;
    assert_eq!(r.status, StatusCode::ACCEPTED, "{}", r.json);
    let id = r.json["id"].as_str().unwrap().to_string();
    assert_eq!(r.json["pipeline"], "deploiement");
    assert_eq!(r.headers[header::LOCATION], format!("/api/tasks/{id}"));
    assert_eq!(r.json["resultat"], format!("/api/tasks/{id}/result"));

    // Une autre demande pour la même ressource, tant que la première tourne : 409.
    let busy = deploy(&e, "api-prod", "3.0.0", "k2").await;
    assert_eq!(
        (busy.status, busy.json["code"].as_str()),
        (StatusCode::CONFLICT, Some("deja_en_cours"))
    );

    // Le déploiement Coolify est en attente : le résultat répond 202 tant que la tâche tourne.
    let running = send(
        &e.gw,
        "GET",
        &format!("/api/tasks/{id}/result"),
        (Some(TOKEN), None),
        None,
    )
    .await;
    assert_eq!(running.status, StatusCode::ACCEPTED);
    assert_eq!(running.json["termine"], false);

    e.coolify.set_status("finished", "running:healthy");
    let done = finished(&e, TOKEN, &id).await;
    assert_eq!(done.status, StatusCode::OK);
    assert_eq!(done.json["statut"], "succeeded", "{}", done.json);
    let res = &done.json["resultat"];
    assert_eq!(
        (
            res["statut"].as_str(),
            res["sante"].as_str(),
            res["ressource"].as_str(),
            res["ancienne_valeur"].as_str()
        ),
        (
            Some("termine"),
            Some("running:healthy"),
            Some("api-prod"),
            Some("1.0.0")
        )
    );
    let dep_id = res["deploiement_id"].as_str().unwrap().to_string();

    // Rejeu idempotent : même clé, mêmes entrées, même déploiement, sans rappeler Coolify.
    let again = deploy(&e, "api-prod", "2.0.0", "k1").await;
    let again = finished(&e, TOKEN, again.json["id"].as_str().unwrap()).await;
    assert_eq!(again.json["resultat"]["deploiement_id"], dep_id.as_str());

    // Retour arrière : une tâche à part, qui rétablit l'ancienne valeur.
    let rb = send(
        &e.gw,
        "POST",
        "/api/tasks",
        (Some(TOKEN), None),
        Some(&task("deploiement-retour-arriere", &json!({"id": dep_id}))),
    )
    .await;
    assert_eq!(rb.status, StatusCode::ACCEPTED, "{}", rb.json);
    let rb = finished(&e, TOKEN, rb.json["id"].as_str().unwrap()).await;
    assert_eq!(rb.json["resultat"]["statut"], "termine", "{}", rb.json);
    assert_eq!(
        e.coolify
            .env("aaaaaaaaaaaaaaaaaaaaaaaa", "IMAGE_TAG")
            .as_deref(),
        Some("1.0.0")
    );
}

#[tokio::test]
async fn refusals_before_any_execution_keep_the_documented_codes() {
    let e = env(20);
    // Ressource hors liste blanche du dépôt : même réponse que si elle n'existait pas, rien n'est créé.
    for res in ["autre", "inconnue"] {
        let r = deploy(&e, res, "1", "k").await;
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
            ),
            "{res}"
        );
    }
    assert!(e.journal.decisions().contains(&("refus", 403)));
    // Valeur hors du motif, entrées inconnues ou manquantes : 422 avec la liste des problèmes.
    let r = deploy(&e, "api-prod", "pas-un-tag", "k").await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("entrees_invalides"))
    );
    let r = send(
        &e.gw,
        "POST",
        "/api/tasks",
        (Some(TOKEN), None),
        Some(&task(
            "deploiement",
            &json!({"ressource": "api-prod", "chemin": "/etc"}),
        )),
    )
    .await;
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY);
    let problems = r.json["erreurs"].to_string();
    assert!(
        problems.contains("entrée inconnue : chemin") && problems.contains("valeur"),
        "{problems}"
    );
    // Corps illisible, pipeline inconnue.
    let r = send(&e.gw, "POST", "/api/tasks", (Some(TOKEN), None), Some("{")).await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("demande_invalide"))
    );
    let r = send(
        &e.gw,
        "POST",
        "/api/tasks",
        (Some(TOKEN), None),
        Some(&task("n-importe-quoi", &Value::Null)),
    )
    .await;
    assert_eq!(r.status, StatusCode::NOT_FOUND);
    // Une tâche d'interface n'est pas lançable par un workflow.
    let r = send(
        &e.gw,
        "POST",
        "/api/tasks",
        (Some(TOKEN), None),
        Some(&task("verification-coherence", &Value::Null)),
    )
    .await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("non_autorise"))
    );
}

#[tokio::test]
async fn rate_limiting_answers_429_with_retry_after() {
    let e = env(1);
    assert_eq!(
        deploy(&e, "api-prod", "1", "k1").await.status,
        StatusCode::ACCEPTED
    );
    let r = deploy(&e, "api-prod", "2", "k2").await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::TOO_MANY_REQUESTS, Some("trop_de_requetes"))
    );
    let retry: u32 = r.headers[header::RETRY_AFTER]
        .to_str()
        .unwrap()
        .parse()
        .unwrap();
    assert!((1..=61).contains(&retry));
}

#[tokio::test]
async fn coolify_failures_are_a_refusal_in_the_result_without_internal_detail() {
    let e = env(20);
    *e.coolify.fail_deploy.lock().unwrap() =
        Some(CoolifyError::Unavailable("détail interne secret".into()));
    let r = deploy(&e, "api-prod", "1", "k").await;
    assert_eq!(r.status, StatusCode::ACCEPTED);
    let done = finished(&e, TOKEN, r.json["id"].as_str().unwrap()).await;
    assert_eq!(done.json["statut"], "failed");
    let err = &done.json["resultat"]["erreur"];
    assert_eq!(
        (err["code"].as_str(), err["statut"].as_u64()),
        (Some("coolify_indisponible"), Some(502))
    );
    let msg = err["message"].as_str().unwrap();
    assert!(
        msg.contains("opération dep_") && !msg.contains("secret"),
        "{msg}"
    );
    assert!(!done.json.to_string().contains("secret"));
}

#[tokio::test]
async fn a_repository_only_reads_its_own_tasks() {
    let e = env(20);
    let r = deploy(&e, "api-prod", "1", "k").await;
    let id = r.json["id"].as_str().unwrap();
    for path in [
        format!("/api/tasks/{id}"),
        format!("/api/tasks/{id}/result"),
    ] {
        let other = send(&e.gw, "GET", &path, (Some(OTHER), None), None).await;
        assert_eq!(
            (other.status, other.json["code"].as_str()),
            (StatusCode::NOT_FOUND, Some("introuvable")),
            "{path}"
        );
        let own = send(&e.gw, "GET", &path, (Some(TOKEN), None), None).await;
        assert!(own.status.is_success(), "{path} : {}", own.status);
    }
}

#[tokio::test]
async fn the_list_of_github_pipelines_documents_their_inputs_and_the_ui_does_not_list_them() {
    let e = env(20);
    let r = send(&e.gw, "GET", "/api/pipelines", (Some(TOKEN), None), None).await;
    assert_eq!(r.status, StatusCode::OK);
    let ids: Vec<&str> = r
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, ["deploiement", "deploiement-retour-arriere"]);
    let inputs: Vec<&str> = r.json[0]["inputs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        inputs,
        ["ressource", "valeur", "cle_idempotence", "rollback"]
    );
    // Chaque entrée se décrit par `name`, `kind`, `required`, `description` (ce que l'interface affiche et copie en exemple).
    let first = &r.json[0]["inputs"][0];
    assert_eq!(first["name"], "ressource");
    assert_eq!(first["kind"], "string");
    assert_eq!(first["required"], true);
    assert!(first["description"].as_str().is_some_and(|d| !d.is_empty()));
    assert!(first.get("type").is_none());
    // Côté interface : les tâches d'interface et le déploiement, jamais une tâche réservée aux workflows.
    let ui = send(
        &e.ui,
        "GET",
        "/api/pipelines",
        (None, Some(&e.op_cookie)),
        None,
    )
    .await;
    let ui_ids: Vec<&str> = ui
        .json
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    // `deploiement` est la seule pipeline commune aux deux publics (page Applications et workflows).
    assert_eq!(ui_ids, ["deploiement", "verification-coherence"]);
    let r = send(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.op_cookie)),
        Some(&task("deploiement", &params("api-prod", "1", "k"))),
    )
    .await;
    // Les entrées propres aux workflows (clé d'idempotence) sont refusées à la session ; une pipeline de workflow, elle, reste fermée.
    assert_eq!(r.status, StatusCode::UNPROCESSABLE_ENTITY, "{}", r.json);
    let r = send(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.op_cookie)),
        Some(&task("deploiement-retour-arriere", &json!({"id": "x"}))),
    )
    .await;
    assert_eq!(
        (r.status, r.json["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("non_autorise"))
    );
}

#[tokio::test]
async fn deployments_show_up_in_the_ui_history_as_github_tasks() {
    let e = env(20);
    let r = deploy(&e, "api-prod", "1.1.0", "k").await;
    let id = r.json["id"].as_str().unwrap().to_string();
    e.coolify.set_status("finished", "running:healthy");
    finished(&e, TOKEN, &id).await;
    let list = send(&e.ui, "GET", "/api/tasks", (None, Some(&e.op_cookie)), None).await;
    let run = list.json["taches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == id.as_str())
        .unwrap_or_else(|| panic!("tâche absente : {}", list.json));
    assert_eq!(run["pipeline"], "deploiement");
    assert_eq!(run["trigger"]["kind"], "github");
    assert_eq!(run["trigger"]["actor"], "silvainlud/api");
    assert_eq!(run["status"], "succeeded");
    let full = send(
        &e.ui,
        "GET",
        &format!("/api/tasks/{id}"),
        (None, Some(&e.op_cookie)),
        None,
    )
    .await;
    assert!(full.json["events"]
        .as_array()
        .unwrap()
        .iter()
        .any(|ev| ev["step"] == "Demande"));
    assert!(!full.json.to_string().contains(TOKEN));
    // Les entrées reçues, l'origine et l'acteur sont lisibles sans autre appel : c'est ce que montre le panneau « Entrées ».
    assert_eq!(full.json["params"]["ressource"], "api-prod");
    assert_eq!(full.json["trigger"]["kind"], "github");
}

#[tokio::test]
async fn every_declared_route_is_actually_served() {
    let e = env(20);
    for (method, path) in deployer_web::gateway::ROUTES {
        let uri = path.replace("{id}", "x");
        let r = send(&e.gw, method, &uri, (None, None), None).await;
        assert!(
            r.status != StatusCode::NOT_FOUND && r.status != StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path} : {}",
            r.status
        );
    }
    for (method, path) in deployer_web::routes::ROUTES {
        let uri = path.replace("{id}", "x");
        let r = send(&e.ui, method, &uri, (None, None), None).await;
        assert!(
            r.status != StatusCode::NOT_FOUND && r.status != StatusCode::METHOD_NOT_ALLOWED,
            "{method} {path} : {}",
            r.status
        );
    }
}
