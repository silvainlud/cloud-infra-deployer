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
    groups: BTreeMap<String, Value>,           // id -> {name, attributes}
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
    kc.lock().unwrap().groups.insert(
        "autre".into(),
        json!({"name": "Global - Admin", "attributes": {"deployer_global": ["true"]}}),
    );
    kc.lock().unwrap().groups.insert(
        "double".into(),
        json!({"name": "Ambigu", "attributes": {"perimetre": ["a", "b"]}}),
    );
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
        .apply(&Change::Create {
            name: "LOSC - Sauvegardes".into(),
            scope: Scope::parse("losc").unwrap(),
            permissions: perms.clone(),
        })
        .await
        .unwrap()
        .unwrap();
    // les personnes s'affectent dans Keycloak : simulé ici directement dans le faux serveur
    kc.lock()
        .unwrap()
        .members
        .entry(id.clone())
        .or_default()
        .insert("u1".into());
    let g = admin.list_groups().await.unwrap();
    assert_eq!(g.len(), 1);
    assert_eq!(
        (g[0].name.as_str(), g[0].scope.as_str()),
        ("LOSC - Sauvegardes", "losc")
    );
    assert_eq!(g[0].permissions, perms);
    assert_eq!(g[0].members, BTreeSet::from(["u1".to_string()]));
    // modification des permissions : diff seulement, le périmètre est conservé
    admin
        .apply(&Change::Update {
            id: id.clone(),
            name: None,
            scope: None,
            permissions: Some([Permission::BackupsRead].into()),
        })
        .await
        .unwrap();
    assert_eq!(
        admin.list_groups().await.unwrap()[0].permissions,
        BTreeSet::from([Permission::BackupsRead])
    );
    admin.apply(&Change::Delete { id }).await.unwrap();
    assert!(admin.list_groups().await.unwrap().is_empty());
    // les groupes non gérés n'ont jamais été touchés
    assert_eq!(kc.lock().unwrap().groups.len(), 2);
}

#[tokio::test]
async fn default_groups_are_universal_recognised_by_key_and_invisible_to_the_ui_adapter() {
    use deployer_application::access_sync::DefaultGroupAdmin;
    use deployer_domain::access::defaults::default_groups;
    let kc: S = Default::default();
    let base = serve(kc.clone()).await;
    let admin = HttpGroupAdmin::new(RolesConfig {
        base,
        realm: "r".into(),
        target_client_id: "deployer".into(),
        service_client_id: "svc".into(),
        service_secret: "s".into(),
    })
    .unwrap();
    assert!(admin.inventory().await.unwrap().keys.is_empty());
    for g in default_groups() {
        DefaultGroupAdmin::create(&admin, &g).await.unwrap();
    }
    let inv = admin.inventory().await.unwrap();
    assert_eq!(
        inv.keys.iter().map(String::as_str).collect::<Vec<_>>(),
        ["administrator", "operator", "viewer"]
    );
    assert!(inv.names.contains("Deployer | Administrator"));
    {
        let k = kc.lock().unwrap();
        let (id, g) = k
            .groups
            .iter()
            .find(|(_, g)| g["name"] == "Deployer | Viewer")
            .unwrap();
        // marquage explicite « universel » et clé technique, jamais d'attribut de périmètre ni de marquage global
        assert_eq!(g["attributes"]["deployer_universel"], json!(["true"]));
        assert_eq!(g["attributes"]["deployer_default"], json!(["viewer"]));
        assert!(g["attributes"].get("perimetre").is_none());
        assert!(g["attributes"].get("deployer_global").is_none());
        assert!(k.roles[id].contains("applications.read"));
        assert!(!k.roles[id].contains("applications.operate"));
        let admin_id = k
            .groups
            .iter()
            .find(|(_, g)| g["name"] == "Deployer | Administrator")
            .unwrap()
            .0;
        assert!(
            k.roles[admin_id].contains("access.manage")
                && k.roles[admin_id].contains("keycloak.admin")
        );
    }
    // jamais vus comme groupes gérés par l'interface
    assert!(admin.list_groups().await.unwrap().is_empty());
}

#[tokio::test]
async fn the_chosen_scope_is_written_as_the_perimetre_attribute_including_tous() {
    let kc: S = Default::default();
    let base = serve(kc.clone()).await;
    let admin = HttpGroupAdmin::new(RolesConfig {
        base,
        realm: "r".into(),
        target_client_id: "deployer".into(),
        service_client_id: "svc".into(),
        service_secret: "s".into(),
    })
    .unwrap();
    for (scope, name) in [
        ("losc", "Deployer | losc - Viewer"),
        ("tous", "Deployer | tous - Viewer"),
    ] {
        admin
            .apply(&Change::Create {
                name: name.into(),
                scope: Scope::parse(scope).unwrap(),
                permissions: [Permission::BackupsRead].into(),
            })
            .await
            .unwrap();
        let k = kc.lock().unwrap();
        let g = k.groups.values().find(|g| g["name"] == name).unwrap();
        assert_eq!(g["attributes"]["perimetre"], json!([scope]));
    }
    let l = admin.list_groups().await.unwrap();
    assert_eq!(
        l.iter()
            .map(|g| g.scope.as_str().to_string())
            .collect::<BTreeSet<_>>(),
        BTreeSet::from(["losc".to_string(), "tous".to_string()])
    );
}

#[tokio::test]
async fn an_existing_default_group_only_gains_missing_roles_never_loses_any() {
    use deployer_application::access_sync::DefaultGroupAdmin;
    use deployer_domain::access::defaults::default_groups;
    let kc: S = Default::default();
    let base = serve(kc.clone()).await;
    let admin = HttpGroupAdmin::new(RolesConfig {
        base,
        realm: "r".into(),
        target_client_id: "deployer".into(),
        service_client_id: "svc".into(),
        service_secret: "s".into(),
    })
    .unwrap();
    let viewer = default_groups()
        .into_iter()
        .find(|g| g.key == "viewer")
        .unwrap();
    DefaultGroupAdmin::create(&admin, &viewer).await.unwrap();
    assert_eq!(
        admin.add_missing_roles(&viewer).await.unwrap(),
        0,
        "idempotent"
    );
    let id = {
        let mut k = kc.lock().unwrap();
        let id = k
            .groups
            .iter()
            .find(|(_, g)| g["name"] == "Deployer | Viewer")
            .unwrap()
            .0
            .clone();
        // profil d'une ancienne version : un rôle manque ; un rôle ajouté à la main doit rester
        k.roles.get_mut(&id).unwrap().remove("keycloak.read");
        k.roles
            .get_mut(&id)
            .unwrap()
            .insert("backups.operate".into());
        id
    };
    assert_eq!(admin.add_missing_roles(&viewer).await.unwrap(), 1);
    {
        let k = kc.lock().unwrap();
        assert!(
            k.roles[&id].contains("keycloak.read"),
            "rôle manquant ajouté"
        );
        assert!(
            k.roles[&id].contains("backups.operate"),
            "rôle manuel conservé"
        );
    }
    assert_eq!(admin.add_missing_roles(&viewer).await.unwrap(), 0);
}

#[tokio::test]
async fn profile_groups_gain_keycloak_read_once_and_custom_groups_are_untouched() {
    use deployer_application::access_sync::DefaultGroupAdmin;
    use deployer_domain::access::defaults::default_groups;
    let kc: S = Default::default();
    let base = serve(kc.clone()).await;
    let admin = HttpGroupAdmin::new(RolesConfig {
        base,
        realm: "r".into(),
        target_client_id: "deployer".into(),
        service_client_id: "svc".into(),
        service_secret: "s".into(),
    })
    .unwrap();
    let profiles = default_groups();
    let viewer = profiles.iter().find(|g| g.key == "viewer").unwrap();
    let mut without_kr = viewer.permissions.clone();
    without_kr.remove(&Permission::KeycloakRead);
    let mk = |name: &str, scope: &str, perms: BTreeSet<Permission>| {
        let admin = &admin;
        let (name, scope) = (name.to_string(), scope.to_string());
        async move {
            admin
                .apply(&Change::Create {
                    name,
                    scope: Scope::parse(&scope).unwrap(),
                    permissions: perms,
                })
                .await
                .unwrap();
        }
    };
    mk("Deployer | losc - Viewer", "losc", without_kr.clone()).await;
    mk("Deployer | losc - Perso", "losc", without_kr.clone()).await;
    let reduced: BTreeSet<_> = [Permission::BackupsRead].into();
    mk("Deployer | rcl - Viewer", "rcl", reduced).await;
    assert_eq!(admin.upgrade_profile_groups(&profiles).await.unwrap(), 1);
    {
        let k = kc.lock().unwrap();
        let roles = |n: &str| {
            let id = k.groups.iter().find(|(_, g)| g["name"] == n).unwrap().0;
            k.roles[id].clone()
        };
        assert!(roles("Deployer | losc - Viewer").contains("keycloak.read"));
        assert!(
            !roles("Deployer | losc - Perso").contains("keycloak.read"),
            "groupe personnalisé inchangé"
        );
        assert!(
            !roles("Deployer | rcl - Viewer").contains("keycloak.read"),
            "droits réduits volontairement : inchangé"
        );
    }
    // un administrateur retire ensuite le rôle : il n'est pas remis, et aucune écriture au second passage
    {
        let mut k = kc.lock().unwrap();
        let id = k
            .groups
            .iter()
            .find(|(_, g)| g["name"] == "Deployer | losc - Viewer")
            .unwrap()
            .0
            .clone();
        k.roles.get_mut(&id).unwrap().remove("keycloak.read");
    }
    assert_eq!(admin.upgrade_profile_groups(&profiles).await.unwrap(), 0);
}
