//! Synchronisation des rôles de client contre un faux serveur Keycloak local avec état (jamais un vrai Keycloak) : appels exacts,
//! idempotence, aucune suppression hors ligne dédiée.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Form, Json, Router};
use deployer_adapters::HttpKeycloak;
use deployer_application::keycloak::KeycloakWriter;
use deployer_domain::keycloak::*;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::{Arc, Mutex};

#[derive(Default, Clone)]
struct Etat {
    roles: Arc<Mutex<Vec<Value>>>,
    /// rôle → enfants
    composites: Arc<Mutex<HashMap<String, Vec<String>>>>,
    journal: Arc<Mutex<Vec<String>>>,
}

async fn token(Form(_): Form<HashMap<String, String>>) -> Json<Value> {
    Json(json!({"access_token": "jeton", "expires_in": 60}))
}
async fn client() -> Json<Value> {
    Json(
        json!({"id": "u-1", "clientId": "dozzle", "publicClient": false, "serviceAccountsEnabled": true}),
    )
}
async fn maj_client(State(e): State<Etat>) -> StatusCode {
    e.journal.lock().unwrap().push("PUT client".into());
    StatusCode::NO_CONTENT
}
async fn lister(State(e): State<Etat>) -> Json<Value> {
    Json(Value::Array(e.roles.lock().unwrap().clone()))
}
async fn creer(State(e): State<Etat>, Json(r): Json<Value>) -> StatusCode {
    let nom = r["name"].as_str().unwrap().to_string();
    e.journal.lock().unwrap().push(format!("POST role {nom}"));
    let mut r = r;
    r["id"] = format!("id-{nom}").into();
    r["containerId"] = "u-1".into();
    r["clientRole"] = true.into();
    e.roles.lock().unwrap().push(r);
    StatusCode::CREATED
}
async fn lire(
    State(e): State<Etat>,
    Path((_, _, nom)): Path<(String, String, String)>,
) -> Result<Json<Value>, StatusCode> {
    e.roles
        .lock()
        .unwrap()
        .iter()
        .find(|r| r["name"] == nom.as_str())
        .cloned()
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}
async fn maj(
    State(e): State<Etat>,
    Path((_, _, nom)): Path<(String, String, String)>,
    Json(r): Json<Value>,
) -> StatusCode {
    e.journal.lock().unwrap().push(format!("PUT role {nom}"));
    let mut roles = e.roles.lock().unwrap();
    if let Some(x) = roles.iter_mut().find(|x| x["name"] == nom.as_str()) {
        *x = r;
    }
    StatusCode::NO_CONTENT
}
async fn effacer(
    State(e): State<Etat>,
    Path((_, _, nom)): Path<(String, String, String)>,
) -> StatusCode {
    e.journal.lock().unwrap().push(format!("DELETE role {nom}"));
    e.roles
        .lock()
        .unwrap()
        .retain(|x| x["name"] != nom.as_str());
    StatusCode::NO_CONTENT
}
async fn composites(
    State(e): State<Etat>,
    Path((_, _, nom)): Path<(String, String, String)>,
) -> Json<Value> {
    let enfants = e
        .composites
        .lock()
        .unwrap()
        .get(&nom)
        .cloned()
        .unwrap_or_default();
    let roles = e.roles.lock().unwrap();
    Json(Value::Array(
        roles
            .iter()
            .filter(|r| enfants.iter().any(|n| r["name"] == n.as_str()))
            .cloned()
            .collect(),
    ))
}
async fn ajouter(
    State(e): State<Etat>,
    Path((_, _, nom)): Path<(String, String, String)>,
    Json(l): Json<Vec<Value>>,
) -> StatusCode {
    for r in &l {
        let n = r["name"].as_str().unwrap().to_string();
        e.journal
            .lock()
            .unwrap()
            .push(format!("POST composite {nom} <- {n}"));
        e.composites
            .lock()
            .unwrap()
            .entry(nom.clone())
            .or_default()
            .push(n);
    }
    StatusCode::NO_CONTENT
}
async fn retirer(
    State(e): State<Etat>,
    Path((_, _, nom)): Path<(String, String, String)>,
    Json(l): Json<Vec<Value>>,
) -> StatusCode {
    for r in &l {
        let n = r["name"].as_str().unwrap().to_string();
        e.journal
            .lock()
            .unwrap()
            .push(format!("DELETE composite {nom} <- {n}"));
        if let Some(v) = e.composites.lock().unwrap().get_mut(&nom) {
            v.retain(|x| x != &n);
        }
    }
    StatusCode::NO_CONTENT
}

async fn demarrer() -> (HttpKeycloak, Etat) {
    let etat = Etat::default();
    let app = Router::new()
        .route("/realms/{r}/protocol/openid-connect/token", post(token))
        .route(
            "/admin/realms/{r}/clients/{id}",
            get(client).put(maj_client),
        )
        .route(
            "/admin/realms/{r}/clients/{id}/roles",
            get(lister).post(creer),
        )
        .route(
            "/admin/realms/{r}/clients/{id}/roles/{nom}",
            get(lire).put(maj).delete(effacer),
        )
        .route(
            "/admin/realms/{r}/clients/{id}/roles/{nom}/composites",
            get(composites).post(ajouter).delete(retirer),
        )
        .with_state(etat.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    let env: HashMap<String, String> = HashMap::from([
        ("KEYCLOAK_BASE_URL".into(), url),
        (
            "KEYCLOAK_ACCES_SILVAIN_EU_SECRET".into(),
            "secret-acces".into(),
        ),
    ]);
    (
        HttpKeycloak::new(Arc::new(move |k| env.get(k).cloned())),
        etat,
    )
}

const YAML: &str = "version: 1\nclients:\n  - id: dozzle\n    realm: Silvain.Eu\n    client_id: dozzle\n    profil: web-confidentiel\n    urls: {racine: 'https://d.silvain.eu', redirections: [/cb]}\n    roles:\n      client:\n        - viewer\n        - nom: admin\n          description: Administre\n          attributs: {famille: [gestion]}\n          agrege: [viewer, { realm: offline_access }]\n";

fn gere(d: &ClientDecl) -> ClientGere {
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
    g
}

#[tokio::test]
async fn les_roles_declares_sont_crees_mis_a_jour_et_agreges_de_facon_idempotente() {
    let (kc, etat) = demarrer().await;
    // un rôle non déclaré existe déjà : il ne doit jamais être touché
    etat.roles.lock().unwrap().push(
        json!({"id": "id-ancien", "name": "ancien", "containerId": "u-1", "clientRole": true}),
    );
    let d = StackFile::from_yaml(YAML).unwrap().clients.remove(0);
    let g = gere(&d);
    let v = souhaite(&d).unwrap();
    kc.mettre_a_jour(&g, &v).await.unwrap();
    {
        let j = etat.journal.lock().unwrap().clone();
        assert!(
            j.contains(&"POST role viewer".to_string())
                && j.contains(&"POST role admin".to_string()),
            "{j:?}"
        );
        // agrégat du même client ajouté ; l'agrégat vers un rôle de realm est documentaire : jamais écrit
        assert!(
            j.contains(&"POST composite admin <- viewer".to_string()),
            "{j:?}"
        );
        assert!(
            !j.iter()
                .any(|x| x.contains("offline_access") || x.starts_with("DELETE")),
            "{j:?}"
        );
        let roles = etat.roles.lock().unwrap();
        let admin = roles.iter().find(|r| r["name"] == "admin").unwrap();
        assert_eq!(admin["description"], "Administre");
        assert_eq!(admin["attributes"]["famille"], json!(["gestion"]));
        assert!(roles.iter().any(|r| r["name"] == "ancien"));
    }
    // relance : plus aucune création, mise à jour ni agrégat
    let avant = etat.journal.lock().unwrap().len();
    kc.mettre_a_jour(&g, &v).await.unwrap();
    let apres: Vec<String> = etat.journal.lock().unwrap()[avant..].to_vec();
    assert_eq!(apres, vec!["PUT client".to_string()], "{apres:?}");
    // une description changée met à jour le rôle, rien d'autre
    let d2 = StackFile::from_yaml(&YAML.replace("Administre", "Administre tout"))
        .unwrap()
        .clients
        .remove(0);
    let avant = etat.journal.lock().unwrap().len();
    kc.mettre_a_jour(&g, &souhaite(&d2).unwrap()).await.unwrap();
    let apres: Vec<String> = etat.journal.lock().unwrap()[avant..].to_vec();
    assert_eq!(
        apres,
        vec!["PUT client".to_string(), "PUT role admin".to_string()]
    );
}

#[tokio::test]
async fn la_suppression_d_un_role_et_le_retrait_d_un_agregat_ciblent_les_bons_appels() {
    let (kc, etat) = demarrer().await;
    for n in ["a", "b", "ancien"] {
        etat.roles.lock().unwrap().push(
            json!({"id": format!("id-{n}"), "name": n, "containerId": "u-1", "clientRole": true}),
        );
    }
    etat.composites
        .lock()
        .unwrap()
        .insert("a".into(), vec!["b".into()]);
    let d = StackFile::from_yaml(YAML).unwrap().clients.remove(0);
    let g = gere(&d);
    kc.retirer_agregat(&g, "a", "b").await.unwrap();
    kc.supprimer_role(&g, "ancien").await.unwrap();
    let j = etat.journal.lock().unwrap().clone();
    assert_eq!(
        j,
        vec![
            "DELETE composite a <- b".to_string(),
            "DELETE role ancien".to_string()
        ]
    );
    // le rôle réservé de Keycloak n'est jamais supprimé, ni un nom vide
    assert!(kc.supprimer_role(&g, "uma_protection").await.is_err());
    assert!(kc.supprimer_role(&g, " ").await.is_err());
    assert!(etat.roles.lock().unwrap().iter().any(|r| r["name"] == "a"));
}
