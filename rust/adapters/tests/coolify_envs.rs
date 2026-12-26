//! Écriture des variables Coolify contre un faux serveur local (aucun vrai Coolify) : résolution par .coolify.yaml, POST puis PATCH,
//! état ok/divergent/absent, jeton jamais dans une erreur.

use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use deployer_adapters::{CoolifyEnvs, FsInfraRepo};
use deployer_application::keycloak::{CoolifyVariables, EtatVariable};
use deployer_domain::keycloak::Secret;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const TOKEN: &str = "SENTINELLE-jeton-coolify";

#[derive(Default, Clone)]
struct Etat {
    vars: Arc<Mutex<Vec<Value>>>,
    appels: Arc<Mutex<Vec<String>>>,
}

fn autorise(h: &HeaderMap) -> bool {
    h.get("authorization").and_then(|v| v.to_str().ok()) == Some(&format!("Bearer {TOKEN}"))
}

async fn lister(State(e): State<Etat>, h: HeaderMap) -> Result<Json<Value>, StatusCode> {
    if !autorise(&h) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(Json(Value::Array(e.vars.lock().unwrap().clone())))
}
async fn creer(State(e): State<Etat>, h: HeaderMap, Json(c): Json<Value>) -> StatusCode {
    if !autorise(&h) {
        return StatusCode::UNAUTHORIZED;
    }
    e.appels.lock().unwrap().push("POST".into());
    e.vars.lock().unwrap().push(c);
    StatusCode::CREATED
}
async fn maj(State(e): State<Etat>, Json(c): Json<Value>) -> StatusCode {
    e.appels.lock().unwrap().push("PATCH".into());
    for v in e.vars.lock().unwrap().iter_mut() {
        if v["key"] == c["key"] {
            *v = c.clone();
        }
    }
    StatusCode::OK
}

async fn monter(token: &str) -> (CoolifyEnvs, Etat, tempfile::TempDir) {
    let etat = Etat::default();
    let app = Router::new()
        .route(
            "/api/v1/applications/{uuid}/envs",
            get(lister).post(creer).patch(maj),
        )
        .route(
            "/api/v1/services/{uuid}/envs",
            get(lister).post(creer).patch(maj),
        )
        .with_state(etat.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let d = tempfile::tempdir().unwrap();
    let dir = d.path().join("src/data2/dozzle");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join(".coolify.yaml"), "version: 1\nserveur: data2\ncoolify: infra\nprojet: { nom: Dozzle, uuid: p1 }\nenvironnement: { nom: main, uuid: e1 }\nressources:\n  .: { uuid: app1, type: application, nom: dozzle }\n").unwrap();
    let env: HashMap<String, String> = HashMap::from([
        ("COOLIFY_INFRA_URL".into(), url),
        ("COOLIFY_INFRA_TOKEN".into(), token.into()),
    ]);
    let c = CoolifyEnvs::new(
        Arc::new(FsInfraRepo::new(d.path())),
        Arc::new(move |k| env.get(k).cloned()),
        "/api/v1/applications/{uuid}/envs",
    );
    (c, etat, d)
}

async fn et(c: &CoolifyEnvs, var: &str, voulu: Option<&Secret>) -> (EtatVariable, String) {
    let k = c.etat("data2/dozzle", var, voulu).await.unwrap();
    (k.etat, k.motif)
}

#[tokio::test]
async fn ecrit_puis_met_a_jour_et_donne_l_etat() {
    let (c, etat, _d) = monter(TOKEN).await;
    let v = Secret::new("valeur-1");
    assert_eq!(et(&c, "OIDC", Some(&v)).await.0, EtatVariable::Absent);
    c.ecrire("data2/dozzle", "OIDC", &v, true).await.unwrap();
    assert_eq!(et(&c, "OIDC", Some(&v)).await.0, EtatVariable::Ok);
    assert_eq!(
        et(&c, "OIDC", Some(&Secret::new("autre"))).await.0,
        EtatVariable::Divergent
    );
    c.ecrire("data2/dozzle", "OIDC", &Secret::new("autre"), true)
        .await
        .unwrap();
    assert_eq!(*etat.appels.lock().unwrap(), vec!["POST", "PATCH"]);
    let corps = etat.vars.lock().unwrap()[0].clone();
    assert_eq!(corps["is_preview"], false);
    assert_eq!(corps["is_literal"], true);
}

/// Régression : « la variable n'existe pas » alors qu'elle existe dans Coolify. Forme réelle de GET …/envs : valeur masquée (null) pour
/// une variable sensible, doublons `is_preview`, plusieurs entrées build/runtime.
#[tokio::test]
async fn une_variable_presente_n_est_jamais_declaree_absente() {
    let (c, etat, _d) = monter(TOKEN).await;
    *etat.vars.lock().unwrap() = vec![
        json!({"uuid": "a", "key": "BIELD_OIDC_CLIENT_SECRET", "value": null, "is_preview": false, "is_shown_once": true, "is_runtime": true, "is_buildtime": false}),
        json!({"uuid": "b", "key": "BIELD_OIDC_CLIENT_SECRET", "value": "preview-val", "is_preview": true}),
        json!({"uuid": "c", "key": "ISSUER", "value": "https://auth", "is_preview": false, "is_buildtime": true}),
        json!({"uuid": "d", "key": "ISSUER", "value": "https://auth", "is_preview": false, "is_runtime": true}),
        json!({"uuid": "e", "key": "SEULEMENT_PREVIEW", "value": "x", "is_preview": true}),
        json!({"uuid": "f", "key": "casse", "value": "x", "is_preview": false}),
    ];
    let w = Secret::new("secret-voulu");
    // masquée : présente mais illisible, JAMAIS absente
    let (e, m) = et(&c, "BIELD_OIDC_CLIENT_SECRET", Some(&w)).await;
    assert_eq!(e, EtatVariable::Illisible, "{m}");
    assert!(m.contains("masque"), "{m}");
    // valeur voulue non calculable : la présence est quand même constatée
    assert_eq!(
        et(&c, "BIELD_OIDC_CLIENT_SECRET", None).await.0,
        EtatVariable::NonVerifiable
    );
    // doublons build/runtime : identique
    assert_eq!(
        et(&c, "ISSUER", Some(&Secret::new("https://auth"))).await.0,
        EtatVariable::Ok
    );
    assert_eq!(
        et(&c, "ISSUER", Some(&Secret::new("autre"))).await.0,
        EtatVariable::Divergent
    );
    // vraiment absente, avec un motif précis
    let (e, m) = et(&c, "SEULEMENT_PREVIEW", Some(&w)).await;
    assert_eq!(e, EtatVariable::Absent);
    assert!(m.contains("preview"), "{m}");
    let (e, m) = et(&c, "CASSE", Some(&w)).await;
    assert_eq!(e, EtatVariable::Absent);
    assert!(m.contains("casse"), "{m}");
    // la ressource interrogée est toujours indiquée
    let k = c.etat("data2/dozzle", "ISSUER", None).await.unwrap();
    assert_eq!(
        (
            k.ressource.equipe.as_str(),
            k.ressource.uuid.as_str(),
            k.ressource.kind.as_str()
        ),
        ("infra", "app1", "application")
    );
    assert!(!format!("{k:?}").contains("preview-val"));
}

#[tokio::test]
async fn erreurs_sans_jeton_et_ressource_inconnue() {
    let (c, _, _d) = monter("mauvais-jeton").await;
    let e = c
        .etat("data2/dozzle", "X", Some(&Secret::new("v")))
        .await
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("401") && !e.contains("SENTINELLE") && !e.contains("mauvais-jeton"),
        "{e}"
    );
    let e = c
        .etat("data2/inconnue", "X", None)
        .await
        .unwrap_err()
        .to_string();
    assert!(e.contains(".coolify.yaml"), "{e}");
}
