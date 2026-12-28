//! Clients Keycloak (étapes 1 et 2) côté web : droits dédiés, lecture et lien par tâches, routes en lecture seule, et **preuve que
//! l'écoute exposée à GitHub (8081) ne connaît ni ne lance aucune pipeline Keycloak**.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::Utc;
use deployer_adapters::oidc::{OidcClient, OidcConfig};
use deployer_adapters::MemRunStore;
use deployer_application::deploy::fakes::*;
use deployer_application::deploy::*;
use deployer_application::keycloak::*;
use deployer_application::{InfraRepo, PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::deploy::{Claims, ResourcesConfig};
use deployer_domain::keycloak::{
    CentralConfig, ClientObserve, DetailClient, KeycloakPolicy, Mode, RoleClient, StackFile,
    ATTR_GERE, ATTR_ID,
};
use deployer_domain::{Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::keycloak_api::KeycloakWeb;
use deployer_web::{gateway_router, router, AppState, AuthMode, GatewayState, Sessions};
use http_body_util::BodyExt;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;
use tower::ServiceExt;

const YAML: &str = "version: 1\nserveurs: { project: { coolify: PROJECT } }\nressources:\n  api-prod:\n    serveur: project\n    uuid: \"aaaaaaaaaaaaaaaaaaaaaaaa\"\n    depots: [silvainlud/api]\n    environnements: [production]\n    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }\n";
const TOKEN: &str = "jeton-github-de-test";
const CENTRAL: &str =
    "version: 1\nbase_url: https://auth.silvain.eu\nrealms:\n  - nom: Silvain.Eu\n";
const STACK: &str = "version: 1\nclients:\n  - {id: dozzle, realm: Silvain.Eu, client_id: dozzle, profil: web-confidentiel, ressource: data2/dozzle}\n";

struct Repo;
#[async_trait::async_trait]
impl InfraRepo for Repo {
    async fn catalog(&self) -> Result<deployer_domain::Catalog, deployer_application::AppError> {
        let node = |p: &str| deployer_domain::Node {
            path: p.into(),
            server: "project".into(),
            has_compose: true,
            own_services: Default::default(),
            all_services: Default::default(),
            link: None,
        };
        Ok(deployer_domain::Catalog {
            nodes: [("project/bield", node("project/bield"))]
                .map(|(k, v)| (k.to_string(), v))
                .into(),
            revision: None,
        })
    }
    async fn diagram(
        &self,
    ) -> Result<deployer_domain::NetworkDiagram, deployer_application::AppError> {
        unreachable!()
    }
}

fn client(id: &str) -> ClientObserve {
    ClientObserve {
        realm: "Silvain.Eu".into(),
        uuid: format!("u-{id}"),
        client_id: id.into(),
        actif: true,
        protocole: "openid-connect".into(),
        ..Default::default()
    }
}

struct Env {
    gw: axum::Router,
    ui: axum::Router,
    kc: Arc<FakeKeycloak>,
    runs: Arc<RunService>,
    sessions: Sessions,
    lecteur: String,
    op_deployer: String,
    op_keycloak: String,
    admin_keycloak: String,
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

fn env(mode: Mode) -> Env {
    env_avec(mode, 600_000)
}

fn env_avec(mode: Mode, reauth_s: u64) -> Env {
    env_avec_oidc(mode, reauth_s, None)
}

fn env_avec_oidc(mode: Mode, reauth_s: u64, issuer: Option<String>) -> Env {
    let mut dozzle = client("dozzle");
    dozzle.attributs.insert(ATTR_GERE.into(), "true".into());
    dozzle.attributs.insert(ATTR_ID.into(), "dozzle".into());
    let kc = Arc::new(FakeKeycloak::avec(
        "Silvain.Eu",
        vec![client("account"), client("bield"), dozzle],
    ));
    let config = Arc::new(
        FakeConfigSource::new(KeycloakConfig {
            central: Some(CentralConfig::from_yaml(CENTRAL).unwrap()),
            stacks: vec![StackDeclaration {
                fichier: "src/data2/dozzle/keycloak.yaml".into(),
                contenu: StackFile::from_yaml(STACK).unwrap(),
            }],
            problemes: vec![],
        })
        .avec_fichier("src/data2/dozzle/keycloak.yaml", STACK),
    );
    let service = Arc::new(KeycloakService::new(
        mode,
        kc.clone(),
        config.clone(),
        Arc::new(Repo),
        Arc::new(SystemClock),
        vec![],
    ));
    let dir = tempfile::tempdir().unwrap();
    let db = deployer_adapters::SqliteDb::open(dir.path().join("d.db")).unwrap();
    std::mem::forget(dir);
    let brouillon = Arc::new(KeycloakLinkDrafts::new(
        service.clone(),
        Arc::new(deployer_adapters::SqliteLinkDraftStore::keycloak(db)),
        config,
        Arc::new(SystemClock),
    ));
    let source: Arc<dyn deployer_application::compliance::ChangeSource> = brouillon.clone();
    let suivi = Arc::new(deployer_application::compliance::ComplianceService::new(
        deployer_application::compliance::Portee {
            branche: "liens-keycloak",
            titre: "Liens Keycloak",
            vide: "aucun lien au brouillon",
        },
        vec![source],
        Arc::new(deployer_web::confirmations_api::build_publisher(&|_| None)),
        Arc::new(SystemClock),
    ));
    let kcweb = Arc::new(KeycloakWeb {
        service,
        audit: Arc::new(MemAudit::default()),
        brouillon,
        suivi,
        reauth: std::time::Duration::from_millis(reauth_s),
        policy: KeycloakPolicy {
            operator_groups: vec!["deployer-keycloak".into()],
            admin_groups: vec!["deployer-keycloak-admin".into()],
        },
    });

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
    // Un seul répartiteur partagé par les deux écoutes (comme en production) : les pipelines Keycloak y sont enregistrées.
    let registry = deployer_web::keycloak_api::register(
        PipelineRegistry::default().with(Arc::new(github_pipelines::DeployPipeline::new(
            deploy.clone(),
        ))),
        &kcweb,
    );
    let runs = RunService::new(
        registry,
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    let gw = gateway_router(GatewayState {
        service: deploy,
        runs: runs.clone(),
        version: "t".into(),
    });

    let sessions = Sessions::with_diagnostic("2".into(), Duration::from_secs(300));
    let mk =
        |s: &Sessions, id: Identity, role: Option<Role>| s.create(Session { identity: id, role });
    let lecteur = mk(&sessions, qui("lecteur", &[]), Some(Role::Viewer));
    let op_deployer = mk(
        &sessions,
        qui("op", &["deployer-admins"]),
        Some(Role::Operator),
    );
    let op_keycloak = mk(
        &sessions,
        qui("kc", &["deployer-keycloak"]),
        Some(Role::Viewer),
    );
    let admin_keycloak = mk(
        &sessions,
        qui("adm", &["deployer-keycloak-admin"]),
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
        // Authentification réelle (pas le mode développement, qui donnerait tous les droits Keycloak).
        auth: AuthMode::Oidc(Arc::new(OidcClient::new(OidcConfig {
            issuer: issuer.unwrap_or_else(|| "https://auth.example.test/realms/x".into()),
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
    state.operations.keycloak = Some(kcweb);
    Env {
        gw,
        ui: router(state),
        kc,
        runs,
        sessions,
        lecteur,
        op_deployer,
        op_keycloak,
        admin_keycloak,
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

fn validation_test(e: &Env, cookie: &str, p: &str, params: &Value) -> String {
    let normalized = e.runs.preparer_action_step_up(p, params).unwrap();
    let state = deployer_web::auth::random_token();
    let pending = deployer_adapters::oidc::PendingLogin {
        state: state.clone(),
        nonce: "test".into(),
        verifier: "test".into(),
    };
    let action = deployer_web::auth::StepUpAction {
        pipeline: p.into(),
        params: normalized,
        snapshot: Value::Null,
    };
    let id = e
        .sessions
        .begin_step_up(cookie, action, pending, Duration::from_secs(300))
        .unwrap();
    let subject = e.sessions.get(cookie).unwrap().identity.subject;
    assert!(e.sessions.take_step_up_login(cookie, &state).is_some());
    assert!(e.sessions.finish_step_up(cookie, &id, &subject));
    id
}

/// Soumet depuis l'interface ; renvoie (statut de la soumission, résultat une fois fini).
async fn lancer(e: &Env, cookie: &str, p: &str, params: Value) -> (StatusCode, Value) {
    let mut body = tache(p, params.clone()).unwrap();
    if p == "keycloak-application" && e.runs.preparer_action_step_up(p, &params).is_ok() {
        body["step_up"] = json!(validation_test(e, cookie, p, &params));
    }
    let (s, v) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(cookie)),
        Some(body),
    )
    .await;
    if s != StatusCode::ACCEPTED {
        return (s, v);
    }
    let url = v["resultat"].as_str().unwrap().to_string();
    for _ in 0..300 {
        let (s, r) = envoyer(&e.ui, "GET", &url, (None, Some(cookie)), None).await;
        if s == StatusCode::OK
            || s == StatusCode::CONFLICT
            || s == StatusCode::INTERNAL_SERVER_ERROR
        {
            return (s, r["resultat"].clone());
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("résultat indisponible");
}

#[tokio::test]
async fn application_step_up_requise_liee_a_la_session_et_selection_et_unique() {
    let e = env(Mode::Ecriture);
    let params = json!({"empreinte": "a".repeat(64), "lignes": ["Silvain.Eu/dozzle"]});
    let direct = tache("keycloak-application", params.clone());
    let (status, body) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.op_keycloak)),
        direct,
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("step_up_requis"))
    );
    let id = validation_test(&e, &e.op_keycloak, "keycloak-application", &params);
    let endpoint = format!("/api/step-up/{id}");
    assert_eq!(
        envoyer(
            &e.ui,
            "GET",
            &endpoint,
            (None, Some(&e.admin_keycloak)),
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        envoyer(&e.ui, "GET", &endpoint, (None, Some(&e.op_keycloak)), None)
            .await
            .0,
        StatusCode::OK
    );
    let changed = json!({"pipeline": "keycloak-application", "params": {"empreinte": "a".repeat(64), "lignes": ["Silvain.Eu/autre"]}, "step_up": id});
    let (status, body) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.op_keycloak)),
        Some(changed),
    )
    .await;
    assert_eq!(
        (status, body["code"].as_str()),
        (StatusCode::CONFLICT, Some("action_modifiee"))
    );
    let body = json!({"pipeline": "keycloak-application", "params": params, "step_up": id});
    let (wrong_session, _) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.admin_keycloak)),
        Some(body.clone()),
    )
    .await;
    assert_eq!(wrong_session, StatusCode::FORBIDDEN);
    let (a, b) = tokio::join!(
        envoyer(
            &e.ui,
            "POST",
            "/api/tasks",
            (None, Some(&e.op_keycloak)),
            Some(body.clone())
        ),
        envoyer(
            &e.ui,
            "POST",
            "/api/tasks",
            (None, Some(&e.op_keycloak)),
            Some(body)
        )
    );
    assert_eq!(
        [a.0, b.0]
            .iter()
            .filter(|s| **s == StatusCode::ACCEPTED)
            .count(),
        1
    );
    assert_eq!(
        [a.0, b.0]
            .iter()
            .filter(|s| **s == StatusCode::FORBIDDEN)
            .count(),
        1
    );
    assert_eq!(
        envoyer(&e.ui, "GET", &endpoint, (None, Some(&e.op_keycloak)), None)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
}

#[tokio::test]
async fn retour_step_up_annule_ne_valide_pas_l_action() {
    let e = env(Mode::Ecriture);
    let params = json!({"empreinte": "a".repeat(64)});
    let state = deployer_web::auth::random_token();
    let id = e
        .sessions
        .begin_step_up(
            &e.op_keycloak,
            deployer_web::auth::StepUpAction {
                pipeline: "keycloak-application".into(),
                params: e
                    .runs
                    .preparer_action_step_up("keycloak-application", &params)
                    .unwrap(),
                snapshot: Value::Null,
            },
            deployer_adapters::oidc::PendingLogin {
                state: state.clone(),
                nonce: "n".into(),
                verifier: "v".into(),
            },
            Duration::from_secs(300),
        )
        .unwrap();
    let response =
        e.ui.clone()
            .oneshot(
                Request::builder()
                    .uri(format!("/auth/callback?error=access_denied&state={state}"))
                    .header(
                        header::COOKIE,
                        format!("deployer_session={}", e.op_keycloak),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .starts_with("/step-up?erreur=refuse"));
    let body = json!({"pipeline": "keycloak-application", "params": params, "step_up": id});
    let (status, _) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.op_keycloak)),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn preparation_par_et_retour_annule_ne_creent_pas_de_tache() {
    use axum::{
        extract::State,
        routing::{get, post},
        Form, Json,
    };
    use std::sync::Mutex;
    #[derive(Clone)]
    struct Mock {
        issuer: String,
        form: Arc<Mutex<Option<HashMap<String, String>>>>,
    }
    async fn discovery(State(mock): State<Mock>) -> Json<Value> {
        Json(
            json!({"issuer": mock.issuer, "authorization_endpoint": format!("{}/auth", mock.issuer),
            "token_endpoint": format!("{}/token", mock.issuer), "jwks_uri": format!("{}/jwks", mock.issuer),
            "pushed_authorization_request_endpoint": format!("{}/par", mock.issuer)}),
        )
    }
    async fn par(
        State(mock): State<Mock>,
        Form(form): Form<HashMap<String, String>>,
    ) -> Json<Value> {
        *mock.form.lock().unwrap() = Some(form);
        Json(json!({"request_uri":"urn:request:test","expires_in":60}))
    }
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let forms = Arc::new(Mutex::new(None));
    let mock = axum::Router::new()
        .route("/.well-known/openid-configuration", get(discovery))
        .route("/par", post(par))
        .with_state(Mock {
            issuer: issuer.clone(),
            form: forms.clone(),
        });
    let server = tokio::spawn(async move { axum::serve(listener, mock).await.unwrap() });
    let e = env_avec_oidc(Mode::Ecriture, 600_000, Some(issuer));
    let params = json!({"empreinte": "a".repeat(64), "lignes": ["Silvain.Eu/dozzle"]});
    let (status, body) = envoyer(
        &e.ui,
        "POST",
        "/api/step-up",
        (None, Some(&e.op_keycloak)),
        tache("keycloak-application", params.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(body["url"].as_str().unwrap().contains("request_uri="));
    assert_eq!(body["params"]["lignes"], params["lignes"]);
    let form = forms.lock().unwrap().clone().unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&form["claims"]).unwrap()["id_token"]["acr"]["values"][0],
        "2"
    );
    let id = body["id"].as_str().unwrap();
    let response =
        e.ui.clone()
            .oneshot(
                Request::builder()
                    .uri(format!(
                        "/auth/callback?error=access_denied&state={}",
                        form["state"]
                    ))
                    .header(
                        header::COOKIE,
                        format!("deployer_session={}", e.op_keycloak),
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
    assert_eq!(response.status(), StatusCode::SEE_OTHER);
    assert!(response.headers()[header::LOCATION]
        .to_str()
        .unwrap()
        .starts_with("/step-up?erreur=refuse"));
    let request = json!({"pipeline":"keycloak-application","params":params,"step_up":id});
    let (status, _) = envoyer(
        &e.ui,
        "POST",
        "/api/tasks",
        (None, Some(&e.op_keycloak)),
        Some(request),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(e.kc.appels().is_empty());
    server.abort();
}

#[tokio::test]
async fn l_ecoute_github_ne_connait_et_ne_lance_aucune_pipeline_keycloak() {
    let e = env(Mode::Ecriture);
    for p in [
        "keycloak-lecture",
        "keycloak-lien-brouillon",
        "keycloak-lien-retrait",
        "keycloak-lien-pull-request",
        "keycloak-resync",
        "keycloak-plan",
        "keycloak-application",
        "keycloak-suppression",
        "keycloak-suppression-preparation",
    ] {
        let (s, v) = envoyer(
            &e.gw,
            "POST",
            "/api/tasks",
            (Some(TOKEN), None),
            tache(p, json!({})),
        )
        .await;
        assert!(
            s == StatusCode::FORBIDDEN || s == StatusCode::NOT_FOUND,
            "{p} lancée depuis GitHub : {s} {v}"
        );
    }
    // et jamais sans jeton
    let (s, _) = envoyer(
        &e.gw,
        "POST",
        "/api/tasks",
        (None, None),
        tache("keycloak-lecture", json!({})),
    )
    .await;
    assert_eq!(s, StatusCode::UNAUTHORIZED);
    // le catalogue des pipelines servi à GitHub n'en liste aucune
    let (s, v) = envoyer(&e.gw, "GET", "/api/pipelines", (Some(TOKEN), None), None).await;
    assert_eq!(s, StatusCode::OK);
    assert!(!v.to_string().contains("keycloak"), "{v}");
    // le routeur de l'écoute GitHub n'expose aucune route /api/keycloak
    for uri in [
        "/api/keycloak",
        "/api/keycloak/inventaire",
        "/api/keycloak/liens",
    ] {
        let (s, _) = envoyer(&e.gw, "GET", uri, (Some(TOKEN), None), None).await;
        assert!(s != StatusCode::OK, "{uri}");
    }
    // aucune lecture ni écriture n'a eu lieu
    assert!(e.kc.appels().is_empty());
}

#[tokio::test]
async fn la_lecture_est_ouverte_au_lecteur_et_classe_les_clients() {
    let e = env(Mode::Lecture);
    let (s, r) = lancer(&e, &e.lecteur, "keycloak-lecture", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let clients = &r["inventaire"]["realms"][0]["clients"];
    let classe = |id: &str| {
        clients
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["client"]["client_id"] == id)
            .unwrap()["classe"]["classe"]
            .clone()
    };
    assert_eq!(classe("account"), "systeme");
    let account = clients
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["client"]["client_id"] == "account")
        .unwrap();
    assert_eq!(account["client"]["realm"], "Silvain.Eu");
    assert_eq!(account["client"]["client_id"], "account");
    assert_eq!(account["client"]["uuid"], "");
    assert!(account["client"]["nom"].is_null());
    assert_eq!(account["client"]["redirections"], json!([]));
    assert_eq!(classe("bield"), "non_lie");
    assert_eq!(classe("dozzle"), "gere");
    assert_eq!(r["mode"], "lecture");
    // les routes GET relisent le dernier inventaire sans rappeler Keycloak
    let n = e.kc.appels().len();
    let (s, v) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/inventaire",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(v["inventaire"]["realms"][0]["realm"], "Silvain.Eu");
    assert_eq!(e.kc.appels().len(), n);
    let (_, st) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(
        (st["mode"].as_str(), st["role_keycloak"].as_str()),
        (Some("lecture"), Some("aucun"))
    );
    // diagnostic : noms réels attendus et groupes lus, rien d'autre
    let d = &st["diagnostic_droit"];
    assert_eq!(d["groupes_operateur"][0], "deployer-keycloak");
    assert_eq!(d["groupes_admin"][0], "deployer-keycloak-admin");
    assert!(d["groupes_lus"].is_array());
}

#[tokio::test]
async fn le_lien_exige_le_droit_keycloak_pas_le_role_operateur() {
    let e = env(Mode::Lecture);
    let params = json!({"realm": "Silvain.Eu", "client_id": "bield", "ressource": "project/bield"});
    for cookie in [&e.lecteur, &e.op_deployer] {
        let (s, v) = lancer(&e, cookie, "keycloak-lien-brouillon", params.clone()).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
        assert_eq!(v["code"], "role_keycloak_insuffisant");
    }
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-lien-brouillon", params).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["lien"]["ressource"], "project/bield");
    assert_eq!(r["lien"]["fichier"], "src/project/bield/keycloak.yaml");
    assert!(r["lien"]["contenu"]
        .as_str()
        .unwrap()
        .contains("mode: observe"));
    // le brouillon porte le lien, sans pull request possible sans jeton GitHub (rien n'est publié)
    let (_, b) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/brouillon",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(b["suivi"]["total"], 1, "{b}");
    assert_eq!(b["fichiers"][0]["liens"][0], "Silvain.Eu/bield");
    assert!(b["suivi"]["apercu"][0]["diff"]
        .as_str()
        .unwrap()
        .contains("+  - id: bield"));
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-lien-pull-request", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["erreur"]["code"], "proposition_impossible");
    // retrait du brouillon
    let (s, _) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-lien-retrait",
        json!({"fichier": "src/project/bield/keycloak.yaml"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    let (_, b) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/brouillon",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(b["suivi"]["total"], 0);
    let (s, _) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-lien-retrait",
        json!({"fichier": "../x"}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, l) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/liens",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    // rien n'a été écrit : seul le keycloak.yaml du dépôt déclare un lien (dozzle, géré)
    assert_eq!(l["liens"].as_array().unwrap().len(), 1);
    assert_eq!(l["liens"][0]["client_id"], "dozzle");
    assert_eq!(l["declarations"][0]["mode"], "gere");
}

#[tokio::test]
async fn le_plan_exige_le_droit_keycloak_et_ne_s_expose_pas_sur_github() {
    let e = env(Mode::Lecture);
    for cookie in [&e.lecteur, &e.op_deployer] {
        let (s, v) = lancer(&e, cookie, "keycloak-plan", json!({})).await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{v}");
    }
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-plan", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    // le dépôt de test a un client géré sans `urls` : le plan est refusé, jamais contourné
    assert_eq!(r["erreur"]["code"], "configuration_invalide", "{r}");
    let (s, v) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/plan",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(v["plan"].is_null());
}

#[tokio::test]
async fn l_application_exige_le_droit_keycloak_le_mode_ecriture_et_l_audit_est_reserve_a_l_admin() {
    let e = env(Mode::Lecture);
    let params = json!({"empreinte": "a".repeat(64)});
    for cookie in [&e.lecteur, &e.op_deployer] {
        let (s, _) = lancer(&e, cookie, "keycloak-application", params.clone()).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }
    let (s, _) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-application",
        json!({"empreinte": "zz"}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-application", params).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["erreur"]["code"], "mode_ecriture_requis");
    assert!(
        e.kc.appels().is_empty(),
        "aucune lecture ni écriture hors mode écriture"
    );
    for cookie in [&e.lecteur, &e.op_deployer] {
        let (s, _) = lancer(&e, cookie, "keycloak-injection", json!({})).await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-injection", json!({})).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["erreur"]["code"], "mode_ecriture_requis");
    // adoption et suppression : administrateur seulement (l'opérateur est refusé)
    for p in [
        "keycloak-adoption",
        "keycloak-suppression",
        "keycloak-suppression-preparation",
    ] {
        let (s, _) = lancer(
            &e,
            &e.op_keycloak,
            p,
            json!({"realm": "R", "client_id": "c", "confirmation": "c"}),
        )
        .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{p}");
    }
    // journal : ni le lecteur ni l'opérateur
    for cookie in [&e.lecteur, &e.op_keycloak] {
        let (s, _) = envoyer(
            &e.ui,
            "GET",
            "/api/keycloak/audit",
            (None, Some(cookie)),
            None,
        )
        .await;
        assert_eq!(s, StatusCode::FORBIDDEN);
    }
}

#[tokio::test]
async fn un_client_systeme_ne_se_lie_pas_meme_a_la_main() {
    let e = env(Mode::Ecriture);
    let (s, r) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-lien-brouillon",
        json!({"realm": "Silvain.Eu", "client_id": "account", "ressource": "project/bield"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(r["erreur"]["code"], "systeme_protege");
    assert_eq!(r["erreur"]["statut"], 403);
    // entrées invalides : refusées avant toute exécution
    let (s, _) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-lien-brouillon",
        json!({"realm": "../x", "client_id": "a", "ressource": "r"}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
}

#[tokio::test]
async fn mode_off_refuse_et_les_routes_exigent_une_session() {
    let e = env(Mode::Off);
    let (_, r) = lancer(&e, &e.lecteur, "keycloak-lecture", json!({})).await;
    assert_eq!(r["erreur"]["code"], "keycloak_desactive");
    assert!(e.kc.appels().is_empty());
    for uri in [
        "/api/keycloak",
        "/api/keycloak/inventaire",
        "/api/keycloak/liens",
    ] {
        let (s, _) = envoyer(&e.ui, "GET", uri, (None, None), None).await;
        assert_eq!(s, StatusCode::UNAUTHORIZED, "{uri}");
    }
}

#[tokio::test]
async fn adoption_et_suppression_exigent_une_connexion_recente() {
    let e = env_avec(Mode::Ecriture, 5);
    std::thread::sleep(std::time::Duration::from_millis(30));
    for p in [
        "keycloak-adoption",
        "keycloak-suppression",
        "keycloak-suppression-preparation",
    ] {
        let (s, r) = lancer(
            &e,
            &e.admin_keycloak,
            p,
            json!({"realm": "Silvain.Eu", "client_id": "bield", "confirmation": "bield"}),
        )
        .await;
        assert_eq!(s, StatusCode::FORBIDDEN, "{p} {r}");
        assert_eq!(r["code"], "validation_supplementaire_requise", "{r}");
    }
    // les autres pipelines Keycloak n'exigent pas de nouvelle connexion
    let (s, _) = lancer(&e, &e.admin_keycloak, "keycloak-plan", json!({})).await;
    assert_eq!(s, StatusCode::OK);
    // connexion récente : l'action est admise (puis refusée par le service : pas d'écriture montée ici)
    let e = env(Mode::Ecriture);
    let (s, _) = lancer(
        &e,
        &e.admin_keycloak,
        "keycloak-adoption",
        json!({"realm": "Silvain.Eu", "client_id": "bield"}),
    )
    .await;
    assert_ne!(s, StatusCode::FORBIDDEN);
}

#[tokio::test]
async fn la_selection_de_lignes_est_validee_par_la_pipeline() {
    let e = env(Mode::Lecture);
    let ok = "a".repeat(64);
    for (p, params) in [
        (
            "keycloak-application",
            json!({"empreinte": ok, "lignes": "pas-une-liste"}),
        ),
        (
            "keycloak-application",
            json!({"empreinte": ok, "lignes": [1, 2]}),
        ),
        ("keycloak-injection", json!({"lignes": {"x": 1}})),
    ] {
        let (s, r) = lancer(&e, &e.op_keycloak, p, params).await;
        assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY, "{p} {r}");
    }
    // une liste de chaînes est admise (puis refusée par le mode, pas par la validation)
    let (s, r) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-application",
        json!({"empreinte": ok, "lignes": ["Silvain.Eu/dozzle"]}),
    )
    .await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(r["erreur"]["code"], "mode_ecriture_requis");
}

#[tokio::test]
async fn l_apercu_du_lien_ne_met_rien_au_brouillon_et_porte_le_rapport() {
    let e = env(Mode::Lecture);
    let params = json!({"realm": "Silvain.Eu", "client_id": "bield", "ressource": "project/bield", "apercu": true});
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-lien-brouillon", params).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert!(r["lien"]["rapport"]
        .as_array()
        .is_some_and(|a| !a.is_empty()));
    assert!(r["lien"]["entree"]
        .as_str()
        .unwrap()
        .contains("client_id: bield"));
    let (_, b) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/brouillon",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(b["suivi"]["total"], 0, "{b}");
}

#[tokio::test]
async fn la_fiche_d_un_client_est_en_lecture_seule_sans_secret_et_bornee_au_realm() {
    let e = env(Mode::Lecture);
    let (st, f) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/clients/Silvain.Eu/dozzle",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(f["client_id"], "dozzle");
    assert!(f["entree"].as_str().unwrap().contains("client_id: dozzle"));
    let appels_avant = e.kc.appels().len();
    // client système : consultable uniquement sous forme minimale, sans lecture détaillée
    let (st, f) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/clients/Silvain.Eu/account",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(f["realm"], "Silvain.Eu");
    assert_eq!(f["client_id"], "account");
    assert_eq!(f["lue"], false);
    assert_eq!(f["rapport"], json!([]));
    assert!(f["entree"].as_str().unwrap().contains("client_id: account"));
    assert!(!f["entree"].as_str().unwrap().contains("roles:"));
    assert!(!e
        .kc
        .appels()
        .iter()
        .skip(appels_avant)
        .any(|a| a.starts_with("detail ")));
    // inexistant : 404 ; realm non couvert : 422 ; sans connexion : 401
    let (st, v) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/clients/Silvain.Eu/inconnu",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(
        (st, v["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("client_introuvable"))
    );
    let (st, _) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/clients/autre/dozzle",
        (None, Some(&e.lecteur)),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    let (st, _) = envoyer(
        &e.ui,
        "GET",
        "/api/keycloak/clients/Silvain.Eu/dozzle",
        (None, None),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
}

fn detail_dozzle(e: &Env) {
    e.kc.definir_detail(
        "Silvain.Eu",
        "u-dozzle",
        Ok(DetailClient {
            client: json!({
                "clientId": "dozzle", "publicClient": false, "standardFlowEnabled": true,
                "rootUrl": "https://d.silvain.eu", "redirectUris": ["https://d.silvain.eu/cb"],
                "secret": "SECRET-A-NE-JAMAIS-REPRENDRE"
            }),
            roles: vec![RoleClient {
                nom: "viewer".into(),
                ..Default::default()
            }],
            non_lus: vec![],
        }),
    );
}

#[tokio::test]
async fn la_resynchronisation_propose_les_ecarts_sans_secret_et_sans_rien_ecrire() {
    let e = env(Mode::Lecture);
    detail_dozzle(&e);
    let params = json!({"realm": "Silvain.Eu", "client_id": "dozzle"});
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-resync", params.clone()).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let cles: Vec<&str> = r["ecarts"]["ecarts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| x["cle"].as_str().unwrap())
        .collect();
    assert!(
        cles.contains(&"urls.racine|") && cles.contains(&"roles.client|viewer"),
        "{r}"
    );
    assert_eq!(r["ecarts"]["fichier"], "src/data2/dozzle/keycloak.yaml");
    assert!(!r.to_string().contains("SECRET-A-NE-JAMAIS-REPRENDRE"));
    // le lecteur n'a pas le droit ; un client non lié est refusé
    let (s, _) = lancer(&e, &e.lecteur, "keycloak-resync", params).await;
    assert_eq!(s, StatusCode::FORBIDDEN);
    let (s, r) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-resync",
        json!({"realm": "Silvain.Eu", "client_id": "bield"}),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert_eq!(r["erreur"]["code"], "client_non_lie");
}

#[tokio::test]
async fn la_resynchronisation_selectionnee_ne_change_que_l_ecart_coche_au_brouillon() {
    let e = env(Mode::Lecture);
    detail_dozzle(&e);
    let base =
        json!({"realm": "Silvain.Eu", "client_id": "dozzle", "ecarts": ["roles.client|viewer"]});
    // aperçu : rien au brouillon
    let mut p = base.clone();
    p["etape"] = json!("apercu");
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-resync", p).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    let c = r["resync"]["contenu"]
        .as_str()
        .unwrap_or_else(|| panic!("{r}"));
    assert!(c.contains("viewer") && !c.contains("racine"), "{c}");
    assert!(r["resync"]["diff"].as_str().unwrap().contains("+"));
    let brouillon = || async {
        envoyer(
            &e.ui,
            "GET",
            "/api/keycloak/brouillon",
            (None, Some(&e.lecteur)),
            None,
        )
        .await
        .1
    };
    assert_eq!(brouillon().await["suivi"]["total"], 0);
    // brouillon
    let mut p = base.clone();
    p["etape"] = json!("brouillon");
    let (s, r) = lancer(&e, &e.op_keycloak, "keycloak-resync", p.clone()).await;
    assert_eq!(s, StatusCode::OK, "{r}");
    assert_eq!(brouillon().await["suivi"]["total"], 1);
    // le même client n'entre pas deux fois au brouillon
    let (_, r) = lancer(&e, &e.op_keycloak, "keycloak-resync", p).await;
    assert_eq!(r["erreur"]["code"], "deja_au_brouillon", "{r}");
    // sélection vide ou inconnue : refusées
    let (s, _) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-resync",
        json!({"realm": "Silvain.Eu", "client_id": "dozzle", "etape": "apercu", "ecarts": []}),
    )
    .await;
    assert_eq!(s, StatusCode::UNPROCESSABLE_ENTITY);
    let (_, r) = lancer(&e, &e.op_keycloak, "keycloak-resync", json!({"realm": "Silvain.Eu", "client_id": "dozzle", "etape": "apercu", "ecarts": ["roles.client|inconnu"]})).await;
    assert_eq!(r["erreur"]["code"], "selection_invalide", "{r}");
}

#[tokio::test]
async fn avec_un_brouillon_en_cours_les_ecarts_se_calculent_sur_le_fichier_qui_l_inclut() {
    let e = env(Mode::Lecture);
    detail_dozzle(&e);
    let base = json!({"realm": "Silvain.Eu", "client_id": "dozzle"});
    let avec = |etape: &str, ecarts: Value| {
        let mut p = base.clone();
        p["etape"] = json!(etape);
        p["ecarts"] = ecarts;
        p
    };
    // un brouillon existe déjà sur ce fichier (le rôle viewer y est déjà repris)
    let (_, r) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-resync",
        avec("brouillon", json!(["roles.client|viewer"])),
    )
    .await;
    assert!(r["resync"]["contenu"].as_str().is_some(), "{r}");
    // 1. les écarts : celui que le brouillon couvre est listé « au_brouillon », l'autre reste sélectionnable
    let (_, r) = lancer(&e, &e.op_keycloak, "keycloak-resync", base.clone()).await;
    let ecarts = r["ecarts"]["ecarts"].as_array().unwrap();
    let marque = |c: &str| {
        ecarts
            .iter()
            .find(|x| x["cle"] == c)
            .map(|x| x["au_brouillon"].as_bool().unwrap())
    };
    assert_eq!(marque("roles.client|viewer"), Some(true), "{r}");
    assert_eq!(marque("urls.racine|"), Some(false), "{r}");
    // 2. sélection d'un écart déjà couvert + d'un non couvert : pas d'erreur, seul le second est appliqué, le brouillon est conservé
    let (_, r) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-resync",
        avec("apercu", json!(["roles.client|viewer", "urls.racine|"])),
    )
    .await;
    let c = r["resync"]["contenu"]
        .as_str()
        .unwrap_or_else(|| panic!("{r}"));
    assert!(c.contains("viewer") && c.contains("racine"), "{c}");
    assert_eq!(r["resync"]["ecarts"].as_array().unwrap().len(), 1);
    assert!(r["resync"]["avertissements"]
        .to_string()
        .contains("Déjà résolu par le brouillon"));
    // 3. un écart seulement couvert : aucun changement, aucune erreur
    let (s, r) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-resync",
        avec("apercu", json!(["roles.client|viewer"])),
    )
    .await;
    assert_eq!(s, StatusCode::OK);
    assert!(r["resync"]["ecarts"].as_array().unwrap().is_empty(), "{r}");
    // 4. un identifiant réellement inconnu échoue, en disant la base utilisée
    let (_, r) = lancer(
        &e,
        &e.op_keycloak,
        "keycloak-resync",
        avec("apercu", json!(["roles.client|inconnu"])),
    )
    .await;
    assert_eq!(r["erreur"]["code"], "selection_invalide");
    assert!(
        r["erreur"]["message"]
            .as_str()
            .unwrap()
            .contains("incluant le brouillon en cours"),
        "{r}"
    );
}
