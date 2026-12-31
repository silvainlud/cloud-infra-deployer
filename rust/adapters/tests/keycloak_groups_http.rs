//! L'adaptateur de groupes contre un faux Keycloak local (aucun vrai Keycloak n'a été contacté).

use axum::extract::{Path, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use deployer_adapters::{HttpGroupAdmin, RolesConfig};
use deployer_application::access_admin::GroupAdmin;
use deployer_domain::access::delegation::Change;
use deployer_domain::access::{Permission, Scope};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex};

#[derive(Default)]
struct Kc {
    groups: BTreeMap<String, Value>,       // id -> {name, attributes}
    roles: BTreeMap<String, BTreeSet<String>>, // groupe -> noms de rôles
    members: BTreeMap<String, BTreeSet<String>>,
}
type S = Arc<Mutex<Kc>>;

async fn serve(kc: S) -> String {
    let app = Router::new()
        .route("/realms/r/protocol/openid-connect/token", post(|| async { Json(json!({"access_token": "t"})) }))
        .route("/admin/realms/r/clients", get(|| async { Json(json!([{"id": "cu", "clientId": "deployer"}])) }))
        .route("/admin/realms/r/clients/cu/roles/{n}", get(|Path(n): Path<String>| async move { Json(json!({"id": format!("id-{n}"), "name": n})) }))
        .route(
            "/admin/realms/r/groups",
            get(|State(k): State<S>| async move {
                let k = k.lock().unwrap();
                Json(k.groups.iter().map(|(id, g)| json!({"id": id, "name": g["name"], "attributes": g["attributes"]})).collect::<Vec<_>>())
            })
            .post(|State(k): State<S>, Json(b): Json<Value>| async move {
                let mut k = k.lock().unwrap();
                let id = format!("g{}", k.groups.len() + 1);
                k.groups.insert(id.clone(), b);
                (StatusCode::CREATED, [("location", format!("http://x/admin/realms/r/groups/{id}"))])
            }),
        )
        .route(
            "/admin/realms/r/groups/{id}",
            get(|State(k): State<S>, Path(id): Path<String>| async move { Json(k.lock().unwrap().groups[&id].clone()) })
                .put(|State(k): State<S>, Path(id): Path<String>, Json(b): Json<Value>| async move {
                    k.lock().unwrap().groups.insert(id, b);
                    StatusCode::NO_CONTENT
                })
                .delete(|State(k): State<S>, Path(id): Path<String>| async move {
                    k.lock().unwrap().groups.remove(&id);
                    StatusCode::NO_CONTENT
                }),
        )
        .route(
            "/admin/realms/r/groups/{id}/role-mappings/clients/cu",
            get(|State(k): State<S>, Path(id): Path<String>| async move {
                let k = k.lock().unwrap();
                Json(k.roles.get(&id).into_iter().flatten().map(|n| json!({"id": format!("id-{n}"), "name": n})).collect::<Vec<_>>())
            })
            .post(|State(k): State<S>, Path(id): Path<String>, Json(b): Json<Vec<Value>>| async move {
                let mut k = k.lock().unwrap();
                for r in b {
                    k.roles.entry(id.clone()).or_default().insert(r["name"].as_str().unwrap().into());
                }
                StatusCode::NO_CONTENT
            })
            .delete(|State(k): State<S>, Path(id): Path<String>, Json(b): Json<Vec<Value>>| async move {
                let mut k = k.lock().unwrap();
                for r in b {
                    k.roles.entry(id.clone()).or_default().remove(r["name"].as_str().unwrap());
                }
                StatusCode::NO_CONTENT
            }),
        )
        .route(
            "/admin/realms/r/groups/{id}/members",
            get(|State(k): State<S>, Path(id): Path<String>| async move {
                let k = k.lock().unwrap();
                Json(k.members.get(&id).into_iter().flatten().map(|m| json!({"id": m, "username": m})).collect::<Vec<_>>())
            }),
        )
        .route(
            "/admin/realms/r/users/{u}/groups/{g}",
            put(|State(k): State<S>, Path((u, g)): Path<(String, String)>, h: HeaderMap| async move {
                assert!(h.contains_key("authorization"));
                k.lock().unwrap().members.entry(g).or_default().insert(u);
                StatusCode::NO_CONTENT.into_response()
            })
            .delete(|State(k): State<S>, Path((u, g)): Path<(String, String)>| async move {
                k.lock().unwrap().members.entry(g).or_default().remove(&u);
                StatusCode::NO_CONTENT
            }),
        )
        .with_state(kc);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    base
}

#[tokio::test]
async fn create_update_members_and_delete_round_trip_and_unmanaged_groups_are_invisible() {
    let kc: S = Default::default();
    kc.lock().unwrap().groups.insert("autre".into(), json!({"name": "Global - Admin", "attributes": {"deployer_global": ["true"]}}));
    kc.lock().unwrap().groups.insert("double".into(), json!({"name": "Ambigu", "attributes": {"perimetre": ["a", "b"]}}));
    let base = serve(kc.clone()).await;
    let admin = HttpGroupAdmin::new(RolesConfig {
        base,
        realm: "r".into(),
        target_client_id: "deployer".into(),
        service_client_id: "svc".into(),
        service_secret: "s".into(),
    })
    .unwrap();
    // seuls les groupes à périmètre unique et valide sont gérés
    assert!(admin.list_groups().await.unwrap().is_empty());
    let perms: BTreeSet<Permission> = [Permission::BackupsRead, Permission::BackupsOperate].into();
    let id = admin
        .apply(&Change::Create { name: "LOSC - Sauvegardes".into(), scope: Scope::parse("losc").unwrap(), permissions: perms.clone() })
        .await
        .unwrap()
        .unwrap();
    admin.apply(&Change::AddMember { id: id.clone(), subject: "u1".into() }).await.unwrap();
    let g = admin.list_groups().await.unwrap();
    assert_eq!(g.len(), 1);
    assert_eq!((g[0].name.as_str(), g[0].scope.as_str()), ("LOSC - Sauvegardes", "losc"));
    assert_eq!(g[0].permissions, perms);
    assert_eq!(g[0].members, BTreeSet::from(["u1".to_string()]));
    // modification des permissions : diff seulement, le périmètre est conservé
    admin
        .apply(&Change::Update { id: id.clone(), name: None, scope: None, permissions: Some([Permission::BackupsRead].into()) })
        .await
        .unwrap();
    assert_eq!(admin.list_groups().await.unwrap()[0].permissions, BTreeSet::from([Permission::BackupsRead]));
    admin.apply(&Change::RemoveMember { id: id.clone(), subject: "u1".into() }).await.unwrap();
    assert!(admin.list_groups().await.unwrap()[0].members.is_empty());
    admin.apply(&Change::Delete { id }).await.unwrap();
    assert!(admin.list_groups().await.unwrap().is_empty());
    // les groupes non gérés n'ont jamais été touchés
    assert_eq!(kc.lock().unwrap().groups.len(), 2);
}
