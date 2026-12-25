use super::{parse_ts, se, ts, SqliteDb};
use chrono::{DateTime, Utc};
use deployer_application::confirmations::{DraftStore, StoredDecision};
use deployer_application::AppError;
use deployer_domain::confirmations::Decision;

/// Brouillon des décisions de l'onglet « Confirmations » dans la base partagée du deployer.
#[derive(Clone)]
pub struct SqliteDraftStore {
    db: SqliteDb,
}

impl SqliteDraftStore {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

impl DraftStore for SqliteDraftStore {
    fn list(&self) -> Result<Vec<StoredDecision>, AppError> {
        let conn = self.db.lock();
        let mut st = conn
            .prepare(
                "SELECT item_id, file, decision, decided_by, decided_at, pr_url FROM confirmation_decisions ORDER BY file, item_id",
            )
            .map_err(se)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, Option<String>>(5)?,
                ))
            })
            .map_err(se)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(se)?;
        rows.into_iter()
            .map(|(item_id, file, d, decided_by, at, pr_url)| {
                Ok(StoredDecision {
                    item_id,
                    file,
                    decision: Decision::parse(&d)
                        .ok_or_else(|| se(format!("décision inconnue : {d}")))?,
                    decided_by,
                    decided_at: parse_ts(&at)?,
                    pr_url,
                })
            })
            .collect()
    }

    fn set(
        &self,
        item_id: &str,
        file: &str,
        decision: Option<Decision>,
        by: &str,
        at: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let conn = self.db.lock();
        match decision {
            None => conn
                .execute("DELETE FROM confirmation_decisions WHERE item_id = ?1", [item_id])
                .map(|_| ())
                .map_err(se),
            Some(d) => conn
                .execute(
                    "INSERT INTO confirmation_decisions (item_id, file, decision, decided_by, decided_at, pr_url) VALUES (?1, ?2, ?3, ?4, ?5, NULL)
                     ON CONFLICT (item_id) DO UPDATE SET file = ?2, decision = ?3, decided_by = ?4, decided_at = ?5, pr_url = NULL",
                    rusqlite::params![item_id, file, d.as_str(), by, ts(at)],
                )
                .map(|_| ())
                .map_err(se),
        }
    }

    fn mark_proposed(&self, item_ids: &[String], pr_url: &str) -> Result<(), AppError> {
        let mut conn = self.db.lock();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(se)?;
        for id in item_ids {
            tx.execute(
                "UPDATE confirmation_decisions SET pr_url = ?2 WHERE item_id = ?1",
                rusqlite::params![id, pr_url],
            )
            .map_err(se)?;
        }
        tx.commit().map_err(se)
    }
}
