//! L'adaptateur d'administration des rôles contre un faux Keycloak local (aucun vrai Keycloak n'a été contacté).

use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_adapters::{HttpRoleAdmin, RolesConfig};
use deployer_application::access_sync::{LocalLock, RoleAdmin, RoleSync, SyncState};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::sync::{Arc, Mutex};

type Roles = Arc<Mutex<BTreeMap<String, Option<String>>>>;

fn authorized(h: &HeaderMap) -> bool {
    h.get("authorization").and_then(|v| v.to_str().ok()) == Some("Bearer jeton-test")
}

async fn serve(clients: Value, roles: Roles) -> String {
    let app = Router::new()
        .route(
            "/realms/r/protocol/openid-connect/token",
            post(|| async { Json(json!({"access_token": "jeton-test"})) }),
        )
        .route(
            "/admin/realms/r/clients",
            get(move |h: HeaderMap| {
                let c = clients.clone();
                async move {
                    if authorized(&h) { Ok(Json(c)) } else { Err(StatusCode::UNAUTHORIZED) }
                }
            }),
        )
        .route(
            "/admin/realms/r/clients/uuid-1/roles",
            get(|State(r): State<Roles>, h: HeaderMap, Query(q): Query<HashMap<String, String>>| async move {
                if !authorized(&h) { return Err(StatusCode::UNAUTHORIZED); }
                let first: usize = q.get("first").and_then(|v| v.parse().ok()).unwrap_or(0);
                let max: usize = q.get("max").and_then(|v| v.parse().ok()).unwrap_or(100);
                let all: Vec<Value> = r.lock().unwrap().iter().skip(first).take(max)
                    .map(|(n, d)| json!({"name": n, "description": d})).collect();
                Ok(Json(all))
            })
            .post(|State(r): State<Roles>, h: HeaderMap, Json(b): Json<Value>| async move {
                if !authorized(&h) { return StatusCode::UNAUTHORIZED; }
                r.lock().unwrap().insert(b["name"].as_str().unwrap().into(), b["description"].as_str().map(String::from));
                StatusCode::CREATED
            }),
        )
        .route(
            "/admin/realms/r/clients/uuid-1/roles/{name}",
            get(|State(r): State<Roles>, Path(n): Path<String>| async move {
                match r.lock().unwrap().get(&n) {
                    Some(d) => Ok(Json(json!({"id": "x", "name": n, "description": d, "attributes": {"garde": ["oui"]}}))),
                    None => Err(StatusCode::NOT_FOUND),
                }
            })
            .put(|State(r): State<Roles>, Path(n): Path<String>, Json(b): Json<Value>| async move {
                // l'adaptateur doit renvoyer la représentation lue (attributs conservés)
                assert_eq!(b["attributes"]["garde"][0], "oui");
                r.lock().unwrap().insert(n, b["description"].as_str().map(String::from));
                StatusCode::NO_CONTENT
            })
            .delete(|State(r): State<Roles>, Path(n): Path<String>| async move {
                r.lock().unwrap().remove(&n);
                StatusCode::NO_CONTENT
            }),
        )
        .with_state(roles);
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    base
}

fn cfg(base: String) -> RolesConfig {
    RolesConfig {
        base,
        realm: "r".into(),
        target_client_id: "deployer".into(),
        service_client_id: "deployer-droits".into(),
        service_secret: "secret-test".into(),
    }
}

#[tokio::test]
async fn sync_against_fake_keycloak_creates_updates_deletes_and_is_idempotent() {
    let roles: Roles = Arc::new(Mutex::new(BTreeMap::new()));
    roles.lock().unwrap().insert("obsolete.role".into(), None);
    roles
        .lock()
        .unwrap()
        .insert("diagram.read".into(), Some("ancienne description".into()));
    let base = serve(
        json!([{"id": "uuid-1", "clientId": "deployer"}]),
        roles.clone(),
    )
    .await;
    let admin = Arc::new(HttpRoleAdmin::new(cfg(base)).unwrap());
    let sync = RoleSync::new(admin, Arc::new(LocalLock::default()));
    let first = sync.run().await;
    assert!(
        matches!(first, SyncState::Synchronized { changes } if changes > 0),
        "{first:?}"
    );
    {
        let r = roles.lock().unwrap();
        assert!(!r.contains_key("obsolete.role"));
        assert!(r.contains_key("access.manage") && r.contains_key("deployer.catalogue.v1"));
        assert_ne!(r["diagram.read"].as_deref(), Some("ancienne description"));
    }
    assert_eq!(sync.run().await, SyncState::Synchronized { changes: 0 });
}

#[tokio::test]
async fn ambiguous_or_missing_target_client_refuses_everything() {
    for clients in [
        json!([]),
        json!([{"id": "a", "clientId": "deployer"}, {"id": "b", "clientId": "deployer"}]),
        json!([{"id": "a", "clientId": "deployer-autre"}]),
    ] {
        let base = serve(clients, Arc::new(Mutex::new(BTreeMap::new()))).await;
        let admin = HttpRoleAdmin::new(cfg(base)).unwrap();
        assert!(admin.verify_target().await.is_err());
        // sans cible vérifiée, aucune écriture n'est tentée
        assert!(admin.delete_role("x").await.is_err());
    }
}

#[test]
fn plain_http_is_only_accepted_on_loopback() {
    let mut c = cfg("http://auth.example.org".into());
    assert!(HttpRoleAdmin::new(c.clone()).is_err());
    c.base = "https://auth.example.org".into();
    assert!(HttpRoleAdmin::new(c).is_ok());
    assert!(!format!("{:?}", cfg("http://127.0.0.1:1".into())).contains("secret-test"));
}
