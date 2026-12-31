//! Adaptateurs HTTP du redémarrage de clusters contre un faux serveur local : chemins, méthodes, formes de réponse de Coolify (telles que
//! documentées ; à confirmer sur 4.7.13), sondes sans redirection ni écriture, jamais de jeton dans les sorties.

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect};
use axum::routing::{any, get};
use axum::{Json, Router};
use deployer_adapters::{HttpControles, HttpCoolifyCluster, HttpCoolifyDeployer};
use deployer_application::cluster::{Controles, CoolifyCluster, Liaison};
use deployer_application::deploy::CoolifyError;
use deployer_domain::cluster::{Controle, EtatControle, JsonAttendu};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;

const JETON: &str = "SENTINELLE-jeton-coolify";
const CORPS_ERREUR: &str = "SENTINELLE-corps-d-erreur-interne";

#[derive(Default, Clone)]
struct Etat {
    appels: Arc<Mutex<Vec<String>>>,
    restart_en_get_seulement: Arc<Mutex<bool>>,
}

fn note(e: &Etat, m: &axum::http::Method, p: &str) {
    e.appels.lock().unwrap().push(format!("{m} {p}"));
}

/// `POST|GET /api/v1/deploy?uuid=&force=` : « redémarrer » = redéployer (jamais l'endpoint restart).
async fn deploy(
    State(e): State<Etat>,
    m: axum::http::Method,
    h: HeaderMap,
    axum::extract::Query(q): axum::extract::Query<BTreeMap<String, String>>,
) -> axum::response::Response {
    let uuid = q.get("uuid").cloned().unwrap_or_default();
    note(
        &e,
        &m,
        &format!(
            "/api/v1/deploy?uuid={uuid}&force={}",
            q.get("force").cloned().unwrap_or_default()
        ),
    );
    if h.get("authorization").and_then(|v| v.to_str().ok()) != Some(&format!("Bearer {JETON}")) {
        return StatusCode::UNAUTHORIZED.into_response();
    }
    if uuid == "interdit" {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message": CORPS_ERREUR})),
        )
            .into_response();
    }
    if uuid == "sans-deploiement" {
        return Json(json!({"deployments": []})).into_response();
    }
    if *e.restart_en_get_seulement.lock().unwrap() && m != axum::http::Method::GET {
        return StatusCode::METHOD_NOT_ALLOWED.into_response();
    }
    Json(json!({"deployments": [{"message": "Deployment request queued.", "resource_uuid": uuid, "deployment_uuid": "dep-1"}]}))
        .into_response()
}

async fn ressource(
    State(e): State<Etat>,
    m: axum::http::Method,
    Path((dir, uuid)): Path<(String, String)>,
) -> axum::response::Response {
    note(&e, &m, &format!("/api/v1/{dir}/{uuid}"));
    let base = json!({"uuid": uuid, "status": "running:healthy", "git_commit_sha": "a1b2c3d", "secret": CORPS_ERREUR});
    let avec = |k: &str, v: Value| {
        let mut b = base.clone();
        b[k] = v;
        Json(b).into_response()
    };
    match uuid.as_str() {
        "sans-statut" => Json(json!({"uuid": uuid})).into_response(),
        "auto-vrai" => avec("is_auto_deploy_enabled", json!(true)),
        "auto-nul" => avec("is_auto_deploy_enabled", Value::Null),
        "auto-texte" => avec("is_auto_deploy_enabled", json!("oui")),
        "auto-entier" => avec("is_auto_deploy_enabled", json!(1)),
        "auto-settings" => avec("settings", json!({"is_auto_deploy_enabled": true})),
        "auto-absent" => Json(base).into_response(),
        "refuse" => (
            StatusCode::FORBIDDEN,
            Json(json!({"message": CORPS_ERREUR})),
        )
            .into_response(),
        "inconnue" => (
            StatusCode::NOT_FOUND,
            Json(json!({"message": "Not found."})),
        )
            .into_response(),
        _ => avec("is_auto_deploy_enabled", json!(false)),
    }
}

async fn deployments(State(e): State<Etat>, m: axum::http::Method) -> Json<Value> {
    note(&e, &m, "/api/v1/deployments");
    Json(json!([
        {"application_uuid": "res-1", "status": "in_progress"},
        {"application_uuid": "res-1", "status": "finished"},
        {"application_uuid": "res-2", "status": "queued"},
        {"resource_uuid": "res-1", "status": "queued"}
    ]))
}

async fn demarrer_coolify() -> (HttpCoolifyCluster, Etat) {
    let etat = Etat::default();
    let app = Router::new()
        .route("/api/v1/deploy", any(deploy))
        .route("/api/v1/deployments", get(deployments))
        .route("/api/v1/{dir}/{uuid}", get(ressource))
        .with_state(etat.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let c = Arc::new(HttpCoolifyDeployer::new(
        &url,
        JETON,
        "/api/v1/applications/{uuid}/envs",
    ));
    (
        HttpCoolifyCluster::new(BTreeMap::from([
            ("infra".to_string(), c.clone()),
            ("PROJECT".to_string(), c),
        ])),
        etat,
    )
}

#[tokio::test]
async fn equipe_projet_utilise_la_configuration_project_et_statut_absent_est_illisible() {
    let (c, e) = demarrer_coolify().await;
    let mut liaison = l("res-1", "application");
    liaison.equipe = "projet".into();
    assert_eq!(
        c.statut_ressource(&liaison).await.unwrap().statut,
        "running:healthy"
    );
    liaison.uuid = "sans-statut".into();
    let err = c.statut_ressource(&liaison).await.unwrap_err();
    assert!(err.to_string().contains("status absent ou invalide"));
    assert!(e
        .appels
        .lock()
        .unwrap()
        .contains(&"GET /api/v1/applications/res-1".to_string()));
}

fn l(uuid: &str, kind: &str) -> Liaison {
    Liaison {
        equipe: "infra".into(),
        uuid: uuid.into(),
        kind: kind.into(),
    }
}

#[tokio::test]
async fn coolify_redemarre_lit_et_compte_les_deploiements() {
    let (c, e) = demarrer_coolify().await;
    assert_eq!(
        c.redemarrer(&l("res-1", "application"))
            .await
            .unwrap()
            .as_deref(),
        Some("dep-1")
    );
    let s = c
        .statut_ressource(&l("res-1", "application"))
        .await
        .unwrap();
    assert_eq!(s.statut, "running:healthy");
    assert_eq!(s.commit.as_deref(), Some("a1b2c3d"));
    assert_eq!(s.deploiement_auto, Some(false));
    assert_eq!(
        c.deploiements_en_cours(&l("res-1", "application"))
            .await
            .unwrap(),
        2
    );
    // Un service passe par /services, une base par /databases.
    c.statut_ressource(&l("svc-1", "service")).await.unwrap();
    c.redemarrer(&l("db-1", "database")).await.unwrap();
    let a = e.appels.lock().unwrap().clone();
    assert!(
        a.contains(&"POST /api/v1/deploy?uuid=res-1&force=true".to_string()),
        "{a:?}"
    );
    assert!(a.contains(&"GET /api/v1/services/svc-1".to_string()));
    assert!(a.contains(&"POST /api/v1/deploy?uuid=db-1&force=true".to_string()));
    // Un vrai redéploiement (force) : jamais l'endpoint restart, jamais de DELETE ni de variables.
    assert!(
        a.iter()
            .all(|x| x.contains("/api/v1/deploy?") || x.starts_with("GET ")),
        "{a:?}"
    );
}

#[tokio::test]
async fn coolify_repli_sur_get_si_post_refuse() {
    let (c, e) = demarrer_coolify().await;
    *e.restart_en_get_seulement.lock().unwrap() = true;
    assert!(c.redemarrer(&l("res-1", "application")).await.is_ok());
    let a = e.appels.lock().unwrap().clone();
    assert_eq!(
        a,
        [
            "POST /api/v1/deploy?uuid=res-1&force=true",
            "GET /api/v1/deploy?uuid=res-1&force=true"
        ]
    );
}

#[tokio::test]
async fn coolify_erreurs_sans_fuite_de_jeton_ni_de_corps() {
    let (c, _e) = demarrer_coolify().await;
    let err = c
        .redemarrer(&l("interdit", "application"))
        .await
        .unwrap_err();
    let (long, court) = (err.to_string(), err.summary());
    assert!(court.contains("403"), "{court}");
    for t in [&long, &court, &format!("{err:?}")] {
        assert!(!t.contains(JETON), "{t}");
    }
    // Le résumé n'emporte jamais le corps de la réponse.
    assert!(!court.contains(CORPS_ERREUR));
    // Coolify ne crée aucun déploiement : l'opération échoue (jamais un faux succès).
    assert!(c
        .redemarrer(&l("sans-deploiement", "application"))
        .await
        .is_err());
    // Type inconnu et équipe absente : refus clairs, sans appel.
    assert!(c.redemarrer(&l("x", "server")).await.is_err());
    let inconnue = Liaison {
        equipe: "autre".into(),
        uuid: "x".into(),
        kind: "application".into(),
    };
    assert!(c
        .statut_ressource(&inconnue)
        .await
        .unwrap_err()
        .to_string()
        .contains("COOLIFY_autre_URL"));
}

// ---- sondes ----

async fn sonde(State(e): State<Etat>, m: axum::http::Method) -> impl IntoResponse {
    note(&e, &m, "/sonde");
    (
        StatusCode::OK,
        Json(json!({"statut": "UP", "systemInfo": {"version": "26.8.4"}})),
    )
}
async fn redirige() -> Redirect {
    Redirect::temporary("http://100.64.0.1/")
}
async fn lent() -> &'static str {
    tokio::time::sleep(Duration::from_secs(3)).await;
    "ok"
}
async fn metriques() -> &'static str {
    "# TYPE vendor_cluster_size gauge\nvendor_cluster_size{cluster=\"ispn\"} 2\n"
}
async fn indisponible() -> StatusCode {
    StatusCode::SERVICE_UNAVAILABLE
}

async fn demarrer_sondes() -> (String, Etat) {
    let etat = Etat::default();
    let app = Router::new()
        .route("/sonde", any(sonde))
        .route("/redirige", get(redirige))
        .route("/lent", get(lent))
        .route("/metrics", get(metriques))
        .route("/ko", get(indisponible))
        .route("/admin/serverinfo", get(sonde))
        .with_state(etat.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, etat)
}

fn http(url: String, statut: u16, json: Option<JsonAttendu>) -> Controle {
    Controle::Http { url, statut, json }
}

#[tokio::test]
async fn sondes_http_get_seul_statut_json_et_pas_de_redirection() {
    let (url, e) = demarrer_sondes().await;
    let s = HttpControles::avec_delai(vec!["127.0.0.1".into()], Duration::from_millis(500));
    assert_eq!(
        s.evaluer(&http(format!("{url}/sonde"), 200, None), 2).await,
        EtatControle::Ok
    );
    let ok = JsonAttendu {
        chemin: "statut".into(),
        valeur: "UP".into(),
    };
    assert_eq!(
        s.evaluer(&http(format!("{url}/sonde"), 200, Some(ok)), 2)
            .await,
        EtatControle::Ok
    );
    let ko = JsonAttendu {
        chemin: "statut".into(),
        valeur: "DOWN".into(),
    };
    assert!(
        matches!(s.evaluer(&http(format!("{url}/sonde"), 200, Some(ko)), 2).await, EtatControle::Ko(c) if c.contains("UP"))
    );
    assert!(matches!(
        s.evaluer(&http(format!("{url}/sonde"), 204, None), 2).await,
        EtatControle::Ko(_)
    ));
    assert!(
        matches!(s.evaluer(&http(format!("{url}/ko"), 200, None), 2).await, EtatControle::Ko(c) if c.contains("503"))
    );
    // Redirection non suivie : 307 ≠ 200.
    assert!(
        matches!(s.evaluer(&http(format!("{url}/redirige"), 200, None), 2).await, EtatControle::Ko(c) if c.contains("307"))
    );
    // Délai dépassé et connexion refusée : « inconnu » (le deployer ne peut pas joindre), pas « malade ».
    assert!(matches!(
        s.evaluer(&http(format!("{url}/lent"), 200, None), 2).await,
        EtatControle::Inconnu(_)
    ));
    assert!(matches!(
        s.evaluer(&http("http://127.0.0.1:1/".into(), 200, None), 2)
            .await,
        EtatControle::Inconnu(_)
    ));
    // Jamais autre chose que GET.
    assert!(e
        .appels
        .lock()
        .unwrap()
        .iter()
        .all(|x| x.starts_with("GET ")));
}

#[tokio::test]
async fn sondes_hotes_bornes_et_metriques() {
    let (url, _e) = demarrer_sondes().await;
    // Hôte hors tailnet et non déclaré : refusé sans appel (SSRF).
    let strict = HttpControles::new(vec![]);
    assert!(
        matches!(strict.evaluer(&http(format!("{url}/sonde"), 200, None), 2).await, EtatControle::Ko(c) if c.contains("hors du tailnet"))
    );
    assert!(strict
        .version_en_marche("127.0.0.1", "/admin/serverinfo")
        .await
        .is_none());
    let s = HttpControles::new(vec!["127.0.0.1".into()]);
    let m = |valeur: &str| Controle::Metrique {
        url: format!("{url}/metrics"),
        nom: "vendor_cluster_size".into(),
        valeur: valeur.into(),
    };
    assert_eq!(s.evaluer(&m("taille_groupe"), 2).await, EtatControle::Ok);
    assert!(
        matches!(s.evaluer(&m("taille_groupe"), 3).await, EtatControle::Ko(c) if c.contains("au moins 3 attendu"))
    );
    // Un nœud de plus que prévu (nœud temporaire) ne fait pas échouer le contrôle.
    assert_eq!(s.evaluer(&m("taille_groupe"), 1).await, EtatControle::Ok);
    assert_eq!(s.evaluer(&m("2"), 9).await, EtatControle::Ok);
    let absente = Controle::Metrique {
        url: format!("{url}/metrics"),
        nom: "autre".into(),
        valeur: "1".into(),
    };
    assert!(matches!(s.evaluer(&absente, 1).await, EtatControle::Ko(c) if c.contains("absente")));
}

#[tokio::test]
async fn automatic_deploy_valeur_cause_d_absence_et_erreurs_http() {
    let (c, _e) = demarrer_coolify().await;
    let lire = |u: &'static str| {
        let c = &c;
        async move { c.statut_ressource(&l(u, "application")).await }
    };
    // Champ présent : vrai, faux (par défaut), entier 0/1, ou sous `settings`.
    let s = lire("auto-vrai").await.unwrap();
    assert_eq!(
        (s.deploiement_auto, s.deploiement_auto_cause),
        (Some(true), None)
    );
    assert_eq!(lire("res-1").await.unwrap().deploiement_auto, Some(false));
    assert_eq!(
        lire("auto-entier").await.unwrap().deploiement_auto,
        Some(true)
    );
    assert_eq!(
        lire("auto-settings").await.unwrap().deploiement_auto,
        Some(true)
    );
    // Champ absent, nul ou inattendu : inconnu, avec la route et le champ dans la cause (jamais le corps de la réponse).
    for (u, attendu) in [
        (
            "auto-absent",
            "absent de la réponse de GET /api/v1/applications/auto-absent",
        ),
        ("auto-nul", "nul"),
        ("auto-texte", "type inattendu"),
    ] {
        let s = lire(u).await.unwrap();
        assert_eq!(s.deploiement_auto, None, "{u}");
        let cause = s.deploiement_auto_cause.unwrap();
        assert!(
            cause.contains("is_auto_deploy_enabled") && cause.contains(attendu),
            "{u} : {cause}"
        );
        assert!(!cause.contains(CORPS_ERREUR));
    }
    // 403 et 404 : erreurs HTTP distinctes, sans le corps.
    for (u, code) in [("refuse", 403), ("inconnue", 404)] {
        let e = lire(u).await.unwrap_err();
        assert!(
            matches!(e, CoolifyError::Http { code: c2, .. } if c2 == code),
            "{u} : {e:?}"
        );
        assert!(e.summary().contains(&code.to_string()) && !e.summary().contains(CORPS_ERREUR));
    }
}
