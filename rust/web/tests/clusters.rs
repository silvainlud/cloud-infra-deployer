//! Redémarrage de clusters côté web : admission (administrateur du cluster, groupe reconnu par le deployer, modes off/lecture,
//! ré-authentification, confirmation forte), lectures, pipelines **absentes** de l'écoute GitHub, 409 `en_conflit`, audit chaîné.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::oidc::{OidcClient, OidcConfig};
use deployer_adapters::MemRunStore;
use deployer_application::cluster::*;
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::keycloak::{AuditStore, MemAudit};
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::cluster::{Cluster, ModeEcriture};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_domain::{Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::cluster_api::ClusterWeb;
use deployer_web::{gateway_router, router, AppState, AuthMode, GatewayState, Sessions};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const YAML: &str = "version: 1\nserveurs: { project: { coolify: PROJECT } }\nressources:\n  api-prod:\n    serveur: project\n    uuid: \"aaaaaaaaaaaaaaaaaaaaaaaa\"\n    depots: [silvainlud/api]\n    environnements: [production]\n    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }\n";
const TOKEN: &str = "jeton-github-de-test";
const KEYCLOAK: &str = include_str!("../../../docs/rust/exemples/clusters/keycloak.yaml");
const KC_DATA2: &str = "u-data2/keycloak/keycloak";
const KC_PROJECT: &str = "u-project/keycloak/keycloak";

struct Repo;
#[async_trait::async_trait]
impl deployer_application::InfraRepo for Repo {
    async fn catalog(&self) -> Result<deployer_domain::Catalog, deployer_application::AppError> {
        Ok(deployer_domain::Catalog::default())
    }
    async fn diagram(
        &self,
    ) -> Result<deployer_domain::NetworkDiagram, deployer_application::AppError> {
        unreachable!()
    }
}

/// Pipeline « traefik-synchronisation » factice, qui reste en cours tant qu'on ne la libère pas : éprouve `409 en_conflit`.
struct Traefik(Arc<tokio::sync::Notify>);
#[async_trait::async_trait]
impl deployer_application::Pipeline for Traefik {
    fn spec(&self) -> deployer_domain::PipelineSpec {
        deployer_domain::PipelineSpec {
            id: "traefik-synchronisation".into(),
            title: "t".into(),
            description: String::new(),
            launchable: true,
            read_only: false,
            inputs: vec![],
        }
    }
    async fn execute(
        &self,
        _c: &deployer_application::RunContext,
    ) -> Result<deployer_domain::Report, deployer_application::AppError> {
        self.0.notified().await;
        Ok(deployer_domain::Report {
            summary: "ok".into(),
            steps: vec![],
            findings: vec![],
            result: Value::Null,
        })
    }
}

struct Env {
    traefik: Arc<tokio::sync::Notify>,
    gw: axum::Router,
    ui: axum::Router,
    monde: Monde,
    audit: Arc<MemAudit>,
    service: Arc<ClusterService>,
    runs: Arc<RunService>,
    sessions: Sessions,
    depot: Arc<FakeDepotClusters>,
    lecteur: String,
    operateur: String,
    admin_kc: String,
    /// Groupe nommé par la définition mais jamais reconnu par le deployer.
    inconnu: String,
}

fn qui(n: &str, groups: &[&str]) -> Identity {
    Identity {
        subject: n.into(),
        name: n.into(),
        email: None,
        picture: None,
        groups: groups.iter().map(|g| g.to_string()).collect(),
    }
}

async fn env(mode: ModeEcriture, reauth: Duration, definition: &str) -> Env {
    let monde = Monde::default();
    monde
        .membre(KC_DATA2, "100.64.0.14")
        .groupe(KC_DATA2, "kc", true);
    monde
        .membre(KC_PROJECT, "100.64.0.12")
        .groupe(KC_PROJECT, "kc", true);
    for (u, h) in [
        ("u-data2/keycloak/database", "100.64.0.15"),
        ("u-project/keycloak/database", "100.64.0.13"),
    ] {
        monde.membre(u, h).groupe(u, "kc", false);
    }
    let def = Cluster::depuis_yaml("keycloak", definition, &[]).unwrap();
    let audit = Arc::new(MemAudit::default());
    let store = Arc::new(MemRunStore::default());
    let depot = Arc::new(FakeDepotClusters::new(vec![def]));
    let service = ClusterService::new(
        depot.clone(),
        Arc::new(FakeCoolifyCluster(monde.clone())),
        Arc::new(FakeControles(monde.clone())),
        audit.clone(),
        store.clone(),
        Arc::new(SystemClock),
        ConfigCluster {
            mode,
            modes: Default::default(),
        },
    );
    service.rafraichir().await;
    let cw = Arc::new(ClusterWeb::new(
        service.clone(),
        audit.clone(),
        // Le deployer reconnaît l'administrateur Keycloak, pas le groupe « pirate ».
        vec!["deployer-keycloak-admin".into()],
        Arc::new(|_| None),
        reauth,
    ));
    let deploy = Arc::new(
        DeploymentService::new(ServiceParts {
            config: Arc::new(ResourcesConfig::parse(YAML).unwrap()),
            verifier: Arc::new(StaticVerifier::default().with(
                TOKEN,
                Claims {
                    repository: "silvainlud/api".into(),
                    git_ref: "refs/heads/main".into(),
                    environment: "production".into(),
                    repository_owner_id: "1".into(),
                    job_workflow_ref:
                        "silvainlud/api/.github/workflows/d.yml@refs/heads/main".into(),
                    actor: "ludwig".into(),
                    ..Default::default()
                },
            )),
            coolify: HashMap::from([(
                "project".to_string(),
                Arc::new(FakeCoolify::new()) as Arc<dyn CoolifyDeployer>,
            )]),
            clock: Arc::new(ManualClock::new(Utc::now())),
            state_store: Arc::new(MemStateStore::default()),
            journal: Arc::new(MemJournal::default()),
            options: ServiceOptions::default(),
        })
        .unwrap(),
    );
    let traefik = Arc::new(tokio::sync::Notify::new());
    let registry = deployer_web::cluster_api::register(
        PipelineRegistry::default()
            .with(Arc::new(github_pipelines::DeployPipeline::new(
                deploy.clone(),
            )))
            .with(Arc::new(Traefik(traefik.clone()))),
        &cw,
    );
    let runs = RunService::new(registry, store, Arc::new(SystemClock));
    let gw = gateway_router(GatewayState {
        service: deploy,
        runs: runs.clone(),
        version: "t".into(),
    });
    let sessions = Sessions::default();
    let mk =
        |s: &Sessions, id: Identity, role: Option<Role>| s.create(Session { identity: id, role });
    let lecteur = mk(
        &sessions,
        qui("lecteur", &["deployer-viewers"]),
        Some(Role::Viewer),
    );
    let operateur = mk(
        &sessions,
        qui("op", &["deployer-admins"]),
        Some(Role::Operator),
    );
    let admin_kc = mk(
        &sessions,
        qui("adm", &["deployer-keycloak-admin"]),
        Some(Role::Viewer),
    );
    let inconnu = mk(
        &sessions,
        qui("x", &["groupe-de-la-definition-seulement"]),
        Some(Role::Viewer),
    );
    let repo = Arc::new(Repo);
    let mut state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo, runs.clone()),
        runs: runs.clone(),
        auth: AuthMode::Oidc(Arc::new(OidcClient::new(OidcConfig {
            issuer: "https://auth.example.test/realms/x".into(),
            client_id: "deployer".into(),
            client_secret: None,
            redirect_url: "https://d.example.test/auth/callback".into(),
            groups_claim: "groups".into(),
        }))),
        policy: Policy::default(),
        sessions: sessions.clone(),
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: Default::default(),
    };
    state.operations.clusters = Some(cw);
    Env {
        traefik,
        gw,
        ui: router(state),
        monde,
        audit,
        service,
        runs,
        sessions,
        depot,
        lecteur,
        operateur,
        admin_kc,
        inconnu,
    }
}

#[tokio::test]
async fn redemarrage_direct_et_instantane_modifie_sont_refuses() {
    let e = env(ModeEcriture::Ecriture, LONG, KEYCLOAK).await;
    let params = redemarrer(json!({}));
    let (status, body) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.admin_kc)),
        tache("cluster-redemarrage", params.clone()),
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("step_up_requis"))
    );
    let normalized = e
        .runs
        .preparer_intention_step_up("cluster-redemarrage", &params)
        .unwrap();
    let snapshot = e.service.snapshot_redemarrage("keycloak").await.unwrap();
    let state = deployer_web::auth::random_token();
    let id = e
        .sessions
        .begin_step_up(
            &e.admin_kc,
            deployer_web::auth::StepUpAction {
                pipeline: "cluster-redemarrage".into(),
                params: normalized,
                snapshot: serde_json::to_value(snapshot).unwrap(),
            },
            deployer_adapters::oidc::PendingLogin {
                state: state.clone(),
                nonce: "n".into(),
                verifier: "v".into(),
            },
            Duration::from_secs(300),
        )
        .unwrap();
    assert!(e.sessions.take_step_up_login(&e.admin_kc, &state).is_some());
    assert!(e.sessions.finish_step_up(&e.admin_kc, &id, "adm"));
    for confirmation in [None, Some("incorrect")] {
        let mut essais = params.clone();
        if let Some(mot) = confirmation {
            essais["confirmation"] = json!(mot);
        } else {
            essais.as_object_mut().unwrap().remove("confirmation");
        }
        let (status, response) = envoyer(
            &e.ui,
            "POST",
            "/api/tasks",
            (None, Some(&e.admin_kc)),
            Some(json!({"pipeline": "cluster-redemarrage", "params": essais, "step_up": id})),
        )
        .await;
        assert_eq!(
            (status, response["code"].as_str()),
            (StatusCode::UNPROCESSABLE_ENTITY, Some("entrees_invalides"))
        );
        assert!(e.sessions.step_up_action(&e.admin_kc, &id).is_some());
        assert!(e.monde.commandes().is_empty());
    }
    let titre_initial = e.depot.lus.lock().unwrap().clusters["keycloak"]
        .titre
        .clone();
    e.depot
        .lus
        .lock()
        .unwrap()
        .clusters
        .get_mut("keycloak")
        .unwrap()
        .titre = "modifié".into();
    let body = json!({"pipeline": "cluster-redemarrage", "params": params, "step_up": id});
    let (status, response) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.admin_kc)),
        Some(body.clone()),
    )
    .await;
    assert_eq!(
        (status, response["code"].as_str()),
        (StatusCode::CONFLICT, Some("action_modifiee"))
    );
    assert!(e.monde.commandes().is_empty());
    e.depot
        .lus
        .lock()
        .unwrap()
        .clusters
        .get_mut("keycloak")
        .unwrap()
        .titre = titre_initial;
    let (status, _) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.admin_kc)),
        Some(body.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let (status, _) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.admin_kc)),
        Some(body),
    )
    .await;
    assert_ne!(status, StatusCode::ACCEPTED);
}

#[tokio::test]
async fn api_expose_fraicheur_et_invalidation_de_la_mesure() {
    let e = env(ModeEcriture::Lecture, LONG, KEYCLOAK).await;
    e.service.lire("keycloak").await.unwrap();
    for chemin in ["/api/clusters", "/api/clusters/keycloak"] {
        let (s, v) = envoyer(&e.ui, "GET", chemin, (None, Some(&e.lecteur)), None).await;
        assert_eq!(s, StatusCode::OK);
        let cluster = if chemin == "/api/clusters" {
            &v["clusters"][0]
        } else {
            &v
        };
        assert_eq!(cluster["etat"]["perime"], false);
        assert_eq!(cluster["lecture_en_echec"], false);
    }
    e.service.programmer_lecture();
    for chemin in ["/api/clusters", "/api/clusters/keycloak"] {
        let (_, v) = envoyer(&e.ui, "GET", chemin, (None, Some(&e.lecteur)), None).await;
        let cluster = if chemin == "/api/clusters" {
            &v["clusters"][0]
        } else {
            &v
        };
        assert_eq!(cluster["etat"]["perime"], true);
    }
}

async fn envoyer(
    app: &axum::Router,
    method: &str,
    uri: &str,
    auth: (Option<&str>, Option<&str>),
    body: Option<Value>,
) -> (StatusCode, Value) {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(t) = auth.0 {
        b = b.header(header::AUTHORIZATION, format!("Bearer {t}"));
    }
    if let Some(c) = auth.1 {
        b = b
            .header(header::COOKIE, format!("deployer_session={c}"))
            .header("x-requested-with", "deployer");
    }
    if body.is_some() {
        b = b.header(header::CONTENT_TYPE, "application/json");
    }
    let r = app
        .clone()
        .oneshot(
            b.body(Body::from(body.map(|v| v.to_string()).unwrap_or_default()))
                .unwrap(),
        )
        .await
        .unwrap();
    let s = r.status();
    let bytes = r.into_body().collect().await.unwrap().to_bytes();
    (s, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
}

fn tache(p: &str, params: Value) -> Option<Value> {
    Some(json!({"pipeline": p, "params": params}))
}

async fn soumettre(e: &Env, cookie: &str, p: &str, params: Value) -> (StatusCode, Value) {
    let mut body = tache(p, params.clone()).unwrap();
    if p == "cluster-redemarrage" && params["apercu"] != true {
        if let Ok(normalized) = e.runs.preparer_intention_step_up(p, &params) {
            if let Some(name) = normalized["cluster"].as_str() {
                if let Ok(snapshot) = e.service.snapshot_redemarrage(name).await {
                    let state = deployer_web::auth::random_token();
                    let pending = deployer_adapters::oidc::PendingLogin {
                        state: state.clone(),
                        nonce: "test".into(),
                        verifier: "test".into(),
                    };
                    let action = deployer_web::auth::StepUpAction {
                        pipeline: p.into(),
                        params: normalized,
                        snapshot: serde_json::to_value(snapshot).unwrap(),
                    };
                    if let Some(id) =
                        e.sessions
                            .begin_step_up(cookie, action, pending, Duration::from_secs(300))
                    {
                        let subject = e.sessions.get(cookie).unwrap().identity.subject;
                        assert!(e.sessions.take_step_up_login(cookie, &state).is_some());
                        assert!(e.sessions.finish_step_up(cookie, &id, &subject));
                        body["step_up"] = json!(id);
                    }
                }
            }
        }
    }
    envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(cookie)),
        Some(body),
    )
    .await
}

/// Attend la fin de la tâche et renvoie l'exécution complète (`/api/tasks/{id}`).
async fn attendre(e: &Env, cookie: &str, v: &Value) -> Value {
    let url = v["url"].as_str().unwrap().to_string();
    for _ in 0..20_000 {
        let (s, r) = envoyer(&e.ui, "GET", &url, (None, Some(cookie)), None).await;
        if s == StatusCode::OK && r["status"] != "running" {
            return r;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("résultat indisponible");
}

fn redemarrer(extra: Value) -> Value {
    let mut p = json!({"cluster": "keycloak", "confirmation": "redemarrer"});
    for (k, v) in extra.as_object().cloned().unwrap_or_default() {
        p[k] = v;
    }
    p
}

const LONG: Duration = Duration::from_secs(600);

#[tokio::test]
async fn l_ecoute_github_ne_lance_que_le_redemarrage_autorise_par_la_definition() {
    let e = env(ModeEcriture::Ecriture, LONG, KEYCLOAK).await;
    // Lecture et redémarrage d'interface : inconnus de GitHub. L'Action (`cluster-redemarrage-github`) est refusée tant que la
    // définition ne déclare pas le workflow dans son bloc `github` (les définitions de ce fichier n'en ont pas).
    for p in [
        "cluster-lecture",
        "cluster-redemarrage",
        "cluster-redemarrage-github",
    ] {
        let (s, v) = envoyer(
            &e.gw,
            "POST",
            "/api/tasks",
            (Some(TOKEN), None),
            tache(p, json!({"cluster": "keycloak"})),
        )
        .await;
        assert!(
            s == StatusCode::FORBIDDEN || s == StatusCode::NOT_FOUND,
            "{p} lancée depuis GitHub : {s} {v}"
        );
    }
    let (s, v) = envoyer(&e.gw, "GET", "/api/pipelines", (Some(TOKEN), None), None).await;
    assert_eq!(s, StatusCode::OK);
    let texte = v.to_string();
    assert!(
        !texte.contains("cluster-lecture") && !texte.contains("\"cluster-redemarrage\""),
        "{v}"
    );
    assert!(texte.contains("cluster-redemarrage-github"), "{v}");
    for uri in [
        "/api/clusters",
        "/api/clusters/keycloak",
        "/api/clusters/audit",
    ] {
        let (s, _) = envoyer(&e.gw, "GET", uri, (Some(TOKEN), None), None).await;
        assert!(s != StatusCode::OK, "{uri}");
    }
    assert!(e.monde.commandes().is_empty());
}

#[tokio::test]
async fn droits_lecteur_operateur_administrateur_et_groupe_non_reconnu() {
    let e = env(ModeEcriture::Ecriture, LONG, KEYCLOAK).await;
    // Le lecteur lit l'état, pas plus ; l'opérateur du deployer n'est pas administrateur du cluster.
    let (s, _) = soumettre(
        &e,
        &e.lecteur,
        "cluster-lecture",
        json!({"cluster": "keycloak"}),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    for c in [&e.lecteur, &e.operateur, &e.inconnu] {
        let (s, v) = soumettre(&e, c, "cluster-redemarrage", redemarrer(json!({}))).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
        assert!(
            v["code"].as_str().unwrap().starts_with("role_cluster"),
            "{v}"
        );
        let (s, _) = soumettre(
            &e,
            c,
            "cluster-redemarrage",
            redemarrer(json!({"apercu": true})),
        )
        .await;
        assert_eq!(
            s,
            StatusCode::FORBIDDEN,
            "même l'aperçu exige l'administrateur"
        );
    }
    // Une pipeline « cluster-* » inconnue exige l'administrateur par défaut (refus par défaut) avant même de savoir qu'elle n'existe pas.
    let (s, _) = soumettre(&e, &e.lecteur, "cluster-nouvelle", json!({})).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // L'audit n'est lisible que par l'administrateur.
    assert_eq!(
        envoyer(
            &e.ui,
            "GET",
            "/api/clusters/audit",
            (None, Some(&e.lecteur)),
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        envoyer(
            &e.ui,
            "GET",
            "/api/clusters/audit",
            (None, Some(&e.admin_kc)),
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert!(e.monde.commandes().is_empty());
}

#[tokio::test]
async fn groupe_de_la_definition_non_reconnu_cote_deployer_ne_donne_aucun_droit() {
    // La définition nomme « groupe-de-la-definition-seulement » : le deployer ne le reconnaît pas, rien n'est accordé.
    let d = KEYCLOAK.replace(
        "lancer: [deployer-keycloak-admin]",
        "lancer: [groupe-de-la-definition-seulement]",
    );
    let e = env(ModeEcriture::Ecriture, LONG, &d).await;
    let (s, _) = soumettre(&e, &e.inconnu, "cluster-redemarrage", redemarrer(json!({}))).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    // Et l'administrateur Keycloak, reconnu mais plus nommé par la définition, n'a plus le droit non plus.
    let (s, _) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn modes_off_et_lecture() {
    let e = env(ModeEcriture::Lecture, LONG, KEYCLOAK).await;
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    assert_eq!(v["code"], "mode_lecture");
    // L'aperçu fonctionne en mode lecture.
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        json!({"cluster": "keycloak", "apercu": true}),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    let r = attendre(&e, &e.admin_kc, &v).await;
    assert!(
        r["report"]["summary"]
            .as_str()
            .unwrap()
            .starts_with("aperçu"),
        "{r}"
    );
    assert!(e.monde.commandes().is_empty());
    let e = env(ModeEcriture::Off, LONG, KEYCLOAK).await;
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        json!({"cluster": "keycloak", "apercu": true}),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("mode_off"))
    );
}

#[tokio::test]
async fn reauthentification_confirmation_et_entrees() {
    // Session plus ancienne que le seuil : validation supplémentaire requise, rien n'est écrit.
    let e = env(ModeEcriture::Ecriture, Duration::from_nanos(1), KEYCLOAK).await;
    tokio::time::sleep(Duration::from_millis(5)).await;
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({})),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (
            StatusCode::FORBIDDEN,
            Some("validation_supplementaire_requise")
        )
    );
    assert!(e.monde.commandes().is_empty());
    // Connexion récente : mauvaise confirmation et entrées inconnues refusées (422) avant la ligne d'exécution.
    let e = env(ModeEcriture::Ecriture, LONG, KEYCLOAK).await;
    for p in [
        json!({"cluster": "keycloak", "confirmation": "oui"}),
        json!({"cluster": "keycloak"}),
        json!({"cluster": "keycloak", "confirmation": "redemarrer", "uuid": "x"}),
        json!({"cluster": "keycloak", "confirmation": "redemarrer", "groupes_optionnels": ["base"]}),
        json!({"cluster": "inconnu", "confirmation": "redemarrer"}),
    ] {
        let (s, v) = soumettre(&e, &e.admin_kc, "cluster-redemarrage", p).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    }
    assert!(e.monde.commandes().is_empty());
    // L'en-tête anti-CSRF est exigé.
    let r =
        e.ui.clone()
            .oneshot(
                Request::builder()
                    .method("POST")
                    .uri("/api/tasks")
                    .header(header::COOKIE, format!("deployer_session={}", e.admin_kc))
                    .header(header::CONTENT_TYPE, "application/json")
                    .body(Body::from(
                        json!({"pipeline": "cluster-redemarrage", "params": redemarrer(json!({}))})
                            .to_string(),
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(r.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test(start_paused = true)]
async fn redemarrage_complet_audit_chaine_et_seuil_quotidien() {
    let e = env(ModeEcriture::Ecriture, LONG, KEYCLOAK).await;
    // Trois opérations dans la journée : la quatrième exige la confirmation forte.
    for _ in 0..3 {
        let (s, v) = soumettre(
            &e,
            &e.admin_kc,
            "cluster-redemarrage",
            redemarrer(json!({})),
        )
        .await;
        assert_eq!(s, StatusCode::ACCEPTED, "{v}");
        let r = attendre(&e, &e.admin_kc, &v).await;
        assert!(
            r["report"]["summary"].as_str().unwrap().contains("terminé"),
            "{r}"
        );
    }
    assert_eq!(e.monde.commandes().len(), 6);
    assert!(e.monde.max_hors_simultanes() <= 1);
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({})),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("confirmation_forte_requise"))
    );
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({"confirmation_forte": true})),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    attendre(&e, &e.admin_kc, &v).await;
    // L'audit est chaîné et lisible par l'administrateur, avec les adresses et tâches.
    assert_eq!(e.audit.verifier().unwrap(), Ok(()));
    let (s, a) = envoyer(
        &e.ui,
        "GET",
        "/api/clusters/audit",
        (None, Some(&e.admin_kc)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(a["chaine"]["intacte"], true);
    assert!(a["entrees"].as_array().unwrap().len() >= 10);
    assert!(a["entrees"][0]["domaine"] == "cluster");
    // Lectures : liste et fiche, droit de lancer propre à l'utilisateur.
    let (s, l) = envoyer(
        &e.ui,
        "GET",
        "/api/clusters",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(l["clusters"][0]["cluster"], "keycloak");
    assert_eq!(l["clusters"][0]["peut_lancer"], false);
    let (_, l) = envoyer(
        &e.ui,
        "GET",
        "/api/clusters",
        (None, Some(&e.admin_kc)),
        None,
    )
    .await;
    assert_eq!(l["clusters"][0]["peut_lancer"], true);
    let (s, f) = envoyer(
        &e.ui,
        "GET",
        "/api/clusters/keycloak",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(f["definition"]["membres"]["project"]["hote"], "100.64.0.12");
    assert_eq!(f["derniers"].as_array().unwrap().len(), 4);
    assert_eq!(f["derniers"][0]["reprenable"], false);
    assert_eq!(
        envoyer(
            &e.ui,
            "GET",
            "/api/clusters/nexistepas",
            (None, Some(&e.lecteur)),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test(start_paused = true)]
async fn un_redemarrage_en_cours_bloque_le_second_en_409() {
    let e = env(ModeEcriture::Ecriture, LONG, KEYCLOAK).await;
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED, "{v}");
    tokio::time::sleep(Duration::from_millis(10)).await;
    let (s, v2) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({})),
    )
    .await;
    assert_eq!(
        (s, v2["code"].as_str()),
        (StatusCode::CONFLICT, Some("deja_en_cours"))
    );
    // L'état affiche l'opération en cours.
    let (_, l) = envoyer(
        &e.ui,
        "GET",
        "/api/clusters/keycloak",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert!(l["en_operation"]["run_id"].is_string(), "{l}");
    attendre(&e, &e.admin_kc, &v).await;
}

#[tokio::test(start_paused = true)]
async fn conflit_avec_traefik_en_409_en_conflit() {
    let e = env(ModeEcriture::Ecriture, LONG, KEYCLOAK).await;
    let (s, t) = soumettre(&e, &e.operateur, "traefik-synchronisation", json!({})).await;
    assert_eq!(s, StatusCode::ACCEPTED, "{t}");
    tokio::time::sleep(Duration::from_millis(10)).await;
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({})),
    )
    .await;
    assert_eq!(
        (s, v["code"].as_str()),
        (StatusCode::CONFLICT, Some("en_conflit"))
    );
    assert!(
        v["message"].as_str().unwrap().contains("/runs/"),
        "le message nomme la tâche en cause : {v}"
    );
    // L'aperçu n'écrit rien : il n'est pas en conflit.
    let (s, _) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        json!({"cluster": "keycloak", "apercu": true}),
    )
    .await;
    assert_eq!(s, StatusCode::ACCEPTED);
    e.traefik.notify_waiters();
    assert!(e.monde.commandes().is_empty());
}

#[tokio::test]
async fn groupes_optionnels_exposes_par_l_api_et_valides_a_l_admission() {
    // Keycloak déclare le groupe `database` (les deux bases) ; « base » n'existe pas.
    let d = KEYCLOAK;
    let e = env(ModeEcriture::Ecriture, LONG, d).await;
    let (s, v) = envoyer(
        &e.ui,
        "GET",
        "/api/clusters/keycloak",
        (None, Some(&e.admin_kc)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{v}");
    assert_eq!(
        v["definition"]["groupes_optionnels"]["database"]["titre"],
        "Bases de données"
    );
    assert_eq!(
        v["definition"]["membres"]["data2"]["ressources"][1]["groupe"],
        "database"
    );
    // Chaque ressource est reliée à son membre, son serveur et sa liaison ; sans URL publique configurée, pas de lien et un motif clair.
    let r = &v["ressources"]["data2/keycloak/database"];
    assert_eq!(r["membre"], "data2", "{v}");
    assert_eq!(r["serveur"], "data2");
    assert!(r["uuid"].is_string(), "{r}");
    assert!(r["lien"].is_null(), "{r}");
    assert_eq!(r["motif_code"], "url_publique", "{r}");
    assert!(
        r["motif_sans_lien"]
            .as_str()
            .unwrap()
            .contains("COOLIFY_INFRA_PUBLIC_URL"),
        "{r}"
    );
    // Un groupe inconnu est refusé avant la ligne d'exécution (422) ; un groupe déclaré est admis.
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({"groupes_optionnels": ["redis"]})),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{v}");
    let (s, v) = soumettre(
        &e,
        &e.admin_kc,
        "cluster-redemarrage",
        redemarrer(json!({"groupes_optionnels": ["database"], "apercu": true})),
    )
    .await;
    assert!(s.is_success(), "{s} {v}");
}
