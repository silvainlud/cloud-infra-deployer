//! Stockage SQLite : runs, traces, rapports et état d'idempotence du proxy de déploiement.
//!
//! Une connexion par processus (WAL, clés étrangères, `busy_timeout` de 10 s) protégée par un verrou ; les appels asynchrones passent par
//! `spawn_blocking`. **Plusieurs processus** (l'interface et le proxy, deux stacks) peuvent ouvrir le même fichier : le mode WAL laisse
//! lire pendant qu'un autre écrit, les écritures sont des transactions courtes `IMMEDIATE` (jamais de montée de verrou lecture → écriture,
//! qui échouerait sans attendre) et le dossier ne doit jamais être monté en lecture seule (le WAL écrit `-shm`). Les migrations
//! (`migrations/*.sql`) sont versionnées et appliquées au démarrage dans une transaction `EXCLUSIVE` qui relit la version : si l'autre
//! processus migre en même temps, le second attend puis constate que tout est fait. Une base plus récente que le binaire est refusée.
//!
//! Chaque processus porte un nom d'instance (`ui`, `gateway`, `all` ou `DEPLOYER_INSTANCE`) écrit sur les lignes qu'il crée ; tant qu'il
//! vit, un battement (`spawn_heartbeat`) rafraîchit `updated_at` de ses lignes « en cours ». Une ligne en cours sans battement depuis
//! plus de `STALE_AFTER_SECS` est présentée « interrompue » par les lecteurs, sans être réécrite ; au démarrage, un processus ne
//! fait échouer que SES lignes (`recover_own`).

mod confirmation_store;
mod import;
mod kc_audit_store;
mod kc_plan_store;
mod link_draft_store;
mod logos_store;
mod operation_store;
mod run_store;
mod state_store;

pub use confirmation_store::SqliteDraftStore;
pub use import::{import_json, ImportReport};
pub use kc_audit_store::SqliteKcAudit;
pub use kc_plan_store::SqliteKcPlans;
pub use link_draft_store::SqliteLinkDraftStore;
pub use logos_store::SqliteLogos;
pub use operation_store::SqliteOperationStore;
pub use run_store::SqliteRunStore;
pub use state_store::SqliteDeployStateStore;

use chrono::{DateTime, SecondsFormat, Utc};
use deployer_application::AppError;
use rusqlite::{Connection, OptionalExtension};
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
    (
        4,
        "multiprocess",
        include_str!("../../migrations/0004_multiprocess.sql"),
    ),
    (
        5,
        "confirmations",
        include_str!("../../migrations/0005_confirmations.sql"),
    ),
    (
        6,
        "coolify_link_drafts",
        include_str!("../../migrations/0006_coolify_link_drafts.sql"),
    ),
    (
        7,
        "run_params",
        include_str!("../../migrations/0007_run_params.sql"),
    ),
    (
        8,
        "resume",
        include_str!("../../migrations/0008_resume.sql"),
    ),
    (
        9,
        "deploiement_unique",
        include_str!("../../migrations/0009_deploiement_unique.sql"),
    ),
    (
        10,
        "kc_liens",
        include_str!("../../migrations/0010_kc_liens.sql"),
    ),
    (
        11,
        "kc_lien_drafts",
        include_str!("../../migrations/0011_kc_lien_drafts.sql"),
    ),
    (
        12,
        "kc_audit",
        include_str!("../../migrations/0012_kc_audit.sql"),
    ),
    (
        13,
        "kc_plans",
        include_str!("../../migrations/0013_kc_plans.sql"),
    ),
    (
        14,
        "audit_domaine",
        include_str!("../../migrations/0014_audit_domaine.sql"),
    ),
    (
        15,
        "run_parent",
        include_str!("../../migrations/0015_run_parent.sql"),
    ),
    (
        16,
        "run_impact",
        include_str!("../../migrations/0016_run_impact.sql"),
    ),
    (
        17,
        "logos_publies",
        include_str!("../../migrations/0017_logos_publies.sql"),
    ),
    (
        18,
        "logos_systeme",
        include_str!("../../migrations/0018_logos_systeme.sql"),
    ),
];

/// Une ligne « en cours » sans signe de vie depuis cette durée est présentée comme interrompue.
pub const STALE_AFTER_SECS: i64 = 120;
/// Période du battement des lignes en cours du processus.
pub const HEARTBEAT_SECS: u64 = 20;
/// Texte ajouté à un run « en cours » dont le propriétaire ne donne plus signe de vie.
pub(crate) const INTERRUPTED_VIEW: &str =
    "interrompu : plus aucun signe de vie du service propriétaire depuis plus de 2 minutes";
/// Cause inscrite sur un run « en cours » retrouvé au démarrage sans point de reprise.
pub const RECOVERED_CAUSE: &str =
    "le service a redémarré (ou a été arrêté) pendant l'exécution, sans conclure la tâche";
/// Attente maximale d'un verrou SQLite tenu par l'autre processus.
const BUSY_TIMEOUT_SECS: u64 = 10;

/// Nombre d'opérations gardées par type (les plus récentes).
pub const KEPT_OPERATIONS: i64 = 200;

/// Durée de conservation de l'état des déploiements.
pub const DEPLOY_STATE_RETENTION_HOURS: i64 = 24;

#[derive(Clone)]
pub struct SqliteDb {
    conn: Arc<Mutex<Connection>>,
    instance: Arc<str>,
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
        conn.busy_timeout(std::time::Duration::from_secs(BUSY_TIMEOUT_SECS))
            .map_err(se)?;
        // `journal_mode` renvoie une ligne : lecture, pas exécution.
        // Le passage en WAL n'attend pas toujours le `busy_timeout` quand un autre processus ouvre la même base au même instant : on réessaie.
        let mut tries = 0;
        loop {
            match conn.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(())) {
                Ok(()) => break,
                Err(rusqlite::Error::SqliteFailure(e, _))
                    if e.code == rusqlite::ErrorCode::DatabaseBusy && tries < 100 =>
                {
                    tries += 1;
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => return Err(se(e)),
            }
        }
        conn.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;")
            .map_err(se)?;
        migrate(&mut conn)?;
        Ok(Self {
            conn: Arc::new(Mutex::new(conn)),
            instance: "default".into(),
        })
    }

    /// Nom de ce processus (écrit sur les lignes qu'il crée). À fixer avant tout autre usage.
    pub fn with_instance(mut self, name: impl AsRef<str>) -> Self {
        self.instance = name.as_ref().into();
        self
    }

    pub fn instance(&self) -> &str {
        &self.instance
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

    /// Rafraîchit le signe de vie des lignes « en cours » de CE processus (runs et opérations). Renvoie le nombre de lignes touchées.
    pub fn touch_alive(&self, now: DateTime<Utc>) -> Result<usize, AppError> {
        let conn = self.lock();
        let at = ts(now);
        let a = conn
            .execute(
                "UPDATE runs SET updated_at = ?1 WHERE status = 'running' AND instance = ?2",
                rusqlite::params![at, &*self.instance],
            )
            .map_err(se)?;
        let b = conn
            .execute(
                "UPDATE operations SET updated_at = ?1 WHERE instance = ?2 AND json_extract(json, '$.etat') = 'en_cours'",
                rusqlite::params![at, &*self.instance],
            )
            .map_err(se)?;
        Ok(a + b)
    }

    /// Battement périodique (`HEARTBEAT_SECS`) : tant que le processus vit, ses lignes « en cours » restent vivantes pour l'autre processus.
    pub fn spawn_heartbeat(&self) -> tokio::task::JoinHandle<()> {
        let db = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(std::time::Duration::from_secs(HEARTBEAT_SECS));
            loop {
                tick.tick().await;
                let d = db.clone();
                match tokio::task::spawn_blocking(move || d.touch_alive(Utc::now())).await {
                    Ok(Ok(_)) => {}
                    Ok(Err(e)) => tracing::warn!(erreur = %e, "battement SQLite impossible"),
                    Err(e) => tracing::warn!(erreur = %e, "battement SQLite interrompu"),
                }
            }
        })
    }

    /// Au démarrage : termine à l'état « interrompue » les runs « en cours » laissés par une exécution précédente de CE processus (même
    /// nom d'instance), avec la cause et un rapport. Les lignes de l'autre processus ne sont jamais touchées. Un run qui porte un point de
    /// reprise (redéploiement du deployer lui-même) reste « en cours » : [`SqliteRunStore::resumable`] le rend à la reprise.
    pub fn recover_own(&self, now: DateTime<Utc>) -> Result<usize, AppError> {
        let mut conn = self.lock();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(se)?;
        let rows: Vec<(String, String, Option<String>)> = {
            let mut st = tx
                .prepare("SELECT id, pipeline, report_json FROM runs WHERE status = 'running' AND instance = ?1 AND resume_json IS NULL")
                .map_err(se)?;
            let it = st
                .query_map([&*self.instance], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
                .map_err(se)?;
            it.collect::<Result<_, _>>().map_err(se)?
        };
        for (id, pipeline, report_json) in &rows {
            let seq: i64 = tx
                .query_row(
                    "SELECT COALESCE(MAX(seq) + 1, 0) FROM run_events WHERE run_id = ?1",
                    [id],
                    |r| r.get(0),
                )
                .map_err(se)?;
            tx.execute(
                "INSERT INTO run_events (run_id, seq, at, level, step, message) VALUES (?1, ?2, ?3, 'error', 'reprise', ?4)",
                rusqlite::params![id, seq, ts(now), RECOVERED_CAUSE],
            )
            .map_err(se)?;
            // Rapport : les étapes enregistrées avant la coupure sont gardées, le constat porte la cause.
            let mut report: deployer_domain::Report = report_json
                .as_deref()
                .and_then(|j| serde_json::from_str(j).ok())
                .unwrap_or_default();
            report.summary = format!("interrompue : {RECOVERED_CAUSE}");
            report.findings.push(deployer_domain::Finding::new(
                "tache-interrompue",
                deployer_domain::Severity::Error,
                pipeline.clone(),
                RECOVERED_CAUSE,
            ));
            tx.execute(
                "UPDATE runs SET status = 'interrupted', finished_at = ?2, updated_at = ?2, report_json = ?3 WHERE id = ?1",
                rusqlite::params![id, ts(now), serde_json::to_string(&report).map_err(se)?],
            )
            .map_err(se)?;
        }
        tx.commit().map_err(se)?;
        Ok(rows.len())
    }

    /// Verrou inter-processus à bail (`name` unique). `Ok(None)` : acquis ; `Ok(Some(instance))` : tenu par cette instance (autre
    /// processus, ou le même tant que le bail court). Un bail expiré (processus mort sans libération) se reprend.
    pub fn try_lock_named(
        &self,
        name: &str,
        holder: &str,
        ttl: chrono::Duration,
        now: DateTime<Utc>,
    ) -> Result<Option<String>, AppError> {
        let mut conn = self.lock();
        let tx = conn
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(se)?;
        let cur: Option<(String, String)> = tx
            .query_row(
                "SELECT instance, expires_at FROM locks WHERE name = ?1",
                [name],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()
            .map_err(se)?;
        if let Some((instance, exp)) = cur {
            if parse_ts(&exp)? > now {
                return Ok(Some(instance));
            }
        }
        tx.execute(
            "INSERT INTO locks (name, instance, holder, expires_at) VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT (name) DO UPDATE SET instance = ?2, holder = ?3, expires_at = ?4",
            rusqlite::params![name, &*self.instance, holder, ts(now + ttl)],
        )
        .map_err(se)?;
        tx.commit().map_err(se)?;
        Ok(None)
    }

    /// Libère le verrou s'il est encore tenu par `holder`.
    pub fn unlock_named(&self, name: &str, holder: &str) -> Result<(), AppError> {
        self.lock()
            .execute(
                "DELETE FROM locks WHERE name = ?1 AND holder = ?2",
                rusqlite::params![name, holder],
            )
            .map_err(se)?;
        Ok(())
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

fn too_new(current: i64, known: i64) -> AppError {
    AppError::Store(format!("base de données en version {current}, plus récente que cette application (version {known}) : mettre l'application à jour"))
}

fn migrate(conn: &mut Connection) -> Result<(), AppError> {
    let known = MIGRATIONS.last().map_or(0, |m| m.0);
    // Chemin rapide sans verrou d'écriture : base déjà à jour (ou trop récente).
    let current = current_version(conn)?;
    if current > known {
        return Err(too_new(current, known));
    }
    if current == known {
        return Ok(());
    }
    // Un seul processus migre à la fois ; la version est relue sous le verrou (l'autre a pu finir entre-temps).
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Exclusive)
        .map_err(se)?;
    tx.execute_batch("CREATE TABLE IF NOT EXISTS schema_migrations (version INTEGER PRIMARY KEY, name TEXT NOT NULL, applied_at TEXT NOT NULL) STRICT;").map_err(se)?;
    let current = current_version(&tx)?;
    if current > known {
        return Err(too_new(current, known));
    }
    for (version, name, sql) in MIGRATIONS.iter().filter(|m| m.0 > current) {
        tx.execute_batch(sql)
            .map_err(|e| AppError::Store(format!("migration {version} ({name}) : {e}")))?;
        tx.execute(
            "INSERT INTO schema_migrations (version, name, applied_at) VALUES (?1, ?2, ?3)",
            rusqlite::params![version, name, ts(Utc::now())],
        )
        .map_err(se)?;
        tracing::info!(version, name, "migration SQLite appliquée");
    }
    tx.commit().map_err(se)
}
