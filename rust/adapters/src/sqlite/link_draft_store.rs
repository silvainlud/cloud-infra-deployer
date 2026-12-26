use super::{parse_ts, se, ts, SqliteDb};
use deployer_application::compliance::{LinkDraft, LinkDraftStore};
use deployer_application::AppError;

/// Brouillon des corrections `.coolify.yaml` (menu Conformité) dans la base partagée du deployer.
#[derive(Clone)]
pub struct SqliteLinkDraftStore {
    db: SqliteDb,
    /// Table du brouillon (noms fixes du code, jamais une saisie).
    table: &'static str,
}

impl SqliteLinkDraftStore {
    pub fn new(db: SqliteDb) -> Self {
        Self {
            db,
            table: "coolify_link_drafts",
        }
    }
    /// Brouillon des liens Keycloak (`keycloak.yaml`), même forme, autre table.
    pub fn keycloak(db: SqliteDb) -> Self {
        Self {
            db,
            table: "kc_lien_drafts",
        }
    }
}

fn lines(s: &str) -> Vec<String> {
    s.lines()
        .filter(|l| !l.is_empty())
        .map(String::from)
        .collect()
}

impl LinkDraftStore for SqliteLinkDraftStore {
    fn list(&self) -> Result<Vec<LinkDraft>, AppError> {
        let conn = self.db.lock();
        let mut st = conn
            .prepare(&format!("SELECT fichier, stacks, base, content, explications, decided_by, decided_at, pr_url FROM {} ORDER BY fichier", self.table))
            .map_err(se)?;
        let rows = st
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            })
            .map_err(se)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(se)?;
        rows.into_iter()
            .map(|(fichier, stacks, base, content, expl, by, at, pr_url)| {
                Ok(LinkDraft {
                    fichier,
                    stacks: lines(&stacks),
                    base,
                    content,
                    explications: lines(&expl),
                    by,
                    at: parse_ts(&at)?,
                    pr_url,
                })
            })
            .collect()
    }

    fn put(&self, d: &LinkDraft) -> Result<(), AppError> {
        self.db
            .lock()
            .execute(
                &format!("INSERT INTO {} (fichier, stacks, base, content, explications, decided_by, decided_at, pr_url)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, NULL)
                 ON CONFLICT (fichier) DO UPDATE SET stacks = ?2, base = ?3, content = ?4, explications = ?5, decided_by = ?6, decided_at = ?7, pr_url = NULL", self.table),
                rusqlite::params![d.fichier, d.stacks.join("\n"), d.base, d.content, d.explications.join("\n"), d.by, ts(d.at)],
            )
            .map(|_| ())
            .map_err(se)
    }

    fn remove(&self, fichier: &str) -> Result<(), AppError> {
        self.db
            .lock()
            .execute(
                &format!("DELETE FROM {} WHERE fichier = ?1", self.table),
                [fichier],
            )
            .map(|_| ())
            .map_err(se)
    }

    fn mark_proposed(&self, fichiers: &[String], pr_url: &str) -> Result<(), AppError> {
        let mut conn = self.db.lock();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(se)?;
        for f in fichiers {
            tx.execute(
                &format!("UPDATE {} SET pr_url = ?2 WHERE fichier = ?1", self.table),
                rusqlite::params![f, pr_url],
            )
            .map_err(se)?;
        }
        tx.commit().map_err(se)
    }
}
