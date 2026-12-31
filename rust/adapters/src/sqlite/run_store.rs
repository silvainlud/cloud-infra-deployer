use super::{parse_ts, se, ts, SqliteDb};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_application::{AppError, RunStore};
use deployer_domain::{Report, Run, RunStatus, TraceEvent, Trigger};
use rusqlite::{params, Connection, OptionalExtension};

/// `RunStore` sur SQLite : une ligne par run, une ligne par trace, le rapport en JSON.
#[derive(Clone)]
pub struct SqliteRunStore {
    db: SqliteDb,
}

impl SqliteRunStore {
    pub fn new(db: SqliteDb) -> Self {
        Self { db }
    }
}

/// Énumération sérialisée en minuscules (`running`, `warn`…), identique au JSON historique.
fn enum_text<T: serde::Serialize>(v: &T) -> Result<String, AppError> {
    match serde_json::to_value(v).map_err(se)? {
        serde_json::Value::String(s) => Ok(s),
        other => Err(AppError::Store(format!("énumération inattendue : {other}"))),
    }
}

fn enum_from<T: serde::de::DeserializeOwned>(s: &str) -> Result<T, AppError> {
    serde_json::from_value(serde_json::Value::String(s.into())).map_err(se)
}

pub(crate) fn write_run(conn: &mut Connection, run: &Run, instance: &str) -> Result<(), AppError> {
    let tx = conn
        .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
        .map_err(se)?;
    // Un instantané « en cours » (battement tardif) n'écrase jamais un run déjà terminé, y compris par l'autre processus.
    if run.status == deployer_domain::RunStatus::Running {
        let status: Option<String> = tx
            .query_row("SELECT status FROM runs WHERE id = ?1", [&run.id], |r| {
                r.get(0)
            })
            .optional()
            .map_err(se)?;
        if status.is_some_and(|s| s != "running") {
            return Ok(());
        }
    }
    let report = run
        .report
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(se)?;
    let resume = run
        .resume
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(se)?;
    let task_params = (!run.params.is_null())
        .then(|| serde_json::to_string(&run.params))
        .transpose()
        .map_err(se)?;
    let impact = run
        .impact
        .as_ref()
        .map(serde_json::to_string)
        .transpose()
        .map_err(se)?;
    tx.execute(
        "INSERT INTO runs (id, pipeline, trigger_kind, trigger_actor, status, started_at, finished_at, report_json, instance, updated_at, params_json, resume_json, parent_id, impact_json)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
         ON CONFLICT (id) DO UPDATE SET pipeline = ?2, trigger_kind = ?3, trigger_actor = ?4, status = ?5,
             started_at = ?6, finished_at = ?7, report_json = ?8, instance = ?9, updated_at = ?10, params_json = ?11, resume_json = ?12, parent_id = ?13, impact_json = ?14",
        params![run.id, run.pipeline, run.trigger.kind, run.trigger.actor, enum_text(&run.status)?, ts(run.started_at), run.finished_at.map(ts), report, instance, ts(Utc::now()), task_params, resume, run.parent_id, impact],
    )
    .map_err(se)?;
    tx.execute("DELETE FROM run_events WHERE run_id = ?1", [&run.id])
        .map_err(se)?;
    {
        let mut ins = tx.prepare("INSERT INTO run_events (run_id, seq, at, level, step, message) VALUES (?1, ?2, ?3, ?4, ?5, ?6)").map_err(se)?;
        for (i, e) in run.events.iter().enumerate() {
            ins.execute(params![
                run.id,
                i as i64,
                ts(e.at),
                enum_text(&e.level)?,
                e.step,
                e.message
            ])
            .map_err(se)?;
        }
    }
    tx.commit().map_err(se)
}

fn read_events(conn: &Connection, id: &str) -> Result<Vec<TraceEvent>, AppError> {
    let mut st = conn
        .prepare("SELECT at, level, step, message FROM run_events WHERE run_id = ?1 ORDER BY seq")
        .map_err(se)?;
    let rows = st
        .query_map([id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })
        .map_err(se)?;
    let mut out = vec![];
    for row in rows {
        let (at, level, step, message) = row.map_err(se)?;
        out.push(TraceEvent {
            at: parse_ts(&at)?,
            level: enum_from(&level)?,
            step,
            message,
        });
    }
    Ok(out)
}

type RunRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
);

fn build_run(conn: &Connection, row: RunRow, now: DateTime<Utc>) -> Result<Run, AppError> {
    let (
        id,
        pipeline,
        kind,
        actor,
        status,
        started,
        finished,
        report,
        updated,
        task_params,
        resume,
        parent_id,
        impact,
    ) = row;
    let mut run = Run {
        events: read_events(conn, &id)?,
        id,
        pipeline,
        trigger: Trigger { kind, actor },
        status: enum_from(&status)?,
        started_at: parse_ts(&started)?,
        finished_at: finished.as_deref().map(parse_ts).transpose()?,
        report: report
            .map(|j| serde_json::from_str::<Report>(&j))
            .transpose()
            .map_err(se)?,
        params: task_params
            .map(|j| serde_json::from_str(&j))
            .transpose()
            .map_err(se)?
            .unwrap_or(serde_json::Value::Null),
        resume: resume
            .map(|j| serde_json::from_str::<deployer_domain::Resume>(&j))
            .transpose()
            .map_err(se)?,
        parent_id,
        // Illisible : impact inconnu, donc invisible des utilisateurs périmétrés (jamais élargi).
        impact: impact.and_then(|j| serde_json::from_str::<Vec<String>>(&j).ok()),
    };
    // Run « en cours » dont le processus propriétaire ne donne plus signe de vie : présenté comme interrompu, sans réécriture
    // (le propriétaire, s'il redémarre, l'enregistre lui-même via `recover_own`). Un run qui porte un point de reprise reste « en cours »
    // jusqu'à l'échéance de ce point : le service qui se redéploie n'a pas de signe de vie pendant son remplacement.
    if run.status == RunStatus::Running {
        let alive = updated
            .as_deref()
            .map(parse_ts)
            .transpose()?
            .unwrap_or(run.started_at);
        let waiting = run.resume.as_ref().is_some_and(|r| now < r.deadline);
        if !waiting && now - alive > chrono::Duration::seconds(super::STALE_AFTER_SECS) {
            run.status = RunStatus::Interrupted;
            run.finished_at = Some(alive);
            run.events.push(TraceEvent {
                at: alive,
                level: deployer_domain::Level::Error,
                step: "reprise".into(),
                message: super::INTERRUPTED_VIEW.into(),
            });
        }
    }
    Ok(run)
}

const COLUMNS: &str =
    "id, pipeline, trigger_kind, trigger_actor, status, started_at, finished_at, report_json, updated_at, params_json, resume_json, parent_id, impact_json";

fn map_row(r: &rusqlite::Row) -> rusqlite::Result<RunRow> {
    Ok((
        r.get(0)?,
        r.get(1)?,
        r.get(2)?,
        r.get(3)?,
        r.get(4)?,
        r.get(5)?,
        r.get(6)?,
        r.get(7)?,
        r.get(8)?,
        r.get(9)?,
        r.get(10)?,
        r.get(11)?,
        r.get(12)?,
    ))
}

#[async_trait]
impl RunStore for SqliteRunStore {
    async fn save(&self, run: &Run) -> Result<(), AppError> {
        let run = run.clone();
        let instance = self.db.instance().to_string();
        self.db.run(move |c| write_run(c, &run, &instance)).await
    }

    async fn get(&self, id: &str) -> Result<Option<Run>, AppError> {
        let id = id.to_string();
        self.db
            .run(move |c| {
                let row = c
                    .query_row(
                        &format!("SELECT {COLUMNS} FROM runs WHERE id = ?1"),
                        [&id],
                        map_row,
                    )
                    .optional()
                    .map_err(se)?;
                row.map(|r| build_run(c, r, Utc::now())).transpose()
            })
            .await
    }

    async fn resumable(&self) -> Result<Vec<Run>, AppError> {
        let instance = self.db.instance().to_string();
        self.db
            .run(move |c| {
                let rows: Vec<RunRow> = {
                    let mut st = c
                        .prepare(&format!(
                            "SELECT {COLUMNS} FROM runs WHERE status = 'running' AND resume_json IS NOT NULL AND instance = ?1 ORDER BY started_at"
                        ))
                        .map_err(se)?;
                    let it = st.query_map([&instance], map_row).map_err(se)?;
                    it.collect::<Result<_, _>>().map_err(se)?
                };
                let now = Utc::now();
                rows.into_iter().map(|r| build_run(c, r, now)).collect()
            })
            .await
    }

    async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError> {
        self.db
            .run(move |c| {
                let rows: Vec<RunRow> = {
                    let mut st = c
                        .prepare(&format!(
                            "SELECT {COLUMNS} FROM runs ORDER BY started_at DESC, id DESC LIMIT ?1"
                        ))
                        .map_err(se)?;
                    let it = st.query_map([limit as i64], map_row).map_err(se)?;
                    it.collect::<Result<_, _>>().map_err(se)?
                };
                let now = Utc::now();
                rows.into_iter().map(|r| build_run(c, r, now)).collect()
            })
            .await
    }
}
