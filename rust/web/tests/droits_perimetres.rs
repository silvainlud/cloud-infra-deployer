//! Droits par périmètre appliqués côté serveur (modèle `Perimetres`) : docs/rust/DROITS-PERIMETRES.md §3, §5, §7.

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use chrono::{Duration, Utc};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::{PipelineRegistry, QueryService, RunService, SystemClock};
use deployer_domain::access::AccessGrants;
use deployer_domain::{Identity, Policy};
use deployer_web::auth::{Session, SessionAccess};
use deployer_web::{router, AccessModel, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use std::sync::Arc;
use tower::ServiceExt;

struct NoCoolify;
#[async_trait::async_trait]
impl deployer_application::CoolifyReader for NoCoolify {
    async fn inventory(&self, _: &[String]) -> deployer_domain::CoolifyInventory {
        Default::default()
    }
}

fn repo_fixture() -> tempfile::TempDir {
    let d = tempfile::tempdir().unwrap();
    let w = |rel: &str, t: &str| {
        let p = d.path().join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    };
    for (path, svc) in [
        ("src/project/losc/api", "api"),
        ("src/project/losc/front", "front"),
        ("src/data2/rcl", "web"),
        ("src/data2/secret", "web"),
    ] {
        w(
            &format!("{path}/compose.yaml"),
            &format!("services:\n  {svc}:\n    image: docker.io/x/{svc}:1\n"),
        );
    }
    w(
        "diagrammes/reseau.yaml",
        "serveurs: {data2: d, project: p}\nexternes: {utilisateurs: U, cloudflare: CF}\nflux:\n  - {de: utilisateurs, vers: project/losc/front, via: public, usage: public-losc}\n  - {de: project/losc/front, vers: project/losc/api, via: local}\n  - {de: cloudflare, vers: data2/secret, via: public, usage: secret-usage}\n  - {de: project/losc/api, vers: data2/rcl, via: tailnet}\n",
    );
    d
}

struct Env {
    app: axum::Router,
    sessions: Sessions,
    _repo: tempfile::TempDir,
}

fn env() -> Env {
    env_with_admin(None)
}

fn env_with_admin(admin: Option<Arc<deployer_application::access_admin::AccessAdmin>>) -> Env {
    let dir = repo_fixture();
    let repo = Arc::new(FsInfraRepo::new(dir.path()));
    let sessions = Sessions::default().with_model(AccessModel::Perimetres);
    let runs = RunService::new(
        PipelineRegistry::default().with(Arc::new(deployer_application::ConsistencyPipeline {
            repo: repo.clone(),
            coolify: Arc::new(NoCoolify),
        })),
        Arc::new(MemRunStore::default()),
        Arc::new(SystemClock),
    );
    let state = AppState {
        diagram_status: Arc::new(deployer_web::status::StatusService::new(
            repo.clone(),
            Arc::new(deployer_adapters::HttpCoolify::new(Default::default())),
        )),
        queries: QueryService::new(repo.clone(), runs.clone()),
        runs,
        auth: AuthMode::Dev(Identity {
            subject: "dev".into(),
            name: "dev".into(),
            email: None,
            picture: None,
            groups: vec![],
        }),
        policy: Policy::default(),
        sessions: sessions.clone(),
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: {
            deployer_web::routes::OperationViews {
                access_admin: admin,
                ..Default::default()
            }
        },
    };
    Env {
        app: router(state),
        sessions,
        _repo: dir,
    }
}

/// Session avec les droits d'un claim donné, valable `minutes` (négatif : déjà expirée).
fn login(e: &Env, groupes: serde_json::Value, minutes: i64) -> String {
    let id = e.sessions.create(Session {
        identity: Identity {
            subject: "u".into(),
            name: "u".into(),
            email: None,
            picture: None,
            groups: vec![],
        },
        role: None,
    });
    let claim = serde_json::json!({"version": 1, "groupes": groupes});
    let (grants, parsed) =
        AccessGrants::from_claim(Some(&claim), Utc::now() + Duration::minutes(minutes));
    assert!(parsed.unwrap().issues.is_empty());
    e.sessions.set_access(
        &id,
        SessionAccess {
            grants,
            subject: "u".into(),
            refresh_token: None,
            issues: vec![],
        },
    );
    id
}

async fn get(e: &Env, path: &str, sid: Option<&str>) -> (StatusCode, serde_json::Value) {
    let mut r = Request::get(path);
    if let Some(s) = sid {
        r = r.header(header::COOKIE, format!("deployer_session={s}"));
    }
    let resp = e
        .app
        .clone()
        .oneshot(r.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = resp.status();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
    )
}

fn grp(id: &str, scope: serde_json::Value, roles: &[&str]) -> serde_json::Value {
    serde_json::json!({"id": id, "groupe": id, "perimetre": scope, "roles": roles})
}

#[tokio::test]
async fn diagram_shows_only_the_scope_and_never_hidden_links() {
    let e = env();
    let sid = login(
        &e,
        serde_json::json!([grp("a", "losc".into(), &["diagram.read"])]),
        5,
    );
    let (st, body) = get(&e, "/api/diagram", Some(&sid)).await;
    assert_eq!(st, StatusCode::OK);
    let text = body.to_string();
    assert!(text.contains("project/losc/api") && text.contains("public-losc"));
    for hidden in [
        "data2/secret",
        "secret-usage",
        "cloudflare",
        "data2/rcl",
        "\"data2\"",
    ] {
        assert!(!text.contains(hidden), "{hidden} révélé : {text}");
    }
    let flux = body["diagram"]["flux"].as_array().unwrap();
    assert_eq!(
        flux.len(),
        2,
        "le lien losc → rcl a une extrémité masquée : {flux:?}"
    );
}

#[tokio::test]
async fn all_scope_still_hides_nothing_resolved_but_global_rights_do_not_open_the_diagram() {
    let e = env();
    let all = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["diagram.read"])]),
        5,
    );
    let (st, body) = get(&e, "/api/diagram", Some(&all)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(body["diagram"]["flux"].as_array().unwrap().len(), 4);
    let global = login(
        &e,
        serde_json::json!([grp(
            "g",
            serde_json::Value::Null,
            &["admin.traefik", "admin.pipelines"]
        )]),
        5,
    );
    assert_eq!(
        get(&e, "/api/diagram", Some(&global)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&e, "/api/diagram/status", Some(&global)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        get(&e, "/api/icones", Some(&global)).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn global_sections_need_their_own_global_right() {
    let e = env();
    let scoped = login(
        &e,
        serde_json::json!([grp(
            "a",
            "tous".into(),
            &["applications.operate", "diagram.read"]
        )]),
        5,
    );
    for path in [
        "/api/traefik",
        "/api/pipelines",
        "/api/confirmations",
        "/api/conformite/coolify",
    ] {
        assert_eq!(
            get(&e, path, Some(&scoped)).await.0,
            StatusCode::FORBIDDEN,
            "{path}"
        );
    }
    let admin = login(
        &e,
        serde_json::json!([grp(
            "g",
            serde_json::Value::Null,
            &["admin.traefik", "admin.pipelines"]
        )]),
        5,
    );
    assert_eq!(
        get(&e, "/api/traefik", Some(&admin)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        get(&e, "/api/pipelines", Some(&admin)).await.0,
        StatusCode::OK
    );
    // droit global présent : la route répond pour sa propre raison (fonction non configurée), pas par un 403
    let conf = login(
        &e,
        serde_json::json!([grp("g", serde_json::Value::Null, &["confirmations.read"])]),
        5,
    );
    assert_eq!(
        get(&e, "/api/confirmations", Some(&conf)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&e, "/api/traefik", Some(&conf)).await.0,
        StatusCode::FORBIDDEN
    );
}

#[tokio::test]
async fn no_session_expired_or_empty_rights_are_refused() {
    let e = env();
    assert_eq!(
        get(&e, "/api/diagram", None).await.0,
        StatusCode::UNAUTHORIZED
    );
    let expired = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["diagram.read"])]),
        -1,
    );
    // pas de jeton de renouvellement : session terminée, jamais de droits prolongés
    assert_eq!(
        get(&e, "/api/diagram", Some(&expired)).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        get(&e, "/api/diagram", Some(&expired)).await.0,
        StatusCode::UNAUTHORIZED
    );
    let none = login(&e, serde_json::json!([]), 5);
    assert_eq!(
        get(&e, "/api/diagram", Some(&none)).await.0,
        StatusCode::FORBIDDEN
    );
    // utilisateur sans aucun droit : /api/me répond (documentation accessible), sans droit
    let (st, me) = get(&e, "/api/me", Some(&none)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(me["acces"]["modele"], "perimetres");
    assert!(me["acces"]["globaux"].as_array().unwrap().is_empty());
    assert!(me["menu"].as_object().unwrap().is_empty());
}

#[tokio::test]
async fn routes_not_yet_classified_are_refused_in_the_new_model() {
    let e = env();
    let all = login(
        &e,
        serde_json::json!([
            grp(
                "a",
                "tous".into(),
                &[
                    "applications.operate",
                    "clusters.operate",
                    "keycloak.admin",
                    "docker-images.operate",
                    "crons.operate",
                    "backups.operate",
                    "executions.operate"
                ]
            ),
            grp(
                "g",
                serde_json::Value::Null,
                &["admin.traefik", "admin.pipelines", "access.manage"]
            )
        ]),
        5,
    );
    // le step-up est désormais classé : une validation inconnue de la session donne 404, jamais « non classée »
    let (st, body) = get(&e, "/api/step-up/abc", Some(&all)).await;
    assert_eq!(
        (st, body["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("step_up_invalide"))
    );
    // le retour arrière de déploiement (workflow GitHub) reste non classé ; les clusters, non montés ici, ne sont jamais admis
    let (st, _) = acces_post_task(&e, &all, "cluster-redemarrage").await;
    assert!(!st.is_success(), "{st}");
    for pipeline in ["deploiement-retour-arriere"] {
        let (st, body) = acces_post_task(&e, &all, pipeline).await;
        assert_eq!(
            (st, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("non_classee")),
            "{pipeline}"
        );
    }
}

async fn acces_post_task(e: &Env, sid: &str, pipeline: &str) -> (StatusCode, serde_json::Value) {
    let r = Request::builder()
        .method("POST")
        .uri("/api/tasks")
        .header(header::COOKIE, format!("deployer_session={sid}"))
        .header("x-requested-with", "deployer")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"pipeline": pipeline, "params": {}}).to_string(),
        ))
        .unwrap();
    let resp = e.app.clone().oneshot(r).await.unwrap();
    let status = resp.status();
    let bytes = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn me_reports_scopes_without_cross_product() {
    let e = env();
    let sid = login(
        &e,
        serde_json::json!([
            grp("a", "losc".into(), &["applications.operate"]),
            grp("b", "autre".into(), &["applications.read"])
        ]),
        5,
    );
    let (_, me) = get(&e, "/api/me", Some(&sid)).await;
    let losc: Vec<_> = me["acces"]["perimetres"]["losc"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    let autre: Vec<_> = me["acces"]["perimetres"]["autre"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert!(losc.contains(&"applications.operate") && losc.contains(&"applications.read"));
    assert_eq!(autre, vec!["applications.read"]);
    // menu : seulement ce qui est ouvert par au moins un périmètre ; l'action suit le droit d'exploitation
    assert_eq!(
        me["menu"],
        serde_json::json!({"applications": {"agir": true}})
    );
}

#[tokio::test]
async fn menu_follows_effective_permissions_and_hides_access_without_the_global_right() {
    let e = env();
    let global = |roles: &[&str]| serde_json::json!({"id": "g", "groupe": "G", "perimetre": null, "roles": roles});
    let sid = login(
        &e,
        serde_json::json!([
            grp("a", "losc".into(), &["backups.read"]),
            global(&["access.manage", "admin.traefik"])
        ]),
        5,
    );
    let (_, me) = get(&e, "/api/me", Some(&sid)).await;
    assert_eq!(
        me["menu"],
        serde_json::json!({"sauvegardes": {"agir": false}, "traefik": {"agir": true}, "acces": {"agir": true}})
    );
}

async fn post_task(e: &Env, sid: &str, pipeline: &str) -> (StatusCode, serde_json::Value) {
    let req = Request::post("/api/tasks")
        .header(header::COOKIE, format!("deployer_session={sid}"))
        .header("x-requested-with", "deployer")
        .header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(
            serde_json::json!({"pipeline": pipeline}).to_string(),
        ))
        .unwrap();
    let resp = e.app.clone().oneshot(req).await.unwrap();
    let status = resp.status();
    let body = resp.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&body).unwrap_or(serde_json::Value::Null),
    )
}

#[tokio::test]
async fn task_admission_is_classified_and_checked_per_impact() {
    let e = env();
    // lecteur d'exécutions seulement : ne lance rien
    let reader = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["executions.read"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &reader, "verification-coherence").await.0,
        StatusCode::FORBIDDEN
    );
    // pipeline non classée : refusée même avec tous les droits périmétrés et globaux
    let all = login(
        &e,
        serde_json::json!([
            grp(
                "a",
                "tous".into(),
                &[
                    "applications.operate",
                    "executions.operate",
                    "keycloak.admin",
                    "clusters.operate",
                    "crons.operate"
                ]
            ),
            grp(
                "g",
                serde_json::Value::Null,
                &["admin.pipelines", "admin.traefik", "access.manage"]
            )
        ]),
        5,
    );
    let (st, body) = post_task(&e, &all, "deploiement-retour-arriere").await;
    assert_eq!(
        (st, body["code"].as_str()),
        (StatusCode::FORBIDDEN, Some("non_classee"))
    );
    // globale : droit global requis
    let admin = login(
        &e,
        serde_json::json!([grp("g", serde_json::Value::Null, &["admin.pipelines"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &admin, "verification-coherence").await.0,
        StatusCode::ACCEPTED
    );
    // opération sur tout le dépôt : un seul périmètre ne suffit pas, `tous` oui (la pipeline n'existe pas ici : 404 après admission)
    let losc = login(
        &e,
        serde_json::json!([grp("a", "losc".into(), &["backups.operate"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &losc, "sauvegardes-sync").await.0,
        StatusCode::FORBIDDEN
    );
    let tous = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["backups.operate"])]),
        5,
    );
    assert_eq!(
        post_task(&e, &tous, "sauvegardes-sync").await.0,
        StatusCode::NOT_FOUND
    );
    let tout_sauf_un = login(
        &e,
        serde_json::json!([
            grp("a", "losc".into(), &["backups.operate"]),
            grp("b", "rcl".into(), &["backups.operate"])
        ]),
        5,
    );
    assert_eq!(
        post_task(&e, &tout_sauf_un, "sauvegardes-sync").await.0,
        StatusCode::FORBIDDEN,
        "secret n'est pas couvert"
    );
}

#[tokio::test]
async fn executions_are_filtered_before_count_and_hidden_by_id() {
    let e = env();
    let admin = login(
        &e,
        serde_json::json!([grp("g", serde_json::Value::Null, &["admin.pipelines"])]),
        5,
    );
    let (st, run) = post_task(&e, &admin, "verification-coherence").await;
    assert_eq!(st, StatusCode::ACCEPTED);
    let id = run["id"].as_str().unwrap().to_string();

    // exécution globale : invisible pour un lecteur d'exécutions, même sur `tous`, y compris par identifiant et dans le total
    let tous = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["executions.read"])]),
        5,
    );
    let (st, list) = get(&e, "/api/tasks", Some(&tous)).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(list["total"], 0);
    assert_eq!(
        get(&e, &format!("/api/tasks/{id}"), Some(&tous)).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        get(&e, &format!("/api/tasks/{id}/result"), Some(&tous))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    // sans droit sur les exécutions : 403 (fonctionnalité), pas 404
    assert_eq!(
        get(&e, "/api/tasks", Some(&admin)).await.0,
        StatusCode::FORBIDDEN
    );

    // administrateur de pipelines + lecture des exécutions : voit les tâches globales
    let both = login(
        &e,
        serde_json::json!([
            grp("a", "losc".into(), &["executions.read"]),
            grp("g", serde_json::Value::Null, &["admin.pipelines"])
        ]),
        5,
    );
    let (_, list) = get(&e, "/api/tasks", Some(&both)).await;
    assert_eq!(list["total"], 1);
    assert_eq!(
        get(&e, &format!("/api/tasks/{id}"), Some(&both)).await.0,
        StatusCode::OK
    );
}

#[tokio::test]
async fn clusters_and_images_need_their_own_read_permission() {
    let e = env();
    let only_diagram = login(
        &e,
        serde_json::json!([grp("d", "losc".into(), &["diagram.read"])]),
        5,
    );
    for path in [
        "/api/clusters",
        "/api/clusters/keycloak",
        "/api/docker-images",
        "/api/depot",
        "/api/keycloak",
        "/api/keycloak/inventaire",
        "/api/keycloak/liens",
        "/api/keycloak/audit",
    ] {
        let (st, body) = get(&e, path, Some(&only_diagram)).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}");
        assert_eq!(body["code"], "droit_manquant", "{path}");
    }
}

// --- gestion des accès -------------------------------------------------------------------------------------------------

mod acces {
    use super::*;
    use deployer_application::access_admin::{AccessAdmin, AdminError, GroupAdmin, TracingAudit};
    use deployer_domain::access::delegation::{Change, ManagedGroup};
    use deployer_domain::access::Scope;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Fake {
        groups: Mutex<Vec<ManagedGroup>>,
        applied: Mutex<Vec<Change>>,
    }
    #[async_trait::async_trait]
    impl GroupAdmin for Fake {
        async fn list_groups(&self) -> Result<Vec<ManagedGroup>, AdminError> {
            Ok(self.groups.lock().unwrap().clone())
        }
        async fn apply(&self, c: &Change) -> Result<Option<String>, AdminError> {
            self.applied.lock().unwrap().push(c.clone());
            Ok(None)
        }
    }

    async fn send(
        e: &Env,
        method: &str,
        path: &str,
        sid: &str,
        body: Option<serde_json::Value>,
        header_ok: bool,
    ) -> (StatusCode, serde_json::Value) {
        let mut r = Request::builder()
            .method(method)
            .uri(path)
            .header(header::COOKIE, format!("deployer_session={sid}"));
        if header_ok {
            r = r.header("x-requested-with", "deployer");
        }
        let body = match body {
            Some(b) => {
                r = r.header(header::CONTENT_TYPE, "application/json");
                Body::from(b.to_string())
            }
            None => Body::empty(),
        };
        let resp = e.app.clone().oneshot(r.body(body).unwrap()).await.unwrap();
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(serde_json::Value::Null),
        )
    }

    fn manager(e: &Env) -> String {
        login(
            e,
            serde_json::json!([
                grp("g", serde_json::Value::Null, &["access.manage"]),
                grp("l", "losc".into(), &["backups.operate"])
            ]),
            5,
        )
    }

    fn with_fake() -> (Env, Arc<Fake>) {
        let fake = Arc::new(Fake::default());
        let e = env_with_admin(Some(Arc::new(AccessAdmin::new(
            fake.clone(),
            Arc::new(TracingAudit),
        ))));
        (e, fake)
    }

    #[tokio::test]
    async fn without_access_manage_or_service_nothing_is_reachable() {
        let (e, _) = with_fake();
        let reader = login(
            &e,
            serde_json::json!([grp("l", "losc".into(), &["backups.operate"])]),
            5,
        );
        let (st, body) = get(&e, "/api/acces/groupes", Some(&reader)).await;
        assert_eq!(
            (st, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("droit_manquant"))
        );
        let e2 = env();
        let m = manager(&e2);
        let (st, body) = get(&e2, "/api/acces/groupes", Some(&m)).await;
        assert_eq!(
            (st, body["code"].as_str()),
            (
                StatusCode::SERVICE_UNAVAILABLE,
                Some("gestion_acces_non_configuree")
            )
        );
    }

    #[tokio::test]
    async fn create_takes_the_exact_scope_and_composes_the_name_from_it() {
        let (e, fake) = with_fake();
        // qui détient `tous` peut créer un groupe `tous` ; qui ne détient que `losc` ne peut pas (testé plus bas)
        let all = login(
            &e,
            serde_json::json!([
                grp("g", serde_json::Value::Null, &["access.manage"]),
                grp("t", "tous".into(), &["backups.read", "backups.operate"])
            ]),
            5,
        );
        for (body, scope, name) in [
            (
                serde_json::json!({"perimetre": "tous", "profil": "lecteur"}),
                "tous",
                "Deployer | tous - Viewer",
            ),
            (
                serde_json::json!({"perimetre": "losc", "nom": "Sauvegardes", "permissions": ["backups.read"]}),
                "losc",
                "Deployer | losc - Sauvegardes",
            ),
        ] {
            let (st, b) = send(&e, "POST", "/api/acces/groupes", &all, Some(body), true).await;
            // le profil Lecteur couvre plus que `backups.*` : refusé par anti-escalade pour ce détenteur, jamais accepté à moitié
            if scope == "tous" {
                assert_eq!(st, StatusCode::FORBIDDEN, "{b}");
                continue;
            }
            assert_eq!(st, StatusCode::CREATED, "{b}");
            match fake.applied.lock().unwrap().last().unwrap() {
                Change::Create {
                    name: n, scope: sc, ..
                } => assert_eq!((n.as_str(), sc.as_str()), (name, scope)),
                other => panic!("{other:?}"),
            }
        }
        // `tous` avec des droits détenus : accepté, périmètre « tous » et nom composé avec lui
        let (st, b) = send(&e, "POST", "/api/acces/groupes", &all, Some(serde_json::json!({"perimetre": "tous", "nom": "Sauvegardes", "permissions": ["backups.read"]})), true).await;
        assert_eq!(st, StatusCode::CREATED, "{b}");
        match fake.applied.lock().unwrap().last().unwrap() {
            Change::Create { name, scope, .. } => assert_eq!(
                (name.as_str(), scope.as_str()),
                ("Deployer | tous - Sauvegardes", "tous")
            ),
            other => panic!("{other:?}"),
        }
        // sans périmètre : refusé, rien n'est écrit
        let n = fake.applied.lock().unwrap().len();
        let (st, _) = send(
            &e,
            "POST",
            "/api/acces/groupes",
            &all,
            Some(serde_json::json!({"nom": "X", "permissions": ["backups.read"]})),
            true,
        )
        .await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        assert_eq!(fake.applied.lock().unwrap().len(), n);
    }

    #[tokio::test]
    async fn create_is_checked_for_header_escalation_and_applied_within_rights() {
        let (e, fake) = with_fake();
        let m = manager(&e);
        let payload = |scope: &str, perms: serde_json::Value| serde_json::json!({"nom": "Sauvegardes", "perimetre": scope, "permissions": perms});
        // en-tête anti-CSRF
        let (st, _) = send(
            &e,
            "POST",
            "/api/acces/groupes",
            &m,
            Some(payload("losc", serde_json::json!(["backups.read"]))),
            false,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        // escalade : profil Opérateur (applications.operate…) non détenu ; autre périmètre ; `tous`
        for (scope, perms) in [
            ("losc", serde_json::json!(["applications.operate"])),
            ("rcl", serde_json::json!(["backups.read"])),
            ("tous", serde_json::json!(["backups.read"])),
        ] {
            let (st, body) = send(
                &e,
                "POST",
                "/api/acces/groupes",
                &m,
                Some(payload(scope, perms)),
                true,
            )
            .await;
            assert_eq!(
                (st, body["code"].as_str()),
                (StatusCode::FORBIDDEN, Some("escalade")),
                "{scope}"
            );
        }
        let (st, _) = send(
            &e,
            "POST",
            "/api/acces/groupes",
            &m,
            Some(serde_json::json!({"nom": "x", "perimetre": "losc", "profil": "operateur"})),
            true,
        )
        .await;
        assert!(st == StatusCode::UNPROCESSABLE_ENTITY || st == StatusCode::FORBIDDEN);
        assert!(fake.applied.lock().unwrap().is_empty());
        // dans ses droits
        let (st, _) = send(
            &e,
            "POST",
            "/api/acces/groupes",
            &m,
            Some(payload("losc", serde_json::json!(["backups.read"]))),
            true,
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        assert_eq!(fake.applied.lock().unwrap().len(), 1);
        match &fake.applied.lock().unwrap()[0] {
            Change::Create { name, .. } => assert_eq!(name, "Deployer | losc - Sauvegardes"),
            other => panic!("{other:?}"),
        }
        // droit global : jamais délégable ici
        let (st, body) = send(
            &e,
            "POST",
            "/api/acces/groupes",
            &m,
            Some(payload("losc", serde_json::json!(["admin.traefik"]))),
            true,
        )
        .await;
        assert_eq!(
            (st, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("droit_global"))
        );
    }

    fn fake_applied_is_empty(f: &Fake) -> bool {
        f.applied.lock().unwrap().is_empty()
    }

    #[tokio::test]
    async fn self_modification_and_unknown_names_are_refused() {
        let (e, fake) = with_fake();
        fake.groups.lock().unwrap().push(ManagedGroup {
            id: "g1".into(),
            name: "Deployer | losc - Lecteurs".into(),
            scope: Scope::parse("losc").unwrap(),
            permissions: [deployer_domain::access::Permission::BackupsRead].into(),
            members: ["u".to_string()].into(),
        });
        let m = manager(&e);
        // modifier ou supprimer un groupe dont on est membre (le sujet de la session de test est « u »)
        let (st, body) = send(
            &e,
            "PATCH",
            "/api/acces/groupes/g1",
            &m,
            Some(serde_json::json!({"permissions": ["backups.read"]})),
            true,
        )
        .await;
        assert_eq!(
            (st, body["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("auto_modification"))
        );
        let (st, _) = send(&e, "DELETE", "/api/acces/groupes/g1", &m, None, true).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        let (st, _) = send(
            &e,
            "PATCH",
            "/api/acces/groupes/inconnu",
            &m,
            Some(serde_json::json!({"permissions": ["backups.read"]})),
            true,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        // l'affectation de personnes se fait dans Keycloak : ni ajout, ni retrait, ni recherche d'utilisateurs
        for (verb, path) in [
            ("PUT", "/api/acces/groupes/g1/membres/u2"),
            ("DELETE", "/api/acces/groupes/g1/membres/u2"),
        ] {
            let (st, _) = send(&e, verb, path, &m, None, true).await;
            assert!(
                matches!(st, StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED),
                "{verb} {path} : {st}"
            );
        }
        assert!(fake_applied_is_empty(&fake));
        let (st, body) = get(&e, "/api/acces/groupes", Some(&m)).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(body["groupes"][0]["nom"], "Deployer | losc - Lecteurs");
        let (st, _) = get(&e, "/api/acces/utilisateurs?q=bo", Some(&m)).await;
        assert!(matches!(
            st,
            StatusCode::NOT_FOUND | StatusCode::METHOD_NOT_ALLOWED
        ));
        // aperçu des stacks d'un périmètre : stacks nommées seulement, `tous` = toutes, inconnu = vide
        let (st, body) = get(&e, "/api/acces/apercu?perimetre=tous", Some(&m)).await;
        assert_eq!(st, StatusCode::OK);
        assert!(!body["stacks"].as_array().unwrap().is_empty());
        let (st, body) = get(&e, "/api/acces/apercu?perimetre=n-existe-pas", Some(&m)).await;
        assert_eq!(
            (st, body["stacks"].as_array().map(|a| a.len())),
            (StatusCode::OK, Some(0))
        );
        let (st, _) = get(&e, "/api/acces/apercu?perimetre=a%20b", Some(&m)).await;
        assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
        // nom en double
        let (st, body) = send(&e, "POST", "/api/acces/groupes", &m, Some(serde_json::json!({"nom": "lecteurs", "perimetre": "losc", "permissions": ["backups.read"]})), true).await;
        assert_eq!(
            (st, body["code"].as_str()),
            (StatusCode::CONFLICT, Some("nom_deja_pris"))
        );
    }

    /// Couverture : aucune route déclarée ne répond un succès à une session sans aucun droit en modèle périmétré (hors routes publiques).
    #[tokio::test]
    async fn no_declared_route_succeeds_for_a_session_without_rights() {
        let e = env();
        let none = login(&e, serde_json::json!([]), 5);
        let mut checked = 0;
        for (method, path) in deployer_web::routes::ROUTES {
            if *path == "/healthz"
                || path.starts_with("/auth/")
                || path.starts_with("/api/me")
                || path.starts_with("/api/docs")
                || path.starts_with("/api/openapi")
            {
                continue;
            }
            let concrete = path
                .replace("{id}", "x")
                .replace("{nom}", "x")
                .replace("{realm}", "x")
                .replace("{client_id}", "x")
                .replace("{sujet}", "x")
                .replace("{*chemin}", "x");
            let (st, body) = send(
                &e,
                method,
                &concrete,
                &none,
                Some(serde_json::json!({})),
                true,
            )
            .await;
            assert!(!st.is_success(), "{method} {path} : {st} {body}");
            checked += 1;
        }
        assert!(checked > 30, "{checked} routes vérifiées");
    }

    #[tokio::test]
    async fn keycloak_writes_need_operate_or_admin_on_every_stack_and_step_up_stays_classified() {
        let e = env();
        let post = |sid: String, pipeline: &'static str| {
            let e = &e;
            async move {
                let (st, body) = send(
                    e,
                    "POST",
                    "/api/tasks",
                    &sid,
                    Some(serde_json::json!({"pipeline": pipeline, "params": {}})),
                    true,
                )
                .await;
                (st, body["code"].as_str().map(String::from))
            }
        };
        let operate_all = login(
            &e,
            serde_json::json!([grp("a", "tous".into(), &["keycloak.operate"])]),
            5,
        );
        let admin_all = login(
            &e,
            serde_json::json!([grp("a", "tous".into(), &["keycloak.admin"])]),
            5,
        );
        let operate_one = login(
            &e,
            serde_json::json!([grp("a", "losc".into(), &["keycloak.operate"])]),
            5,
        );
        let read_all = login(
            &e,
            serde_json::json!([grp("a", "tous".into(), &["keycloak.read"])]),
            5,
        );
        // opérateur sur tous : plan accepté au classement (la pipeline n'est pas montée ici : jamais 403) ; adoption exige `admin`
        assert_ne!(
            post(operate_all.clone(), "keycloak-plan").await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            post(operate_all.clone(), "keycloak-adoption").await.0,
            StatusCode::FORBIDDEN
        );
        assert_ne!(
            post(admin_all.clone(), "keycloak-adoption").await.0,
            StatusCode::FORBIDDEN
        );
        // un seul périmètre ou la seule lecture ne suffisent pas ; tâche inconnue : non classée
        assert_eq!(
            post(operate_one, "keycloak-plan").await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            post(read_all, "keycloak-plan").await.0,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            post(admin_all.clone(), "keycloak-inconnue").await,
            (StatusCode::FORBIDDEN, Some("non_classee".to_string()))
        );
        // clusters non montés : jamais admis, même pour un administrateur de tout
        assert!(!post(admin_all, "cluster-redemarrage").await.0.is_success());
    }
}

/// Couverture : toute route montée dans le code figure dans `ROUTES` (donc dans l'OpenAPI et dans le test « aucun succès sans droit »).
/// Une route ajoutée sans être déclarée fait échouer ce test.
#[test]
fn every_mounted_route_is_declared() {
    let declared: std::collections::BTreeSet<String> = deployer_web::routes::ROUTES
        .iter()
        .chain(deployer_web::gateway::ROUTES)
        .map(|(_, p)| p.to_string())
        .collect();
    // hors liste : documentation locale, route de fichiers (`{*chemin}` documentée comme `{chemin}`), écoute GitHub documentée à part
    let exceptions = ["/api/docs", "/api/openapi.json", "/api/icones/{*chemin}"];
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut missing = vec![];
    for entry in std::fs::read_dir(src).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().and_then(|e| e.to_str()) != Some("rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        let mut rest = text.as_str();
        while let Some(i) = rest.find(".route(") {
            rest = &rest[i + 7..];
            let arg = rest.trim_start();
            if let Some(a) = arg.strip_prefix('"') {
                let route = &a[..a.find('"').unwrap()];
                if route.starts_with("/api/")
                    && !declared.contains(route)
                    && !exceptions.contains(&route)
                {
                    missing.push(format!("{} : {route}", path.display()));
                }
            }
        }
    }
    assert!(
        missing.is_empty(),
        "routes montées non déclarées : {missing:?}"
    );
}

#[tokio::test]
async fn my_rights_diagnostic_lists_only_my_scope_and_the_missing_permission() {
    let e = env();
    let sid = login(
        &e,
        serde_json::json!([grp(
            "a",
            "losc".into(),
            &["diagram.read", "executions.read"]
        )]),
        30,
    );
    let (st, v) = get(&e, "/api/me/droits", Some(&sid)).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert_eq!(v["modele"], "perimetres");
    assert_eq!(v["aucun_droit"], false);
    assert!(v["expire_dans_s"].as_i64().unwrap() > 1700);
    let stacks: Vec<_> = v["stacks"]["stacks"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["stack"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(
        stacks,
        vec!["losc".to_string()],
        "aucune stack hors périmètre : {v}"
    );
    let section = |id: &str| {
        v["sections"]
            .as_array()
            .unwrap()
            .iter()
            .find(|s| s["id"] == id)
            .unwrap()
            .clone()
    };
    assert_eq!(section("diagramme")["visible"], true);
    assert_eq!(section("executions")["agir"], false);
    assert_eq!(section("traefik")["visible"], false);
    assert_eq!(section("traefik")["droit_manquant"], "admin.traefik");
    assert_eq!(section("keycloak")["droit_manquant"], "keycloak.read");
    let text = v.to_string();
    assert!(!text.contains("rcl") && !text.contains("refresh") && !text.contains("token"));
    // sans droit : message exploitable, session valide suffisante
    let none = login(&e, serde_json::json!([]), 30);
    let (st, v) = get(&e, "/api/me/droits", Some(&none)).await;
    assert_eq!(
        (st, v["aucun_droit"].clone()),
        (StatusCode::OK, serde_json::json!(true))
    );
    // sans session : 401
    assert_eq!(
        get(&e, "/api/me/droits", None).await.0,
        StatusCode::UNAUTHORIZED
    );
}

/// Les trois groupes par défaut, tels que le mapper Java les émet (`perimetre: "tous"`, `universel: true`, rôles triés) : le menu de
/// `/api/me` et le diagnostic doivent correspondre aux droits du profil, et chaque entrée visible doit ouvrir sa route côté serveur.
#[tokio::test]
async fn default_groups_as_emitted_by_the_mapper_give_the_expected_menu_and_routes() {
    use deployer_domain::access::defaults::default_groups;
    let e = env();
    for g in default_groups() {
        let mut roles: Vec<&str> = g.permissions.iter().map(|p| p.as_str()).collect();
        roles.sort();
        let claim = serde_json::json!([{"id": g.key, "groupe": g.name, "perimetre": "tous", "universel": true, "roles": roles}]);
        let sid = login(&e, claim, 30);
        let (st, me) = get(&e, "/api/me", Some(&sid)).await;
        assert_eq!(st, StatusCode::OK, "{}", g.key);
        let expected = deployer_domain::access::navigation::menu(&g.permissions);
        for (id, agir) in &expected {
            assert_eq!(
                me["menu"][*id]["agir"],
                serde_json::json!(agir),
                "{} : {id} : {me}",
                g.key
            );
        }
        let role = match g.key {
            "viewer" => "viewer",
            _ => "operator",
        };
        assert_eq!(me["role"], role, "{} : rôle d'affichage {me}", g.key);
        let got = me["menu"].as_object().unwrap().len();
        assert_eq!(got, expected.len(), "{} : {me}", g.key);
        assert!(me["acces"]["globaux"].as_array().is_some(), "{me}");
        // cohérence menu / serveur : entrée visible ⇒ la route de lecture répond autre chose que 403 ; entrée masquée ⇒ 403
        let routes = [
            ("pipelines", "/api/pipelines"),
            ("traefik", "/api/traefik"),
            ("confirmations", "/api/confirmations"),
            ("diagramme", "/api/diagram"),
            ("keycloak", "/api/keycloak"),
            ("clusters", "/api/clusters"),
            ("images-docker", "/api/docker-images"),
            ("executions", "/api/tasks"),
        ];
        for (id, path) in routes {
            let (st, _) = get(&e, path, Some(&sid)).await;
            let visible = !me["menu"][id].is_null();
            assert_eq!(
                st != StatusCode::FORBIDDEN,
                visible,
                "{} : {id} {path} → {st}",
                g.key
            );
        }
    }
}

/// Matrice d'admission des tâches : une lecture/collecte à portée filtrable (catégorie A) est admise dès un seul périmètre et refusée
/// sans le droit ; seules les opérations globales indivisibles (catégorie C) exigent tous les périmètres. Une tâche admise mais non
/// montée dans ce banc répond 404 `pipeline_inconnue` (jamais 403) : c'est ainsi qu'on lit « admise ».
#[tokio::test]
async fn task_admission_matrix_by_category() {
    let e = env();
    // (tâche, permission requise, catégorie A : admise avec un seul périmètre)
    let tasks = [
        ("applications-lecture", "applications.read", true),
        ("keycloak-lecture", "keycloak.read", true),
        ("sauvegardes-lecture", "backups.read", true),
        ("images-docker-analyse", "docker-images.operate", true),
        ("sauvegardes-sync", "backups.operate", false),
        ("keycloak-plan", "keycloak.operate", false),
        ("keycloak-adoption", "keycloak.admin", false),
        ("images-docker-scan", "docker-images.operate", false),
    ];
    for (pipeline, perm, one_scope_ok) in tasks {
        let admitted = |st: StatusCode, v: &serde_json::Value| {
            st != StatusCode::FORBIDDEN && v["code"] != "non_classee"
        };
        // un seul périmètre avec la bonne permission
        let one = login(
            &e,
            serde_json::json!([grp("a", "losc".into(), &[perm])]),
            30,
        );
        let (st, v) = acces_post_task(&e, &one, pipeline).await;
        assert_eq!(
            admitted(st, &v),
            one_scope_ok,
            "{pipeline} avec losc seul : {st} {v}"
        );
        if !one_scope_ok {
            assert!(
                [
                    "perimetre_non_couvert",
                    "droit_manquant",
                    "impact_indetermine"
                ]
                .contains(&v["code"].as_str().unwrap_or("")),
                "{pipeline} : refus explicite {v}"
            );
        }
        // tous les périmètres avec la bonne permission : jamais refusée pour droits
        let all = login(
            &e,
            serde_json::json!([grp("a", "tous".into(), &[perm])]),
            30,
        );
        let (st, v) = acces_post_task(&e, &all, pipeline).await;
        assert!(
            admitted(st, &v) || v["code"] == "impact_indetermine",
            "{pipeline} avec tous : {st} {v}"
        );
        // lecture seule d'un autre domaine : droit manquant nommé
        let other = login(
            &e,
            serde_json::json!([grp("a", "losc".into(), &["diagram.read"])]),
            30,
        );
        let (st, v) = acces_post_task(&e, &other, pipeline).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{pipeline} sans le droit : {v}");
        assert_eq!(v["code"], "droit_manquant", "{pipeline} : {v}");
        assert!(
            v["message"].as_str().unwrap().contains(perm)
                || pipeline.starts_with("images-docker-analyse"),
            "{pipeline} : {v}"
        );
        // aucun droit
        let none = login(&e, serde_json::json!([]), 30);
        let (st, _) = acces_post_task(&e, &none, pipeline).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{pipeline} sans aucun droit");
    }
}

#[tokio::test]
async fn unresolved_objects_are_for_access_managers_only() {
    let e = env();
    let reader = login(
        &e,
        serde_json::json!([grp("a", "tous".into(), &["diagram.read"])]),
        30,
    );
    assert_eq!(
        get(&e, "/api/acces/non-resolus", Some(&reader)).await.0,
        StatusCode::FORBIDDEN
    );
    let admin = login(
        &e,
        serde_json::json!([grp("g", serde_json::Value::Null, &["access.manage"])]),
        30,
    );
    let (st, v) = get(&e, "/api/acces/non-resolus", Some(&admin)).await;
    assert_eq!(st, StatusCode::OK, "{v}");
    assert!(v["objets"].is_array());
}

#[tokio::test]
async fn keycloak_read_on_one_scope_shows_the_keycloak_page_read_only() {
    let e = env();
    let sid = login(
        &e,
        serde_json::json!([grp("a", "losc".into(), &["keycloak.read"])]),
        5,
    );
    let (_, me) = get(&e, "/api/me", Some(&sid)).await;
    assert_eq!(me["menu"], serde_json::json!({"keycloak": {"agir": false}}));
}

#[tokio::test]
async fn profile_badge_level_reflects_the_real_level() {
    let e = env();
    let cases: [(serde_json::Value, &str); 5] = [
        (serde_json::json!([grp_all("viewer")]), "lecteur"),
        (serde_json::json!([grp_all("operator")]), "operateur"),
        (
            serde_json::json!([grp_all("administrator")]),
            "administrateur",
        ),
        (
            serde_json::json!([grp(
                "a",
                "losc".into(),
                &["backups.read", "backups.operate"]
            )]),
            "personnalise",
        ),
        (serde_json::json!([]), "aucun"),
    ];
    for (claim, attendu) in cases {
        let sid = login(&e, claim, 5);
        let (_, me) = get(&e, "/api/me", Some(&sid)).await;
        assert_eq!(me["affichage"]["niveau"], attendu, "{me}");
    }
}

fn grp_all(key: &str) -> serde_json::Value {
    let g = deployer_domain::access::defaults::default_groups()
        .into_iter()
        .find(|g| g.key == key)
        .unwrap();
    let roles: Vec<&str> = g.permissions.iter().map(|p| p.as_str()).collect();
    serde_json::json!({"id": key, "groupe": key, "perimetre": "tous", "universel": true, "roles": roles})
}

/// L'administrateur « tout le catalogue » (groupe universel tel que le mapper l'émet) n'est refusé pour droits sur aucune tâche : une tâche
/// non montée dans ce banc répond 404, jamais 403.
#[tokio::test]
async fn administrator_is_never_refused_for_rights_on_any_task() {
    let e = env();
    let sid = login(&e, serde_json::json!([grp_all("administrator")]), 30);
    for pipeline in [
        "applications-lecture",
        "sauvegardes-lecture",
        "sauvegardes-sync",
        "keycloak-lecture",
        "keycloak-plan",
        "keycloak-application",
        "keycloak-adoption",
        "images-docker-analyse",
        "images-docker-scan",
        "cluster-lecture",
        "cluster-redemarrage",
        "verification-coherence",
        "traefik-synchronisation",
    ] {
        let (st, v) = acces_post_task(&e, &sid, pipeline).await;
        assert_ne!(
            st,
            StatusCode::FORBIDDEN,
            "{pipeline} refusé pour droits à l'administrateur : {v}"
        );
    }
}
