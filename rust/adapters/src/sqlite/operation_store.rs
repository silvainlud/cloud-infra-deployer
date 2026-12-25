use super::{se, ts, SqliteDb, KEPT_OPERATIONS};
use chrono::{DateTime, Utc};
use deployer_application::operations::OperationStore;

/// Opérations Traefik, crons et sauvegardes dans SQLite (rétention par `purge`, plafond par type).
#[derive(Clone)]
pub struct SqliteOperationStore {
    db: SqliteDb,
}

impl SqliteOperationStore {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

impl OperationStore for SqliteOperationStore {
    fn save(&self, kind: &str, id: &str, started: DateTime<Utc>, json: &str) {
        let conn = self.db.lock();
        let res = conn
            .execute(
                "INSERT INTO operations (kind, id, started_at, updated_at, json) VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (kind, id) DO UPDATE SET json = ?5, updated_at = ?4",
                rusqlite::params![kind, id, ts(started), ts(Utc::now()), json],
            )
            .and_then(|_| {
                conn.execute(
                    "DELETE FROM operations WHERE kind = ?1 AND id NOT IN
                     (SELECT id FROM operations WHERE kind = ?1 ORDER BY started_at DESC LIMIT ?2)",
                    rusqlite::params![kind, KEPT_OPERATIONS],
                )
            });
        if let Err(e) = res {
            tracing::warn!(erreur = %se(e), type_operation = kind, "opération : écriture impossible");
        }
    }

    fn load(&self, kind: &str, limit: usize) -> Vec<String> {
        let conn = self.db.lock();
        let r = conn
            .prepare(
                "SELECT json FROM operations WHERE kind = ?1 ORDER BY started_at DESC LIMIT ?2",
            )
            .and_then(|mut st| {
                st.query_map(rusqlite::params![kind, limit as i64], |r| {
                    r.get::<_, String>(0)
                })?
                .collect::<Result<Vec<_>, _>>()
            });
        r.unwrap_or_else(|e| {
            tracing::warn!(erreur = %se(e), type_operation = kind, "opérations : lecture impossible");
            vec![]
        })
    }
}
