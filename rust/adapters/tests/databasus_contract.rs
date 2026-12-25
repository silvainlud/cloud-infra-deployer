//! Contrat Databasus v3.86.0 (OpenAPI du tag) : la configuration de sauvegarde porte `storages: [{storageId}]` (obligatoire) et plus
//! `storageId`. Le faux serveur refuse l'ancien format comme le vrai (422) et renvoie `storages` avec l'état de synchronisation.

use axum::extract::{Json, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::Router;
use deployer_adapters::HttpDatabasus;
use deployer_application::backups::databasus::{BackupConfig, DatabasusPort};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};

type Store = Arc<Mutex<Value>>;

async fn read(State(s): State<Store>) -> Json<Value> {
    Json(s.lock().unwrap().clone())
}

async fn write(State(s): State<Store>, Json(b): Json<Value>) -> (StatusCode, Json<Value>) {
    let ok = b.get("storages").is_some_and(Value::is_array) && b.get("storageId").is_none();
    if !ok {
        return (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({"code": "validation_failed", "detail": "storages is required"})),
        );
    }
    let mut stored = b.clone();
    stored["databaseId"] = json!("db-1");
    stored["completedBackupCount"] = json!(0);
    stored["cleanup"] = json!({});
    stored["storages"] = json!(b["storages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| json!({"storageId": x["storageId"], "sync": {"storedBackupCount": 0, "pendingBackupCount": 0, "failingBackupCount": 0}}))
        .collect::<Vec<_>>());
    *s.lock().unwrap() = stored.clone();
    (StatusCode::OK, Json(stored))
}

async fn serve() -> (String, Store) {
    let store: Store = Arc::new(Mutex::new(json!({
        "databaseId": "db-1", "isBackupsEnabled": false, "encryption": "NONE", "completedBackupCount": 4, "cleanup": {},
        "settings": {}, "storages": [{"storageId": "s1", "sync": {}}, {"storageId": "copie", "sync": {}}]
    })));
    let app = Router::new()
        .route("/api/v1/backup-configs/db-1", get(read).put(write))
        .with_state(store.clone());
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, store)
}

#[tokio::test]
async fn the_backup_config_is_read_and_written_with_the_storages_list() {
    let (url, store) = serve().await;
    let c = HttpDatabasus::new(&url);
    let read = c.read_backup_config("db-1").await.unwrap();
    assert_eq!(read.storage_id.as_deref(), Some("s1"));
    assert_eq!(read.database_id, "db-1");
    let wanted = BackupConfig {
        is_backups_enabled: true,
        storage_id: Some("s2".into()),
        encryption: "ENCRYPTED".into(),
        ..Default::default()
    };
    let saved = c.save_backup_config("db-1", &wanted).await.unwrap();
    assert_eq!(saved.storage_id.as_deref(), Some("s2"));
    assert!(saved.is_backups_enabled);
    assert_eq!(
        store.lock().unwrap()["storages"],
        json!([{"storageId": "s2", "sync": {"storedBackupCount": 0, "pendingBackupCount": 0, "failingBackupCount": 0}}])
    );
    // Aucun stockage : liste vide, jamais `storageId: null`.
    let none = BackupConfig {
        encryption: "ENCRYPTED".into(),
        ..Default::default()
    };
    let saved = c.save_backup_config("db-1", &none).await.unwrap();
    assert_eq!(saved.storage_id, None);
}
