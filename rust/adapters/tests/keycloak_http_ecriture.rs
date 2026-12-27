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
    refuser_400: Arc<Mutex<bool>>,
    compte_service: Arc<Mutex<Option<Value>>>,
    roles_service: Arc<Mutex<Vec<String>>>,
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
async fn lire(State(e): State<Etat>, Path((_, id)): Path<(String, String)>) -> Json<Value> {
    let client_id = if id == "other-uuid" {
        "autre-client"
    } else {
        "dozzle"
    };
    let mut client = json!({"id": id, "clientId": client_id, "secret": SECRET_KC, "description": "garder", "publicClient": false, "redirectUris": ["https://ancien"], "webOrigins": ["https://ok.silvain.eu", " http://localhost:8080/*", "+"], "attributes": {"deployer.managed": "true"}});
    if let Some(v) = e.compte_service.lock().unwrap().clone() {
        client["serviceAccountsEnabled"] = v;
    }
    Json(client)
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
async fn secret() -> Json<Value> {
    Json(json!({"type": "secret", "value": SECRET_KC}))
}
async fn effacer(State(e): State<Etat>) -> StatusCode {
    e.recu.lock().unwrap().push(("DELETE".into(), Value::Null));
    StatusCode::NO_CONTENT
}
async fn mettre(State(e): State<Etat>, Json(c): Json<Value>) -> axum::response::Response {
    use axum::response::IntoResponse;
    if *e.refuser_400.lock().unwrap() {
        return (
            StatusCode::BAD_REQUEST,
            Json(json!({"errorMessage": "Client policy refuse : attribut invalide", "secret": SECRET_KC})),
        )
            .into_response();
    }
    if *e.compte_service.lock().unwrap() == Some(json!(true))
        && c.get("serviceAccountsEnabled") != Some(&json!(true))
    {
        e.roles_service.lock().unwrap().clear();
    }
    e.recu.lock().unwrap().push(("PUT".into(), c));
    StatusCode::NO_CONTENT.into_response()
}

async fn demarrer() -> (HttpKeycloak, Etat) {
    let etat = Etat::default();
    *etat.compte_service.lock().unwrap() = Some(json!(true));
    *etat.roles_service.lock().unwrap() = vec!["realm/lecteur".into(), "api/ecrire".into()];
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
    assert!(corps.get("serviceAccountsEnabled").is_none());
    assert!(corps.get("secret").is_none());
}

#[tokio::test]
async fn creation_service_ne_gere_pas_le_compte_de_service() {
    let (kc, etat) = demarrer().await;
    let d = StackFile::from_yaml(
        "version: 1\nclients:\n  - {id: batch, realm: Silvain.Eu, client_id: batch, profil: service}\n",
    ).unwrap().clients.remove(0);
    let c = a_creer(&d, &[], &Protections::default()).unwrap();
    kc.creer(&c, &souhaite(&d).unwrap()).await.unwrap();
    let recu = etat.recu.lock().unwrap();
    let corps = &recu[0].1;
    assert!(corps.get("serviceAccountsEnabled").is_none());
    assert_eq!(corps["standardFlowEnabled"], false);
    assert_eq!(corps["redirectUris"], json!([]));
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
    assert_eq!(corps["serviceAccountsEnabled"], true);
    assert_eq!(corps["redirectUris"][0], "https://d.silvain.eu/cb");
    assert!(corps.get("secret").is_none(), "{corps}");
    assert!(!corps.to_string().contains(SECRET_KC));
    assert_eq!(
        *etat.roles_service.lock().unwrap(),
        vec!["realm/lecteur", "api/ecrire"]
    );
}

#[tokio::test]
async fn mise_a_jour_preserve_un_compte_desactive_et_refuse_un_etat_illisible() {
    let (kc, etat) = demarrer().await;
    let d = decl();
    let mut obs = ClientObserve {
        realm: d.realm.clone(),
        uuid: "u-1".into(),
        client_id: d.client_id.clone(),
        ..Default::default()
    };
    obs.attributs.insert(ATTR_GERE.into(), "true".into());
    obs.attributs.insert(ATTR_ID.into(), d.id.clone());
    let decls = Declarations::new(vec![Declare {
        realm: d.realm.clone(),
        id: d.id.clone(),
        client_id: d.client_id.clone(),
        ressource: None,
    }]);
    let Classe::Gere(g) = classify(&obs, &decls, &Protections::default()) else {
        panic!("devrait être géré")
    };
    *etat.compte_service.lock().unwrap() = Some(json!(false));
    kc.mettre_a_jour(&g, &souhaite(&d).unwrap()).await.unwrap();
    assert_eq!(
        etat.recu.lock().unwrap()[0].1["serviceAccountsEnabled"],
        false
    );
    for valeur in [None, Some(json!("invalide"))] {
        *etat.compte_service.lock().unwrap() = valeur;
        let err = kc
            .mettre_a_jour(&g, &souhaite(&d).unwrap())
            .await
            .unwrap_err();
        assert!(err.to_string().contains("compte de service illisible"));
    }
    assert_eq!(etat.recu.lock().unwrap().len(), 1);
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
    assert!(kc.detail("Silvain.Eu", "../x").await.is_err());
}

#[tokio::test]
async fn l_adoption_ne_change_que_les_deux_marques_et_garde_le_reste() {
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
    let recu = etat.recu.lock().unwrap();
    let corps = &recu[0].1;
    // le client lu a redirectUris ["https://ancien"] et publicClient false : rien d'autre que les marques n'est modifié
    assert_eq!(corps["redirectUris"], json!(["https://ancien"]));
    assert_eq!(corps["description"], "garder");
    assert_eq!(corps["serviceAccountsEnabled"], true);
    assert_eq!(corps["attributes"][ATTR_GERE], "true");
    assert_eq!(
        *etat.roles_service.lock().unwrap(),
        vec!["realm/lecteur", "api/ecrire"]
    );
}

#[tokio::test]
async fn adoption_refuse_un_compte_de_service_illisible() {
    let (kc, etat) = demarrer().await;
    *etat.compte_service.lock().unwrap() = None;
    let d = decl();
    let vivant = ClientObserve {
        realm: d.realm.clone(),
        uuid: "u-9".into(),
        client_id: d.client_id.clone(),
        ..Default::default()
    };
    let c = a_adopter(&d, &vivant, &Protections::default()).unwrap();
    let err = kc.adopter(&c, &souhaite(&d).unwrap()).await.unwrap_err();
    assert!(err.to_string().contains("compte de service illisible"));
    assert!(etat.recu.lock().unwrap().is_empty());
}

#[tokio::test]
async fn un_refus_400_remonte_le_motif_de_keycloak_sans_secret() {
    let (kc, etat) = demarrer().await;
    *etat.refuser_400.lock().unwrap() = true;
    let d = decl();
    let vivant = ClientObserve {
        realm: "Silvain.Eu".into(),
        uuid: "u-9".into(),
        client_id: "dozzle".into(),
        ..Default::default()
    };
    let c = a_adopter(&d, &vivant, &Protections::default()).unwrap();
    let e = kc
        .adopter(&c, &souhaite(&d).unwrap())
        .await
        .unwrap_err()
        .to_string();
    assert!(
        e.contains("statut 400") && e.contains("Client policy refuse"),
        "{e}"
    );
    assert!(
        e.contains("PUT /admin/realms/Silvain.Eu/clients/u-9"),
        "{e}"
    );
    assert!(!e.contains("SENTINELLE"), "{e}");
}

#[tokio::test]
async fn les_origines_invalides_lues_ne_sont_pas_renvoyees_a_keycloak() {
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
    let recu = etat.recu.lock().unwrap();
    assert_eq!(
        recu[0].1["webOrigins"],
        json!(["https://ok.silvain.eu", "+"])
    );
}
