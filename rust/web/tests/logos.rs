//! Page Diagnostic : logos des clients Keycloak publiés sur S3 (droits d'accès, fonctionnalité désactivée, passage forcé).

use async_trait::async_trait;
use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use deployer_adapters::{FsInfraRepo, MemRunStore};
use deployer_application::logos::{
    BucketLogos, CibleLogo, ConvertisseurLogo, LogosService, PngLogo, ReglageLogos, SourceLogo,
    SourceLogos,
};
use deployer_application::{
    ConsistencyPipeline, CoolifyReader, PipelineRegistry, QueryService, RunService, SystemClock,
};
use deployer_domain::{CoolifyInventory, Identity, Policy, Role};
use deployer_web::auth::Session;
use deployer_web::{router, AppState, AuthMode, Sessions};
use http_body_util::BodyExt;
use std::sync::{Arc, Mutex};
use tower::ServiceExt;

struct NoCoolify;
#[async_trait]
impl CoolifyReader for NoCoolify {
    async fn inventory(&self, _: &[String]) -> CoolifyInventory {
        CoolifyInventory::default()
    }
}

struct Une;
#[async_trait]
impl SourceLogos for Une {
    async fn cibles(&self) -> Result<Vec<CibleLogo>, String> {
        Ok(vec![CibleLogo {
            realm: "Silvain.Eu".into(),
            client_id: "deployer".into(),
            declare: None,
            stack: None,
            observe: false,
        }])
    }
    async fn resoudre(&self, c: &[CibleLogo]) -> Vec<Result<Option<SourceLogo>, String>> {
        c.iter()
            .map(|_| {
                Ok(Some(SourceLogo {
                    octets: b"SRC".to_vec(),
                    source: "stack:x".into(),
                }))
            })
            .collect()
    }
    async fn classement(&self) -> Result<deployer_application::logos::Classement, String> {
        Ok(Default::default())
    }
}
struct Conv;
impl ConvertisseurLogo for Conv {
    fn convertir(&self, _: &[u8]) -> Result<PngLogo, String> {
        Ok(PngLogo {
            octets: b"\x89PNG-test".to_vec(),
            largeur: 256,
            hauteur: 256,
        })
    }
}
#[derive(Default)]
struct Seau(Mutex<Vec<String>>);
#[async_trait]
impl BucketLogos for Seau {
    async fn deposer(&self, cle: &str, _: &[u8]) -> Result<(), String> {
        self.0.lock().unwrap().push(cle.into());
        Ok(())
    }
    async fn supprimer(&self, _: &str) -> Result<(), String> {
        Ok(())
    }
}

struct Env {
    app: axum::Router,
    operateur: String,
    lecteur: String,
    _d: tempfile::TempDir,
}

fn env(actif: bool) -> (Env, Arc<Seau>) {
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("src")).unwrap();
    let repo = Arc::new(FsInfraRepo::new(d.path()));
    let sessions = Sessions::default();
    let who = |g: &str| Identity {
        subject: g.into(),
        name: g.into(),
        email: None,
        picture: None,
        groups: vec![g.into()],
    };
    let operateur = sessions.create(Session {
        identity: who("op"),
        role: Some(Role::Operator),
    });
    let lecteur = sessions.create(Session {
        identity: who("v"),
        role: Some(Role::Viewer),
    });
    let db = deployer_adapters::SqliteDb::open(d.path().join("d.db")).unwrap();
    let store = Arc::new(deployer_adapters::sqlite::SqliteLogos::new(db));
    let seau = Arc::new(Seau::default());
    let logos = if actif {
        LogosService::actif(
            ReglageLogos {
                bucket: "keycloak-icon".into(),
                region: "garage".into(),
                hote: "s3.exemple.eu".into(),
                style_chemin: true,
                intervalle_secondes: Some(3600),
            },
            Arc::new(Une),
            Arc::new(Conv),
            seau.clone(),
            store,
            Arc::new(SystemClock),
        )
    } else {
        LogosService::desactive(
            vec!["DEPLOYER_LOGOS_S3_ENDPOINT".into()],
            store,
            Arc::new(SystemClock),
        )
    };
    let runs = RunService::new(
        PipelineRegistry::default().with(Arc::new(ConsistencyPipeline {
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
        queries: QueryService::new(repo, runs.clone()),
        runs,
        auth: AuthMode::Dev(who("dev")),
        policy: Policy::default(),
        sessions,
        secure_cookies: false,
        version: "test".into(),
        web_dist: "/nonexistent".into(),
        operations: deployer_web::routes::OperationViews {
            logos: Some(Arc::new(logos)),
            ..Default::default()
        },
    };
    (
        Env {
            app: router(state),
            operateur,
            lecteur,
            _d: d,
        },
        seau,
    )
}

async fn appel(
    e: &Env,
    methode: &str,
    uri: &str,
    cookie: Option<&str>,
) -> (StatusCode, Option<String>, Vec<u8>) {
    let mut b = Request::builder()
        .method(methode)
        .uri(uri)
        .header("x-requested-with", "deployer");
    if let Some(c) = cookie {
        b = b.header(header::COOKIE, format!("deployer_session={c}"));
    }
    let r = e
        .app
        .clone()
        .oneshot(b.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let st = r.status();
    let ct = r
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .map(String::from);
    (
        st,
        ct,
        r.into_body().collect().await.unwrap().to_bytes().to_vec(),
    )
}

fn json(o: &[u8]) -> serde_json::Value {
    serde_json::from_slice(o).unwrap_or(serde_json::Value::Null)
}

const ROUTES: &[(&str, &str)] = &[
    ("GET", "/api/diagnostic/logos"),
    (
        "GET",
        "/api/diagnostic/logos/apercu?realm=Silvain.Eu&client_id=deployer",
    ),
    ("POST", "/api/diagnostic/logos/rafraichir"),
];

#[tokio::test]
async fn reserve_aux_administrateurs_cote_api() {
    let (e, _) = env(true);
    for (m, u) in ROUTES {
        let (st, _, _) = appel(&e, m, u, None).await;
        assert_eq!(st, StatusCode::UNAUTHORIZED, "{m} {u} sans session");
        let (st, _, corps) = appel(&e, m, u, Some(&e.lecteur)).await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{m} {u} lecteur : {}",
            String::from_utf8_lossy(&corps)
        );
    }
    let (st, _, _) = appel(&e, "GET", ROUTES[0].1, Some(&e.operateur)).await;
    assert_eq!(st, StatusCode::OK);
}

#[tokio::test]
async fn desactivee_dit_pourquoi_et_refuse_le_rafraichissement() {
    let (e, seau) = env(false);
    let (st, _, corps) = appel(&e, "GET", "/api/diagnostic/logos", Some(&e.operateur)).await;
    let v = json(&corps);
    assert_eq!(st, StatusCode::OK);
    assert_eq!(v["etat"]["actif"], false);
    assert_eq!(v["etat"]["manquantes"][0], "DEPLOYER_LOGOS_S3_ENDPOINT");
    assert_eq!(v["clients"].as_array().unwrap().len(), 0);
    let (st, _, corps) = appel(
        &e,
        "POST",
        "/api/diagnostic/logos/rafraichir",
        Some(&e.operateur),
    )
    .await;
    assert_eq!(
        (st, json(&corps)["code"].as_str().map(String::from)),
        (StatusCode::CONFLICT, Some("logos_desactives".into()))
    );
    assert!(seau.0.lock().unwrap().is_empty(), "aucun envoi");
    let (st, _, _) = appel(&e, "GET", ROUTES[1].1, Some(&e.operateur)).await;
    assert_eq!(st, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn rafraichissement_force_puis_liste_et_apercu() {
    let (e, seau) = env(true);
    let (st, _, corps) = appel(
        &e,
        "POST",
        "/api/diagnostic/logos/rafraichir",
        Some(&e.operateur),
    )
    .await;
    assert_eq!(
        (st, json(&corps)["demarre"].as_bool()),
        (StatusCode::ACCEPTED, Some(true))
    );
    let mut v = serde_json::Value::Null;
    for _ in 0..100 {
        let (_, _, corps) = appel(&e, "GET", "/api/diagnostic/logos", Some(&e.operateur)).await;
        v = json(&corps);
        if v["clients"].as_array().is_some_and(|c| !c.is_empty()) {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_millis(20)).await;
    }
    let c = &v["clients"][0];
    assert_eq!(
        (
            c["realm"].as_str(),
            c["client_id"].as_str(),
            c["etat"].as_str()
        ),
        (Some("Silvain.Eu"), Some("deployer"), Some("a_jour"))
    );
    assert_eq!(c["cle"], "Silvain.Eu/deployer.png");
    assert_eq!(c["source"], "stack:x");
    assert_eq!(
        (c["largeur"].as_u64(), c["apercu"].as_bool()),
        (Some(256), Some(true))
    );
    assert_eq!(v["etat"]["actif"], true);
    assert_eq!(v["etat"]["reglage"]["bucket"], "keycloak-icon");
    assert!(
        !v.to_string().contains("secret"),
        "aucun secret dans la réponse"
    );
    assert_eq!(
        seau.0.lock().unwrap().as_slice(),
        ["Silvain.Eu/deployer.png"]
    );
    let (st, ct, corps) = appel(&e, "GET", ROUTES[1].1, Some(&e.operateur)).await;
    assert_eq!((st, ct.as_deref()), (StatusCode::OK, Some("image/png")));
    assert_eq!(corps, b"\x89PNG-test");
}
