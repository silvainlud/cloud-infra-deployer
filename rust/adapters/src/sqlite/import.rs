//! Importation unique des anciens fichiers JSON (`<dossier>/runs/*.json`, `<dossier>/etat.json`) à la première ouverture.
//! Idempotente : chaque source n'est importée qu'une fois (table `imports`), les fichiers ne sont ni modifiés ni supprimés.

use super::run_store::write_run;
use super::{se, ts, SqliteDb};
use chrono::Utc;
use deployer_application::AppError;
use deployer_domain::Run;
use std::path::Path;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct ImportReport {
    pub runs: usize,
    pub skipped: usize,
    pub state: bool,
}

fn done(db: &SqliteDb, source: &str) -> Result<bool, AppError> {
    db.lock()
        .query_row(
            "SELECT EXISTS (SELECT 1 FROM imports WHERE source = ?1)",
            [source],
            |r| r.get(0),
        )
        .map_err(se)
}

fn mark(db: &SqliteDb, source: &str, count: usize) -> Result<(), AppError> {
    db.lock()
        .execute(
            "INSERT OR IGNORE INTO imports (source, imported_at, count) VALUES (?1, ?2, ?3)",
            rusqlite::params![source, ts(Utc::now()), count as i64],
        )
        .map_err(se)?;
    Ok(())
}

/// Importe `<dir>/runs/*.json` (un run par fichier) et `<dir>/etat.json` s'ils existent et n'ont pas déjà été importés.
/// Un fichier illisible est ignoré (compté dans `skipped`). Un run déjà en base n'est pas écrasé.
pub fn import_json(db: &SqliteDb, dir: &Path) -> Result<ImportReport, AppError> {
    let mut report = ImportReport::default();
    let (runs_key, state_key) = (
        format!("runs-json:{}", dir.display()),
        format!("etat-json:{}", dir.display()),
    );
    let runs_dir = dir.join("runs");
    if runs_dir.is_dir() && !done(db, &runs_key)? {
        for entry in std::fs::read_dir(&runs_dir).map_err(se)? {
            let path = entry.map_err(se)?.path();
            if path.extension().is_none_or(|x| x != "json") {
                continue;
            }
            match std::fs::read(&path)
                .map_err(se)
                .and_then(|b| serde_json::from_slice::<Run>(&b).map_err(se))
            {
                Ok(run) => {
                    let exists: bool = db
                        .lock()
                        .query_row(
                            "SELECT EXISTS (SELECT 1 FROM runs WHERE id = ?1)",
                            [&run.id],
                            |r| r.get(0),
                        )
                        .map_err(se)?;
                    if !exists {
                        write_run(&mut db.lock(), &run, db.instance())?;
                        report.runs += 1;
                    }
                }
                Err(e) => {
                    tracing::warn!(file = %path.display(), error = %e, "run illisible ignoré à l'importation");
                    report.skipped += 1;
                }
            }
        }
        mark(db, &runs_key, report.runs)?;
    }
    let state = dir.join("etat.json");
    if state.is_file() && !done(db, &state_key)? {
        let json = std::fs::read_to_string(&state).map_err(se)?;
        serde_json::from_str::<serde_json::Value>(&json).map_err(se)?;
        db.lock()
            .execute(
                "INSERT OR IGNORE INTO deploy_state (id, json, updated_at) VALUES (1, ?1, ?2)",
                rusqlite::params![json, ts(Utc::now())],
            )
            .map_err(se)?;
        mark(db, &state_key, 1)?;
        report.state = true;
    }
    Ok(report)
}
