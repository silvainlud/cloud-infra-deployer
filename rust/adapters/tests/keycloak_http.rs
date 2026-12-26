//! Adaptateur HTTP Keycloak contre un faux serveur local : jeton `client_credentials`, pagination, jamais de secret dans les sorties.
//! (Aucun vrai Keycloak : le comportement de 26.8 reste à vérifier, étape 0 de l'étude.)

use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use deployer_adapters::HttpKeycloak;
use deployer_application::keycloak::{KeycloakError, KeycloakReader};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const SECRET_CLIENT: &str = "SENTINELLE-secret-du-client-d-acces";
const JETON: &str = "SENTINELLE-jeton-d-acces";
const SECRET_KC: &str = "SENTINELLE-secret-d-un-client-keycloak";

#[derive(Default, Clone)]
struct Etat {
    jetons: Arc<Mutex<u32>>,
    refuser_liste: Arc<Mutex<Option<u16>>>,
}

async fn token(
    State(e): State<Etat>,
    Form(f): Form<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if f.get("grant_type").map(String::as_str) != Some("client_credentials")
        || f.get("client_id").map(String::as_str) != Some("deployer-acces")
        || f.get("client_secret").map(String::as_str) != Some(SECRET_CLIENT)
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"error": "invalid_client", "echo": SECRET_CLIENT})),
        );
    }
    *e.jetons.lock().unwrap() += 1;
    (
        StatusCode::OK,
        Json(json!({"access_token": JETON, "expires_in": 60})),
    )
}

async fn clients(
    State(e): State<Etat>,
    h: HeaderMap,
    Query(q): Query<HashMap<String, String>>,
) -> (StatusCode, Json<Value>) {
    if let Some(s) = *e.refuser_liste.lock().unwrap() {
        return (
            StatusCode::from_u16(s).unwrap(),
            Json(json!({"error": SECRET_KC})),
        );
    }
    if h.get("authorization").and_then(|v| v.to_str().ok()) != Some(&format!("Bearer {JETON}")) {
        return (StatusCode::UNAUTHORIZED, Json(json!([])));
    }
    let first: usize = q["first"].parse().unwrap();
    let max: usize = q["max"].parse().unwrap();
    let tous: Vec<Value> = (0..150)
        .map(|i| {
            json!({
                "id": format!("uuid-{i}"), "clientId": format!("client-{i:03}"), "enabled": true,
                "protocol": "openid-connect", "publicClient": i % 2 == 0, "bearerOnly": false,
                "secret": SECRET_KC, "registrationAccessToken": SECRET_KC,
                "redirectUris": ["https://x.example/cb"],
                "attributes": {"deployer.managed": "true", "deployer.id": format!("id-{i}"), "autre": "ignoré", "pkce.code.challenge.method": "S256"}
            })
        })
        .collect();
    (
        StatusCode::OK,
        Json(Value::Array(
            tous.into_iter().skip(first).take(max).collect(),
        )),
    )
}

async fn demarrer() -> (String, Etat) {
    let etat = Etat::default();
    let app = Router::new()
        .route("/realms/{realm}/protocol/openid-connect/token", post(token))
        .route("/admin/realms/{realm}/clients", get(clients))
        .with_state(etat.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, etat)
}

fn lecteur(url: &str, secret: Option<&str>) -> HttpKeycloak {
    let mut env: HashMap<String, String> =
        HashMap::from([("KEYCLOAK_BASE_URL".into(), url.into())]);
    if let Some(s) = secret {
        env.insert("KEYCLOAK_ACCES_SILVAIN_EU_SECRET".into(), s.into());
    }
    HttpKeycloak::new(Arc::new(move |k| env.get(k).cloned()))
}

#[tokio::test]
async fn liste_toutes_les_pages_sans_jamais_lire_les_secrets() {
    let (url, etat) = demarrer().await;
    let kc = lecteur(&url, Some(SECRET_CLIENT));
    let v = kc.clients("Silvain.Eu").await.unwrap();
    assert_eq!(v.len(), 150);
    assert_eq!(v[0].client_id, "client-000");
    assert_eq!(v[0].attribut("deployer.id"), Some("id-0"));
    assert!(
        !v[0].attributs.contains_key("autre")
            && !v[0].attributs.contains_key("pkce.code.challenge.method")
    );
    assert!(v[0].public && !v[1].public);
    assert_eq!(
        *etat.jetons.lock().unwrap(),
        1,
        "un seul jeton pour les deux pages (gardé en mémoire)"
    );
    let tout = format!("{v:?}{}", serde_json::to_string(&v).unwrap());
    for s in [SECRET_KC, SECRET_CLIENT, JETON] {
        assert!(!tout.contains(s), "fuite de {s}");
    }
    assert!(!format!("{kc:?}").contains("SENTINELLE"));
}

#[tokio::test]
async fn erreurs_sans_aucun_secret() {
    let (url, etat) = demarrer().await;
    // secret erroné : le serveur renvoie le secret dans son corps, l'erreur ne doit pas le reprendre
    let e = lecteur(&url, Some("mauvais"))
        .clients("Silvain.Eu")
        .await
        .unwrap_err();
    assert!(matches!(e, KeycloakError::Refuse(_)), "{e:?}");
    assert!(!e.to_string().contains("SENTINELLE") && !e.to_string().contains("mauvais"));
    // pas de variable : non configuré
    let e = lecteur(&url, None).clients("Silvain.Eu").await.unwrap_err();
    assert!(
        matches!(&e, KeycloakError::NonConfigure(m) if m.contains("KEYCLOAK_ACCES_SILVAIN_EU_SECRET"))
    );
    // 403 sur la liste
    *etat.refuser_liste.lock().unwrap() = Some(403);
    let e = lecteur(&url, Some(SECRET_CLIENT))
        .clients("Silvain.Eu")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("view-clients") && !e.to_string().contains("SENTINELLE"));
    // nom de realm piégé : refusé avant tout appel
    let e = lecteur(&url, Some(SECRET_CLIENT))
        .clients("a/../../admin")
        .await
        .unwrap_err();
    assert!(e.to_string().contains("non admis"));
}

#[tokio::test]
async fn adresse_de_base_exigee_en_https_ou_boucle_locale() {
    for (base, ok) in [
        (Some("https://auth.silvain.eu"), true),
        (Some("http://auth.silvain.eu"), false),
        (Some("https://u:p@auth.silvain.eu"), false),
        (Some("https://auth.silvain.eu/?a=b"), false),
        (None, false),
    ] {
        let env: HashMap<String, String> = base
            .map(|b| ("KEYCLOAK_BASE_URL".to_string(), b.to_string()))
            .into_iter()
            .collect();
        let kc = HttpKeycloak::new(Arc::new(move |k| env.get(k).cloned()));
        let r = kc.clients("Silvain.Eu").await.unwrap_err();
        // avec une adresse valide l'erreur vient des identifiants absents, sinon de l'adresse
        assert_eq!(
            matches!(&r, KeycloakError::NonConfigure(m) if m.contains("KEYCLOAK_BASE_URL")),
            !ok,
            "{base:?} -> {r:?}"
        );
    }
}

#[tokio::test]
async fn refus_401_de_l_api_admin_indique_les_iss_sans_le_jeton() {
    use base64::Engine;
    let b = |v: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
    let jwt = format!(
        "{}.{}.SENTINELLE-signature",
        b(&json!({"alg": "RS256"})),
        b(
            &json!({"iss": "https://interne.example/realms/Silvain.Eu", "azp": "deployer-acces", "typ": "Bearer", "exp": 1, "iat": 0, "email": "SENTINELLE-mail"})
        )
    );
    let jwt2 = jwt.clone();
    let app = Router::new()
        .route(
            "/realms/{realm}/protocol/openid-connect/token",
            post(move || {
                let j = jwt2.clone();
                async move { Json(json!({"access_token": j, "expires_in": 60})) }
            }),
        )
        .route(
            "/admin/realms/{realm}/clients",
            get(|| async {
                (
                    StatusCode::UNAUTHORIZED,
                    [("www-authenticate", "Bearer error=\"invalid_token\", error_description=\"Token verification failed\"")],
                )
            }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let e = lecteur(&url, Some(SECRET_CLIENT))
        .clients("Silvain.Eu")
        .await
        .unwrap_err();
    let m = format!("{e:?}");
    assert!(matches!(e, KeycloakError::Refuse(_)), "{m}");
    assert!(
        m.contains("https://interne.example/realms/Silvain.Eu"),
        "{m}"
    );
    assert!(m.contains(&format!("{url}/realms/Silvain.Eu")), "{m}");
    assert!(
        m.contains("azp=deployer-acces")
            && m.contains("invalid_token")
            && m.contains("obtenu il y a"),
        "{m}"
    );
    for s in [
        SECRET_CLIENT,
        "SENTINELLE-signature",
        "SENTINELLE-mail",
        &jwt,
    ] {
        assert!(!m.contains(s), "fuite");
    }
}

#[tokio::test]
async fn refus_401_signale_le_scope_kc_admin_api_absent() {
    use base64::Engine;
    let b = |v: &Value| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(v.to_string());
    let jwt = format!(
        "{}.{}.sig",
        b(&json!({"alg": "RS256"})),
        b(&json!({"iss": "x", "aud": ["realm-management", "account"], "scope": "profile email"}))
    );
    let app = Router::new()
        .route(
            "/realms/{realm}/protocol/openid-connect/token",
            post(move || {
                let j = jwt.clone();
                async move { Json(json!({"access_token": j, "expires_in": 60})) }
            }),
        )
        .route(
            "/admin/realms/{realm}/clients",
            get(|| async { StatusCode::UNAUTHORIZED }),
        );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let e = lecteur(&url, Some(SECRET_CLIENT))
        .clients("Silvain.Eu")
        .await
        .unwrap_err();
    let m = format!("{e:?}");
    assert!(m.contains("scope kc-admin-api absent du jeton"), "{m}");
    assert!(m.contains("audience de l'API Admin absente"), "{m}");
}
