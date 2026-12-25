//! Stockage SQLite : runs, traces, rapports et état d'idempotence du proxy de déploiement.
//!
//! Une seule connexion (WAL, clés étrangères, `busy_timeout`) protégée par un verrou ; les appels asynchrones passent par
//! `spawn_blocking`. Les migrations (`migrations/*.sql`) sont versionnées et appliquées au démarrage, chacune dans une transaction.

mod import;
mod operation_store;
mod run_store;
mod state_store;

pub use import::{import_json, ImportReport};
pub use operation_store::SqliteOperationStore;
pub use run_store::SqliteRunStore;
pub use state_store::SqliteDeployStateStore;

use chrono::{DateTime, SecondsFormat, Utc};
use deployer_application::AppError;
use rusqlite::Connection;
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard};

/// Migrations dans l'ordre ; le numéro est celui de `schema_migrations.version`.
const MIGRATIONS: &[(i64, &str, &str)] = &[
    (1, "runs", include_str!("../../migrations/0001_runs.sql")),
    (
        2,
        "imports",
        include_str!("../../migrations/0002_imports.sql"),
    ),
    (
        3,
        "operations",
        include_str!("../../migrations/0003_operations.sql"),
    ),
];

/// Nombre d'opérations gardées par type (les plus récentes).
pub const KEPT_OPERATIONS: i64 = 200;

/// Durée de conservation de l'état des déploiements.
pub const DEPLOY_STATE_RETENTION_HOURS: i64 = 24;

#[derive(Clone)]
pub struct SqliteDb {
    conn: Arc<Mutex<Connection>>,
}

pub(crate) fn se(e: impl std::fmt::Display) -> AppError {
    AppError::Store(e.to_string())
}

pub(crate) fn ts(t: DateTime<Utc>) -> String {
    t.to_rfc3339_opts(SecondsFormat::Nanos, true)
}

pub(crate) fn parse_ts(s: &str) -> Result<DateTime<Utc>, AppError> {
    DateTime::parse_from_rfc3339(s)
        .map(|d| d.with_timezone(&Utc))
        .map_err(se)
}

impl SqliteDb {
    /// Ouvre (et crée) la base, applique les pragmas puis les migrations.
    pub fn open(path: impl AsRef<Path>) -> Result<Self, AppError> {
        let path = path.as_ref();
        if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
            std::fs::create_dir_all(dir)
                .map_err(|e| AppError::Store(format!("{} : {e}", dir.display())))?;
        }
        let conn = Connection::open(path)
            .map_err(|e| AppError::Store(format!("{} : {e}", path.display())))?;
        Self::init(conn)
    }

    /// Base en mémoire (tests).
    pub fn open_in_memory() -> Result<Self, AppError> {
        Self::init(Connection::open_in_memory().map_err(se)?)
    }

    fn init(mut conn: Connection) -> Result<Self, AppError> {
        conn.busy_timeout(std::time::Duration::from_secs(5))
            .map_err(se)?;
        // `journal_mode` renvoie une ligne : lecture, pas exécution.
        conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))
            .map_err(se)?;
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;")
            .map_err(se)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
        })
    }

    /// Accès direct à la connexion pour les tests.
    #[doc(hidden)]
    pub fn lock_for_tests(&self) -> MutexGuard<'_, Connection> {
        self.lock()
    }

    pub(crate) fn lock(&self) -> MutexGuard<'_, Connection> {
        self.conn.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Exécute une fonction bloquante sur la connexion, hors du runtime asynchrone.
    pub(crate) async fn run<T: Send + 'static>(
        &self,
        f: impl FnOnce(&mut Connection) -> Result<T, AppError> + Send + 'static,
    ) -> Result<T, AppError> {
        let db = self.clone();
        tokio::task::spawn_blocking(move || f(&mut db.lock()))
            .await
            .map_err(se)?
    }

    /// Version du schéma appliquée.
    pub fn schema_version(&self) -> Result<i64, AppError> {
        current_version(&self.lock())
    }

    /// Supprime les runs plus vieux que `retention_days` (traces comprises) et l'état des déploiements de plus de 24 h.
    /// Renvoie le nombre de runs supprimés.
    pub fn purge(&self, now: DateTime<Utc>, retention_days: i64) -> Result<usize, AppError> {
        let conn = self.lock();
        let cutoff = ts(now - chrono::Duration::days(retention_days));
        let n = conn
            .execute("DELETE FROM runs WHERE started_at < ?1", [&cutoff])
            .map_err(se)?;
        let state_cutoff = ts(now - chrono::Duration::hours(DEPLOY_STATE_RETENTION_HOURS));
        conn.execute("DELETE FROM operations WHERE started_at < ?1", [&cutoff])
            .map_err(se)?;
        conn.execute(
            "DELETE FROM deploy_state WHERE updated_at < ?1",
            [&state_cutoff],
        )
        .map_err(se)?;
        Ok(n)
    }

    /// Copie cohérente de la base (`VACUUM INTO`) : à utiliser avant la sauvegarde de fichiers du volume.
    pub fn backup_to(&self, dest: impl AsRef<Path>) -> Result<(), AppError> {
        let dest = dest.as_ref();
        if dest.exists() {
            return Err(AppError::Store(format!("{} existe déjà", dest.display())));
        }
        self.lock()
            .execute("VACUUM INTO ?1", [dest.to_string_lossy().as_ref()])
            .map_err(se)?;
        Ok(())
    }
}

fn current_version(conn: &Connection) -> Result<i64, AppError> {
    let exists: bool = conn
        .query_row("SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'schema_migrations')", [], |r| r.get(0))
        .map_err(se)?;
    if !exists {
        return Ok(0);
    }
    conn.query_row(
        "SELECT COALESCE(MAX(version), 0) FROM schema_migrations",
        [],
        |r| r.get(0),
    )
    .map_err(se)
}

fn migrate(conn: &mut Connection) -> Result<(), AppError> {
    conn.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL) STRICT;").map_err(se)?;
    let current = current_version(conn)?;
    let known = MIGRATIONS.last().map_or(0, |m| m.0);
    if current > known {
        return Err(AppError::Store(format!("base de données en version {current}, plus récente que cette application (version {known}) : mettre l'application à jour")));
    }
    for (version, name, sql) in MIGRATIONS.iter().filter(|m| m.0 > current) {
        let tx = conn.transaction().map_err(se)?;
        tx.execute_batch(sql)
            .map_err(|e| AppError::Store(format!("migration {version} ({name}) : {e}")))?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![version, name, ts(Utc::now())],
        )
        .map_err(se)?;
        tx.commit().map_err(se)?;
        tracing::info!(version, name, "migration SQLite appliquée");
    }
    Ok(())
}
