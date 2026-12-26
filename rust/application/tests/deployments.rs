use chrono::{Duration, Utc};
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_domain::deploy::{Claims, DeployStatus, ResourcesConfig};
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
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$', rollback: true }
    delai_deploiement: 100
    delai_sante: 50
  api-fixe:
    serveur: project
    uuid: "bbbbbbbbbbbbbbbbbbbbbbbb"
    depots: [silvainlud/api]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
"#;

const TOKEN: &str = "jeton-secret-de-test-ne-doit-jamais-etre-journalise";
const UUID: &str = "aaaaaaaaaaaaaaaaaaaaaaaa";

struct Env {
    svc: DeploymentService,
    coolify: Arc<FakeCoolify>,
    clock: Arc<ManualClock>,
    journal: Arc<MemJournal>,
    store: Arc<MemStateStore>,
    verifier: Arc<StaticVerifier>,
}

fn claims() -> Claims {
    Claims {
        repository: "silvainlud/api".into(),
        git_ref: "refs/heads/main".into(),
        environment: "production".into(),
        repository_owner_id: "1".into(),
        job_workflow_ref: "silvainlud/api/.github/workflows/d.yml@refs/heads/main".into(),
        actor: "ludwig".into(),
        ..Default::default()
    }
}

fn env_with(opts: ServiceOptions, store: Arc<MemStateStore>) -> Env {
    let coolify = Arc::new(FakeCoolify::new());
    let clock = Arc::new(ManualClock::new(Utc::now()));
    let journal = Arc::new(MemJournal::default());
    let verifier = Arc::new(StaticVerifier::default().with(TOKEN, claims()));
    let mut map: HashMap<String, Arc<dyn CoolifyDeployer>> = HashMap::new();
    map.insert("project".into(), coolify.clone());
    let svc = DeploymentService::new(ServiceParts {
        config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
        verifier: verifier.clone(),
        coolify: map,
        clock: clock.clone(),
        state_store: store.clone(),
        journal: journal.clone(),
        options: opts,
    })
    .unwrap();
    Env {
        svc,
        coolify,
        clock,
        journal,
        store,
        verifier,
    }
}

fn env() -> Env {
    env_with(
        ServiceOptions::default(),
        Arc::new(MemStateStore::default()),
    )
}

fn meta(method: &'static str, path: &str) -> RequestMeta {
    RequestMeta {
        method,
        path: path.into(),
    }
}

/// Le service reçoit des revendications déjà vérifiées : ces aides rejouent la vérification du jeton avant chaque appel.
trait WithToken {
    async fn create_t(
        &self,
        m: &RequestMeta,
        a: Option<&str>,
        b: Option<&[u8]>,
    ) -> Result<Created, DeployError>;
    async fn get_t(
        &self,
        m: &RequestMeta,
        a: Option<&str>,
        id: &str,
    ) -> Result<DeploymentView, DeployError>;
    async fn rollback_t(
        &self,
        m: &RequestMeta,
        a: Option<&str>,
        id: &str,
    ) -> Result<Created, DeployError>;
}

impl WithToken for DeploymentService {
    async fn create_t(
        &self,
        m: &RequestMeta,
        a: Option<&str>,
        b: Option<&[u8]>,
    ) -> Result<Created, DeployError> {
        let cl = self.authenticate(m, a).await?;
        self.create(m, &cl, b).await
    }
    async fn get_t(
        &self,
        m: &RequestMeta,
        a: Option<&str>,
        id: &str,
    ) -> Result<DeploymentView, DeployError> {
        let cl = self.authenticate(m, a).await?;
        self.get(m, &cl, id).await
    }
    async fn rollback_t(
        &self,
        m: &RequestMeta,
        a: Option<&str>,
        id: &str,
    ) -> Result<Created, DeployError> {
        let cl = self.authenticate(m, a).await?;
        self.rollback(m, &cl, id).await
    }
}

fn bearer() -> Option<String> {
    Some(format!("Bearer {TOKEN}"))
}

fn body(res: &str, value: &str, key: &str) -> Vec<u8> {
    serde_json::json!({"ressource": res, "valeur": value, "cle_idempotence": key})
        .to_string()
        .into_bytes()
}

async fn create(e: &Env, res: &str, value: &str, key: &str) -> Result<Created, DeployError> {
    e.svc
        .create_t(
            &meta("POST", "/v1/deployments"),
            bearer().as_deref(),
            Some(&body(res, value, key)),
        )
        .await
}

fn json(c: &Created) -> serde_json::Value {
    serde_json::from_str(&c.json).unwrap()
}

async fn get(e: &Env, id: &str) -> Result<DeploymentView, DeployError> {
    e.svc
        .get_t(&meta("GET", "/v1/deployments/x"), bearer().as_deref(), id)
        .await
}

#[tokio::test]
async fn a_deployment_writes_the_variable_triggers_coolify_and_remembers_the_old_value() {
    let e = env();
    e.coolify.set_env_value(UUID, "IMAGE_TAG", "1.0.0");
    let c = create(&e, "api-prod", "1.1.0", "k1").await.unwrap();
    assert!(!c.replay);
    let j = json(&c);
    assert_eq!(j["statut"], "en_attente");
    assert_eq!(j["ancienne_valeur"], "1.0.0");
    assert_eq!(j["deploiement_coolify"], "deploy-1");
    assert_eq!(e.coolify.env(UUID, "IMAGE_TAG").as_deref(), Some("1.1.0"));
    assert!(e
        .coolify
        .calls()
        .contains(&format!("set_env {UUID} IMAGE_TAG=1.1.0 exists=true")));
}

#[tokio::test]
async fn a_missing_variable_is_created_and_no_old_value_is_reported() {
    let e = env();
    let j = json(&create(&e, "api-prod", "1.1.0", "k1").await.unwrap());
    assert!(j.get("ancienne_valeur").is_none());
    assert!(e
        .coolify
        .calls()
        .iter()
        .any(|c| c.ends_with("exists=false")));
}

#[tokio::test]
async fn the_old_value_is_not_kept_when_the_variable_forbids_rollback() {
    let e = env();
    e.coolify
        .set_env_value("bbbbbbbbbbbbbbbbbbbbbbbb", "IMAGE_TAG", "9");
    let j = json(&create(&e, "api-fixe", "1", "k1").await.unwrap());
    assert!(j.get("ancienne_valeur").is_none());
}

#[tokio::test]
async fn token_failures_are_uniform_and_the_audit_log_keeps_the_reason() {
    let e = env();
    let m = meta("POST", "/v1/deployments");
    for h in [
        None,
        Some("Basic abc"),
        Some("Bearer "),
        Some("Bearer mauvais"),
    ] {
        let r = e
            .svc
            .create_t(&m, h, Some(&body("api-prod", "1", "k")))
            .await;
        assert_eq!(r.unwrap_err(), DeployError::InvalidToken, "{h:?}");
    }
    let audits = e.journal.audits.lock().unwrap();
    assert!(audits[0].detail.contains("manquant"));
    assert!(audits[1].detail.contains("sans schéma"));
    assert!(audits
        .iter()
        .all(|a| a.code == 401 && a.decision == "refus"));
}

#[tokio::test]
async fn unreachable_signing_keys_are_a_503_not_a_bad_token() {
    let e = env();
    *e.verifier.keys_down.lock().unwrap() = true;
    assert_eq!(
        create(&e, "api-prod", "1", "k").await.unwrap_err(),
        DeployError::KeysUnavailable
    );
    assert_eq!(e.journal.decisions(), [("echec", 503)]);
}

#[tokio::test]
async fn malformed_bodies_are_refused() {
    let e = env();
    let m = meta("POST", "/v1/deployments");
    let h = bearer();
    let big = format!(
        r#"{{"ressource":"api-prod","valeur":"{}","cle_idempotence":"k"}}"#,
        "1".repeat(9000)
    );
    let cases: Vec<(&str, Option<Vec<u8>>)> = vec![
        (
            "champ inconnu",
            Some(br#"{"ressource":"api-prod","valeur":"1","cle_idempotence":"k","x":1}"#.to_vec()),
        ),
        (
            "valeur absente",
            Some(br#"{"ressource":"api-prod","cle_idempotence":"k"}"#.to_vec()),
        ),
        (
            "valeur nulle",
            Some(br#"{"ressource":"api-prod","valeur":null,"cle_idempotence":"k"}"#.to_vec()),
        ),
        (
            "valeur non texte",
            Some(br#"{"ressource":"api-prod","valeur":1,"cle_idempotence":"k"}"#.to_vec()),
        ),
        (
            "ressource vide",
            Some(br#"{"ressource":"","valeur":"1","cle_idempotence":"k"}"#.to_vec()),
        ),
        (
            "clé vide",
            Some(br#"{"ressource":"api-prod","valeur":"1","cle_idempotence":""}"#.to_vec()),
        ),
        (
            "clé invalide",
            Some(br#"{"ressource":"api-prod","valeur":"1","cle_idempotence":"a b"}"#.to_vec()),
        ),
        ("JSON cassé", Some(b"{".to_vec())),
        (
            "données après le JSON",
            Some(br#"{"ressource":"api-prod","valeur":"1","cle_idempotence":"k"} x"#.to_vec()),
        ),
        ("trop gros", Some(big.into_bytes())),
        ("corps illisible", None),
    ];
    for (name, b) in cases {
        let r = e.svc.create_t(&m, h.as_deref(), b.as_deref()).await;
        assert_eq!(r.unwrap_err(), DeployError::BadRequest, "{name}");
    }
    assert!(e.coolify.calls().is_empty());
}

#[tokio::test]
async fn authorization_and_value_rules_are_enforced_before_touching_coolify() {
    let e = env();
    assert_eq!(
        create(&e, "inconnue", "1", "k").await.unwrap_err(),
        DeployError::Forbidden
    );
    assert!(matches!(
        create(&e, "api-prod", "1.0\n$(id)", "k").await.unwrap_err(),
        DeployError::ValueRejected(_)
    ));
    assert!(matches!(
        create(&e, "api-prod", "latest", "k").await.unwrap_err(),
        DeployError::ValueRejected(_)
    ));
    // rollback demandé sur une variable qui l'interdit
    let b = serde_json::json!({"ressource":"api-fixe","valeur":"1","cle_idempotence":"k","rollback":true}).to_string();
    let r = e
        .svc
        .create_t(
            &meta("POST", "/v1/deployments"),
            bearer().as_deref(),
            Some(b.as_bytes()),
        )
        .await;
    assert!(matches!(r.unwrap_err(), DeployError::ValueRejected(m) if m.contains("rollback")));
    assert!(e.coolify.calls().is_empty());
    let dec = e.journal.decisions();
    assert_eq!(
        dec,
        [
            ("refus", 403),
            ("refus", 422),
            ("refus", 422),
            ("refus", 422)
        ]
    );
}

#[tokio::test]
async fn the_same_key_replays_the_first_answer_without_calling_coolify_again() {
    let e = env();
    let first = create(&e, "api-prod", "1.1.0", "k1").await.unwrap();
    let calls = e.coolify.calls().len();
    let again = create(&e, "api-prod", "1.1.0", "k1").await.unwrap();
    assert!(again.replay);
    assert_eq!(first.json, again.json);
    assert_eq!(e.coolify.calls().len(), calls);
    // même clé, autre corps
    let other = create(&e, "api-prod", "9.9.9", "k1").await.unwrap_err();
    assert!(matches!(other, DeployError::Conflict(m) if m.contains("clé d'idempotence")));
}

#[tokio::test]
async fn one_active_deployment_per_resource() {
    let e = env();
    create(&e, "api-prod", "1.1.0", "k1").await.unwrap();
    let r = create(&e, "api-prod", "1.2.0", "k2").await.unwrap_err();
    assert!(matches!(r, DeployError::Locked { message: m, .. } if m.contains("déjà en cours")));
    // une autre ressource n'est pas bloquée
    create(&e, "api-fixe", "1", "k3").await.unwrap();
}

#[tokio::test]
async fn a_stale_deployment_does_not_hold_the_lock_forever() {
    let e = env();
    create(&e, "api-prod", "1.1.0", "k1").await.unwrap();
    e.clock.advance(Duration::seconds(100 + 50 + 61));
    create(&e, "api-prod", "1.2.0", "k2").await.unwrap();
}

#[tokio::test]
async fn rate_limits_apply_per_repository() {
    let e = env_with(
        ServiceOptions {
            rate_per_repository: 2,
            rate_per_resource: 10,
            ..Default::default()
        },
        Arc::new(MemStateStore::default()),
    );
    create(&e, "api-fixe", "1", "k1").await.unwrap();
    let id2 = json(&create(&e, "api-prod", "1", "k2").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    let _ = id2;
    let r = create(&e, "api-fixe", "2", "k3").await.unwrap_err();
    assert!(matches!(r, DeployError::RateLimited(n) if n >= 1));
}

#[tokio::test]
async fn a_failed_launch_is_a_502_and_the_key_can_be_retried() {
    let e = env();
    *e.coolify.fail_deploy.lock().unwrap() = Some(CoolifyError::Http {
        code: 403,
        op: "déclenchement".into(),
        method: "POST".into(),
        path: "/api/v1/deploy".into(),
        message: "IP non autorisée".into(),
    });
    let err = create(&e, "api-prod", "1.1.0", "k1").await.unwrap_err();
    let DeployError::CoolifyUnavailable(msg) = err else {
        panic!("{err:?}")
    };
    assert!(
        msg.contains("Coolify a répondu HTTP 403") && msg.contains("opération dep_"),
        "{msg}"
    );
    assert!(
        !msg.contains("IP non autorisée"),
        "le détail de Coolify reste dans les journaux"
    );
    assert!(e.journal.incidents.lock().unwrap()[0].contains("IP non autorisée"));
    // la clé est libérée : un nouvel essai relance l'opération
    *e.coolify.fail_deploy.lock().unwrap() = None;
    let ok = create(&e, "api-prod", "1.1.0", "k1").await.unwrap();
    assert!(!ok.replay);
}

#[tokio::test]
async fn polling_follows_the_coolify_deployment_until_it_is_healthy() {
    let e = env();
    let id = json(&create(&e, "api-prod", "1.1.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(get(&e, &id).await.unwrap().statut, DeployStatus::Pending);
    e.coolify.set_status("in_progress", "");
    assert_eq!(get(&e, &id).await.unwrap().statut, DeployStatus::Running);
    e.coolify.set_status("finished", "running:unhealthy");
    assert_eq!(get(&e, &id).await.unwrap().statut, DeployStatus::Running);
    e.coolify.set_status("finished", "running:healthy");
    let v = get(&e, &id).await.unwrap();
    assert_eq!(
        (v.statut, v.sante.as_str(), v.commit.as_str()),
        (DeployStatus::Done, "running:healthy", "abc1234")
    );
    // l'état final ne bouge plus et n'appelle plus Coolify
    e.coolify.set_status("failed", "");
    assert_eq!(get(&e, &id).await.unwrap().statut, DeployStatus::Done);
    // la ressource est libre
    create(&e, "api-prod", "1.2.0", "k2").await.unwrap();
}

#[tokio::test]
async fn the_view_serialises_with_the_documented_french_keys() {
    let e = env();
    let id = json(&create(&e, "api-prod", "1.1.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    let v = serde_json::to_value(get(&e, &id).await.unwrap()).unwrap();
    for k in [
        "id",
        "ressource",
        "statut",
        "sante",
        "etat_coolify",
        "commit",
        "duree_s",
        "url_coolify",
        "erreur",
    ] {
        assert!(v.get(k).is_some(), "clé {k} absente : {v}");
    }
    assert!(v.get("rollback_id").is_none());
}

#[tokio::test]
async fn a_deployment_that_never_finishes_times_out() {
    let e = env();
    let id = json(&create(&e, "api-prod", "1.1.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    e.coolify.set_status("in_progress", "");
    e.clock.advance(Duration::seconds(101));
    let v = get(&e, &id).await.unwrap();
    assert_eq!(v.statut, DeployStatus::TimedOut);
    assert!(
        v.erreur.contains("[delai_depasse]") && v.erreur.contains(&id),
        "{}",
        v.erreur
    );
}

#[tokio::test]
async fn coolify_errors_while_polling_are_a_502() {
    let e = env();
    let id = json(&create(&e, "api-prod", "1.1.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    *e.coolify.fail_status.lock().unwrap() = Some(CoolifyError::Timeout);
    let r = get(&e, &id).await.unwrap_err();
    assert!(matches!(r, DeployError::CoolifyUnavailable(m) if m.contains("délai dépassé")));
}

#[tokio::test]
async fn deployments_are_only_visible_to_the_calling_repository() {
    let e = env();
    let id = json(&create(&e, "api-prod", "1.1.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        get(&e, "dep_inconnu").await.unwrap_err(),
        DeployError::NotFound
    );
    // un autre dépôt, même propriétaire de confiance, ne voit pas ce déploiement
    let other = Claims {
        repository: "silvainlud/autre".into(),
        job_workflow_ref: "silvainlud/autre/.github/workflows/d.yml@r".into(),
        ..claims()
    };
    e.verifier
        .tokens
        .lock()
        .unwrap()
        .insert("autre".into(), other);
    let r = e
        .svc
        .get_t(&meta("GET", "/v1/deployments/x"), Some("Bearer autre"), &id)
        .await;
    assert_eq!(r.unwrap_err(), DeployError::NotFound);
    // même dépôt mais ref non autorisée désormais : 403
    let bad = Claims {
        git_ref: "refs/heads/dev".into(),
        ..claims()
    };
    e.verifier.tokens.lock().unwrap().insert("dev".into(), bad);
    let r = e
        .svc
        .get_t(&meta("GET", "/v1/deployments/x"), Some("Bearer dev"), &id)
        .await;
    assert_eq!(r.unwrap_err(), DeployError::Forbidden);
}

async fn finish_ok(e: &Env, id: &str) {
    e.coolify.set_status("finished", "running:healthy");
    assert_eq!(get(e, id).await.unwrap().statut, DeployStatus::Done);
}

#[tokio::test]
async fn rollback_restores_the_previous_value_and_marks_the_parent_restored() {
    let e = env();
    e.coolify.set_env_value(UUID, "IMAGE_TAG", "1.0.0");
    let id = json(&create(&e, "api-prod", "2.0.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    // refusé tant que le déploiement est en cours
    let r = e
        .svc
        .rollback_t(&meta("POST", "/x"), bearer().as_deref(), &id)
        .await
        .unwrap_err();
    assert!(matches!(r, DeployError::Conflict(m) if m.contains("encore en cours")));
    finish_ok(&e, &id).await;
    let rb = e
        .svc
        .rollback_t(&meta("POST", "/x"), bearer().as_deref(), &id)
        .await
        .unwrap();
    assert!(!rb.replay);
    let child = json(&rb);
    assert_eq!(e.coolify.env(UUID, "IMAGE_TAG").as_deref(), Some("1.0.0"));
    let child_id = child["id"].as_str().unwrap().to_string();
    // rejouer la demande renvoie le même rollback
    let again = e
        .svc
        .rollback_t(&meta("POST", "/x"), bearer().as_deref(), &id)
        .await
        .unwrap();
    assert!(again.replay);
    assert_eq!(json(&again)["id"], child_id.as_str());
    // un rollback ne s'annule pas
    let r = e
        .svc
        .rollback_t(&meta("POST", "/x"), bearer().as_deref(), &child_id)
        .await
        .unwrap_err();
    assert!(matches!(r, DeployError::Conflict(m) if m.contains("ne peut pas être annulé")));
    // quand le rollback réussit, le parent devient « restaure »
    e.coolify.set_status("finished", "running:healthy");
    assert_eq!(get(&e, &child_id).await.unwrap().statut, DeployStatus::Done);
    let parent = get(&e, &id).await.unwrap();
    assert_eq!(
        (parent.statut, parent.rollback_id.as_str()),
        (DeployStatus::Restored, child_id.as_str())
    );
}

#[tokio::test]
async fn rollback_is_refused_without_a_remembered_value_or_permission() {
    let e = env();
    let id = json(&create(&e, "api-prod", "2.0.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    finish_ok(&e, &id).await;
    let r = e
        .svc
        .rollback_t(&meta("POST", "/x"), bearer().as_deref(), &id)
        .await
        .unwrap_err();
    assert!(matches!(r, DeployError::Conflict(m) if m.contains("aucune ancienne valeur")));
    let fixe = json(&create(&e, "api-fixe", "2", "k2").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    let r = e
        .svc
        .rollback_t(&meta("POST", "/x"), bearer().as_deref(), &fixe)
        .await
        .unwrap_err();
    assert!(matches!(r, DeployError::Conflict(m) if m.contains("non autorisé")));
}

#[tokio::test]
async fn neither_the_token_nor_anything_secret_reaches_the_journal_or_the_state() {
    let e = env();
    let id = json(&create(&e, "api-prod", "1.1.0", "k1").await.unwrap())["id"]
        .as_str()
        .unwrap()
        .to_string();
    e.coolify.set_status("failed", "");
    get(&e, &id).await.unwrap();
    assert!(!e.journal.dump().contains(TOKEN));
    assert!(!e.store.0.lock().unwrap().clone().unwrap().contains(TOKEN));
}

#[tokio::test]
async fn the_state_survives_a_restart() {
    let store = Arc::new(MemStateStore::default());
    let e = env_with(ServiceOptions::default(), store.clone());
    let first = create(&e, "api-prod", "1.1.0", "k1").await.unwrap();
    let id = json(&first)["id"].as_str().unwrap().to_string();
    // nouveau service sur le même état
    let e2 = env_with(ServiceOptions::default(), store);
    let replay = create(&e2, "api-prod", "1.1.0", "k1").await.unwrap();
    assert!(replay.replay);
    assert_eq!(replay.json, first.json);
    assert!(get(&e2, &id).await.is_ok());
}

#[tokio::test]
async fn startup_fails_on_a_corrupt_state_or_a_missing_coolify_client() {
    let store = Arc::new(MemStateStore(std::sync::Mutex::new(Some(
        "pas du json".into(),
    ))));
    let parts = |store: Arc<MemStateStore>, with_client: bool| ServiceParts {
        config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
        verifier: Arc::new(StaticVerifier::default()),
        coolify: if with_client {
            HashMap::from([(
                "project".to_string(),
                Arc::new(FakeCoolify::new()) as Arc<dyn CoolifyDeployer>,
            )])
        } else {
            HashMap::new()
        },
        clock: Arc::new(ManualClock::new(Utc::now())),
        state_store: store,
        journal: Arc::new(MemJournal::default()),
        options: ServiceOptions::default(),
    };
    assert!(DeploymentService::new(parts(store, true))
        .err()
        .unwrap()
        .contains("illisible"));
    let err = DeploymentService::new(parts(Arc::new(MemStateStore::default()), false))
        .err()
        .unwrap();
    assert!(err.contains("client Coolify manquant"), "{err}");
}
