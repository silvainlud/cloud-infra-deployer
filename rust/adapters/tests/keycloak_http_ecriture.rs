//! Écriture Keycloak contre un faux serveur local (jamais un vrai Keycloak) : corps de création sans secret, mise à jour qui conserve les
//! champs inconnus et ne renvoie jamais le secret lu, refus 403 explicite.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use deployer_adapters::HttpKeycloak;
use deployer_application::keycloak::{KeycloakError, KeycloakSecrets, KeycloakWriter};
use deployer_domain::keycloak::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

const SECRET_CLIENT: &str = "SENTINELLE-secret-acces";
const SECRET_KC: &str = "SENTINELLE-secret-du-client";

#[derive(Default, Clone)]
struct Etat {
    recu: Arc<Mutex<Vec<(String, Value)>>>,
    refuser: Arc<Mutex<bool>>,
}

async fn token(Form(_): Form<HashMap<String, String>>) -> Json<Value> {
    Json(json!({"access_token": "jeton", "expires_in": 60}))
}
async fn creer(State(e): State<Etat>, Json(c): Json<Value>) -> StatusCode {
    if *e.refuser.lock().unwrap() {
        return StatusCode::FORBIDDEN;
    }
    e.recu.lock().unwrap().push(("POST".into(), c));
    StatusCode::CREATED
}
async fn lire(Path((_, id)): Path<(String, String)>) -> Json<Value> {
    let client_id = if id == "other-uuid" {
        "autre-client"
    } else {
        "dozzle"
    };
    Json(
        json!({"id": id, "clientId": client_id, "secret": SECRET_KC, "description": "garder", "publicClient": false, "serviceAccountsEnabled": true, "redirectUris": ["https://ancien"], "attributes": {"deployer.managed": "true"}}),
    )
}
async fn roles() -> Json<Value> {
    Json(
        json!([{"id": "r-viewer", "name": "viewer", "composite": false, "attributes": {"famille": ["lecture"]}}, {"id": "r-all", "name": "all", "composite": true, "description": "tout"}, {"id": "r-casse", "name": "casse", "composite": true}]),
    )
}
async fn composites(Path((_, id)): Path<(String, String)>) -> axum::response::Response {
    use axum::response::IntoResponse;
    if id == "r-casse" {
        return StatusCode::FORBIDDEN.into_response();
    }
    Json(json!([
        {"name": "viewer", "clientRole": true, "containerId": "abc-123"},
        {"name": "offline_access", "clientRole": false, "containerId": "Silvain.Eu"},
        {"name": "manage-account", "clientRole": true, "containerId": "other-uuid"}
    ]))
    .into_response()
}
async fn compte_service(Path((_, id)): Path<(String, String)>) -> Json<Value> {
    let uid = if id == "refus-123" {
        "sa-refuse"
    } else {
        "sa-user-1"
    };
    Json(json!({"id": uid, "username": "service-account-dozzle"}))
}
async fn mappings(Path((_, id)): Path<(String, String)>) -> axum::response::Response {
    use axum::response::IntoResponse;
    if id == "sa-refuse" {
        return StatusCode::FORBIDDEN.into_response();
    }
    mappings_ok().await.into_response()
}
async fn mappings_ok() -> Json<Value> {
    Json(json!({
        "realmMappings": [{"name": "default-roles-silvain"}],
        "clientMappings": {"realm-management": {"client": "realm-management", "mappings": [{"name": "view-clients"}]}, "mon-api": {"client": "mon-api", "mappings": [{"name": "lecteur"}]}}
    }))
}
async fn secret() -> Json<Value> {
    Json(json!({"type": "secret", "value": SECRET_KC}))
}
async fn effacer(State(e): State<Etat>) -> StatusCode {
    e.recu.lock().unwrap().push(("DELETE".into(), Value::Null));
    StatusCode::NO_CONTENT
}
async fn mettre(State(e): State<Etat>, Json(c): Json<Value>) -> StatusCode {
    e.recu.lock().unwrap().push(("PUT".into(), c));
    StatusCode::NO_CONTENT
}

async fn demarrer() -> (HttpKeycloak, Etat) {
    let etat = Etat::default();
    let app = Router::new()
        .route("/realms/{r}/protocol/openid-connect/token", post(token))
        .route("/admin/realms/{r}/clients", post(creer))
        .route(
            "/admin/realms/{r}/clients/{id}",
            get(lire).put(mettre).delete(effacer),
        )
        .route("/admin/realms/{r}/clients/{id}/client-secret", get(secret))
        .route("/admin/realms/{r}/clients/{id}/roles", get(roles))
        .route(
            "/admin/realms/{r}/clients/{id}/service-account-user",
            get(compte_service),
        )
        .route("/admin/realms/{r}/users/{id}/role-mappings", get(mappings))
        .route(
            "/admin/realms/{r}/roles-by-id/{id}/composites",
            get(composites),
        )
        .with_state(etat.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let env: HashMap<String, String> = HashMap::from([
        ("KEYCLOAK_BASE_URL".into(), url),
        (
            "KEYCLOAK_ACCES_SILVAIN_EU_SECRET".into(),
            SECRET_CLIENT.into(),
        ),
    ]);
    (
        HttpKeycloak::new(Arc::new(move |k| env.get(k).cloned())),
        etat,
    )
}

fn decl() -> ClientDecl {
    StackFile::from_yaml("version: 1\nclients:\n  - {id: dozzle, realm: Silvain.Eu, client_id: dozzle, profil: web-confidentiel, urls: {racine: 'https://d.silvain.eu', redirections: [/cb]}}\n")
        .unwrap()
        .clients
        .remove(0)
}

#[tokio::test]
async fn creation_sans_secret_avec_marque_et_pkce() {
    let (kc, etat) = demarrer().await;
    let d = decl();
    let c = a_creer(&d, &[], &Protections::default()).unwrap();
    kc.creer(&c, &souhaite(&d).unwrap()).await.unwrap();
    let recu = etat.recu.lock().unwrap();
    let (m, corps) = &recu[0];
    assert_eq!(m, "POST");
    assert_eq!(corps["attributes"]["deployer.managed"], "true");
    assert_eq!(corps["attributes"]["deployer.id"], "dozzle");
    assert_eq!(corps["attributes"]["pkce.code.challenge.method"], "S256");
    assert_eq!(corps["redirectUris"][0], "https://d.silvain.eu/cb");
    assert_eq!(corps["directAccessGrantsEnabled"], false);
    assert!(corps.get("secret").is_none());
}

#[tokio::test]
async fn mise_a_jour_conserve_les_champs_et_ne_renvoie_jamais_le_secret() {
    let (kc, etat) = demarrer().await;
    let d = decl();
    let mut obs = ClientObserve {
        realm: "Silvain.Eu".into(),
        uuid: "u-1".into(),
        client_id: "dozzle".into(),
        ..Default::default()
    };
    obs.attributs.insert(ATTR_GERE.into(), "true".into());
    obs.attributs.insert(ATTR_ID.into(), "dozzle".into());
    let decls = Declarations::new(vec![Declare {
        realm: d.realm.clone(),
        id: d.id.clone(),
        client_id: d.client_id.clone(),
        ressource: None,
    }]);
    let Classe::Gere(g) = classify(&obs, &decls, &Protections::default()) else {
        panic!("devrait être géré")
    };
    kc.mettre_a_jour(&g, &souhaite(&d).unwrap()).await.unwrap();
    let recu = etat.recu.lock().unwrap();
    let (m, corps) = &recu[0];
    assert_eq!(m, "PUT");
    assert_eq!(corps["description"], "garder");
    assert_eq!(corps["redirectUris"][0], "https://d.silvain.eu/cb");
    assert!(corps.get("secret").is_none(), "{corps}");
    assert!(!corps.to_string().contains(SECRET_KC));
}

#[tokio::test]
async fn refus_403_explicite_sans_secret() {
    let (kc, etat) = demarrer().await;
    *etat.refuser.lock().unwrap() = true;
    let d = decl();
    let c = a_creer(&d, &[], &Protections::default()).unwrap();
    let e = kc.creer(&c, &souhaite(&d).unwrap()).await.unwrap_err();
    assert!(matches!(e, KeycloakError::Refuse(_)), "{e:?}");
    assert!(e.to_string().contains("manage-clients") && !e.to_string().contains("SENTINELLE"));
}

#[tokio::test]
async fn le_secret_d_un_client_gere_se_lit_sans_jamais_s_afficher() {
    let (kc, _) = demarrer().await;
    let d = decl();
    let mut obs = ClientObserve {
        realm: "Silvain.Eu".into(),
        uuid: "u-1".into(),
        client_id: "dozzle".into(),
        ..Default::default()
    };
    obs.attributs.insert(ATTR_GERE.into(), "true".into());
    obs.attributs.insert(ATTR_ID.into(), "dozzle".into());
    let decls = Declarations::new(vec![Declare {
        realm: d.realm.clone(),
        id: d.id.clone(),
        client_id: d.client_id.clone(),
        ressource: None,
    }]);
    let Classe::Gere(g) = classify(&obs, &decls, &Protections::default()) else {
        panic!()
    };
    let s = kc.secret(&g).await.unwrap();
    assert_eq!(s.expose(), SECRET_KC);
    assert!(!format!("{s:?}").contains("SENTINELLE"));
}

#[tokio::test]
async fn adoption_pose_les_marques_et_suppression_cible_l_uuid() {
    let (kc, etat) = demarrer().await;
    let d = decl();
    let vivant = ClientObserve {
        realm: "Silvain.Eu".into(),
        uuid: "u-9".into(),
        client_id: "dozzle".into(),
        ..Default::default()
    };
    let c = a_adopter(&d, &vivant, &Protections::default()).unwrap();
    kc.adopter(&c, &souhaite(&d).unwrap()).await.unwrap();
    {
        let recu = etat.recu.lock().unwrap();
        let (m, corps) = &recu[0];
        assert_eq!(m, "PUT");
        assert_eq!(corps["attributes"][ATTR_GERE], "true");
        assert_eq!(corps["attributes"][ATTR_ID], "dozzle");
        assert!(corps.get("secret").is_none());
    }
    let mut o = vivant.clone();
    o.attributs.insert(ATTR_GERE.into(), "true".into());
    o.attributs.insert(ATTR_ID.into(), "dozzle".into());
    let s = a_supprimer(
        &o,
        &Declarations::default(),
        &Protections::default(),
        "dozzle",
    )
    .unwrap();
    kc.supprimer(&s).await.unwrap();
    assert_eq!(etat.recu.lock().unwrap()[1].0, "DELETE");
}

#[tokio::test]
async fn le_detail_lit_le_client_et_ses_roles_sans_jamais_garder_le_secret() {
    use deployer_application::keycloak::KeycloakReader;
    let (kc, _) = demarrer().await;
    let d = kc.detail("Silvain.Eu", "abc-123").await.unwrap().unwrap();
    assert_eq!(d.client["description"], "garder");
    assert!(d.client.get("secret").is_none());
    assert!(!format!("{d:?}").contains(SECRET_KC));
    assert_eq!(d.roles.len(), 3);
    assert!(d.roles[1].composite && d.roles[1].description.as_deref() == Some("tout"));
    assert_eq!(d.roles[0].attributs["famille"], vec!["lecture"]);
    // composition lue : même client, rôle de realm, rôle d'un autre client (client_id retrouvé)
    assert_eq!(
        d.roles[1].composites,
        Some(vec![
            deployer_domain::keycloak::RoleAgrege::Meme("viewer".into()),
            deployer_domain::keycloak::RoleAgrege::Realm {
                realm: "offline_access".into()
            },
            deployer_domain::keycloak::RoleAgrege::Client {
                client: "autre-client".into(),
                role: "manage-account".into()
            },
        ])
    );
    // lecture refusée pour un rôle : marqué « non lue », le reste est lu
    assert!(d.roles[2].composite && d.roles[2].composites.is_none());
    assert_eq!(d.roles[0].composites, Some(vec![]));
    // rôles du compte de service : realm et clients lus (lecture seule)
    let sa = d.roles_compte_service.clone().unwrap();
    assert_eq!(sa.len(), 3);
    assert!(sa.iter().any(|r| r.est_realm()));
    assert!(sa
        .iter()
        .any(|r| r.client_role() == Some(("mon-api".into(), "lecteur".into()))));
    assert!(kc.detail("Silvain.Eu", "../x").await.is_err());
}

#[tokio::test]
async fn un_403_sur_les_role_mappings_donne_une_raison_precise() {
    use deployer_application::keycloak::KeycloakReader;
    let (kc, _) = demarrer().await;
    let d = kc.detail("Silvain.Eu", "refus-123").await.unwrap().unwrap();
    assert!(d.roles_compte_service.is_none());
    let m = d
        .non_lus
        .iter()
        .find(|m| m.contains("compte de service"))
        .expect("raison");
    assert!(
        m.contains("role-mappings")
            && m.contains("403")
            && m.contains("`view-users`")
            && m.contains("KEYCLOAK-ACCES.md"),
        "{m}"
    );
}
