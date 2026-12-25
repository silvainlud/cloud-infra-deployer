use super::{se, ts, SqliteDb};
use chrono::Utc;
use deployer_application::deploy::DeployStateStore;
use rusqlite::OptionalExtension;

/// État d'idempotence du proxy de déploiement : un document JSON, une ligne. Une erreur d'écriture n'interrompt pas le service.
#[derive(Clone)]
pub struct SqliteDeployStateStore {
    db: SqliteDb,
}

impl SqliteDeployStateStore {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

impl DeployStateStore for SqliteDeployStateStore {
    fn load(&self) -> Result<Option<String>, String> {
        self.db
            .lock()
            .query_row("SELECT json FROM deploy_state WHERE id = 1", [], |r| {
                r.get::<_, String>(0)
            })
            .optional()
            .map_err(|e| format!("lecture de l'état : {}", se(e)))
    }

    fn save(&self, json: &str) {
        let res = self.db.lock().execute(
            "INSERT INTO deploy_state (id, json, updated_at) VALUES (1, ?1, ?2) ON CONFLICT (id) DO UPDATE SET json = ?1, updated_at = ?2",
            rusqlite::params![json, ts(Utc::now())],
        );
        if let Err(e) = res {
            tracing::warn!(error = %e, "état des déploiements : écriture impossible");
        }
    }
}
