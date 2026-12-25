//! Les opérations du proxy GitHub (`/v1/traefik`, `/v1/crons`, `/v1/sauvegardes`) laissent aussi une exécution dans l'historique des
//! tâches : même liste, mêmes statuts, mêmes traces que les tâches lancées depuis l'interface. Le détail reste dans les vues
//! dédiées (Traefik, crons, sauvegardes) ; l'exécution porte le statut, les dates, les cibles et l'erreur, jamais de secret.
//!
//! Réalisé en décorant `OperationStore` : tous les gestionnaires persistent leurs opérations par `save`, donc chaque changement d'état
//! (début, fin, échec) met l'exécution à jour sans toucher aux gestionnaires.

use crate::operations::{OperationStore, KIND_BACKUPS, KIND_CRONS, KIND_TRAEFIK};
use crate::ports::RunStore;
use chrono::{DateTime, Utc};
use deployer_domain::{Level, Report, Run, RunStatus, StepReport, StepStatus, TraceEvent, Trigger};
use serde_json::Value;
use std::sync::Arc;

pub struct RunMirroredOperations {
    inner: Arc<dyn OperationStore>,
    runs: Arc<dyn RunStore>,
}

impl RunMirroredOperations {
    pub fn new(inner: Arc<dyn OperationStore>, runs: Arc<dyn RunStore>) -> Self {
        Self { inner, runs }
    }
}

fn pipeline_of(kind: &str, doc: &Value) -> Option<String> {
    Some(match kind {
        KIND_TRAEFIK => format!(
            "traefik-{}",
            doc["type"].as_str().unwrap_or("synchronisation")
        ),
        KIND_CRONS => "crons-synchronisation".into(),
        KIND_BACKUPS => "sauvegardes-synchronisation".into(),
        _ => return None,
    })
}

fn ts(doc: &Value, key: &str) -> Option<DateTime<Utc>> {
    doc[key]
        .as_str()
        .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
        .map(|d| d.with_timezone(&Utc))
}

/// Exécution correspondant à une opération persistée ; `None` pour un type qui n'est pas reflété ou un document illisible.
pub fn run_of_operation(kind: &str, id: &str, started: DateTime<Utc>, json: &str) -> Option<Run> {
    let doc: Value = serde_json::from_str(json).ok()?;
    let pipeline = pipeline_of(kind, &doc)?;
    let state = doc["etat"].as_str().unwrap_or("en_cours");
    let status = match state {
        "reussi" => RunStatus::Succeeded,
        "echec" => RunStatus::Failed,
        _ => RunStatus::Running,
    };
    let begin = ts(&doc, "debut").unwrap_or(started);
    let end = ts(&doc, "fin");
    let mut run = Run::new(
        format!("{pipeline}-{id}"),
        &pipeline,
        Trigger {
            kind: "github".into(),
            actor: "workflow GitHub".into(),
        },
        begin,
    );
    run.log(
        begin,
        Level::Info,
        "début",
        format!("opération {id} reçue du proxy de déploiement"),
    );
    if doc["dry_run"].as_bool() == Some(true) {
        run.log(begin, Level::Info, "début", "simulation (aucune écriture)");
    }
    let mut steps = vec![];
    if let Some(targets) = doc["cibles"].as_object() {
        for (name, t) in targets {
            let st = match t["etat"].as_str() {
                Some("reussi") => StepStatus::Ok,
                Some("echec") => StepStatus::Failed,
                _ => StepStatus::Warning,
            };
            let err = t["erreur"].as_str().unwrap_or("");
            if st == StepStatus::Failed {
                run.events.push(TraceEvent {
                    at: end.unwrap_or(begin),
                    level: Level::Error,
                    step: name.clone(),
                    message: format!("cible {name} : échec : {err}"),
                });
            }
            steps.push(StepReport {
                name: format!("cible {name}"),
                status: st,
                detail: if err.is_empty() {
                    t["etat"].as_str().unwrap_or("").into()
                } else {
                    err.into()
                },
                ..Default::default()
            });
        }
    }
    let error = doc["erreur"].as_str().unwrap_or("");
    if status == RunStatus::Running {
        return Some(run);
    }
    let at = end.unwrap_or(begin);
    let summary = if error.is_empty() {
        format!("opération {state}")
    } else {
        format!("opération {state} : {error}")
    };
    run.log(
        at,
        if status == RunStatus::Failed {
            Level::Error
        } else {
            Level::Info
        },
        "fin",
        summary.clone(),
    );
    run.finish(
        at,
        status,
        Report {
            summary,
            steps,
            findings: vec![],
            result: Value::Null,
        },
    );
    Some(run)
}

impl OperationStore for RunMirroredOperations {
    fn save(&self, kind: &str, id: &str, started: DateTime<Utc>, json: &str) {
        self.inner.save(kind, id, started, json);
        let Some(run) = run_of_operation(kind, id, started, json) else {
            return;
        };
        // Sans exécuteur en cours (test synchrone) le miroir est ignoré : l'opération elle-même est déjà enregistrée.
        let Ok(handle) = tokio::runtime::Handle::try_current() else {
            return;
        };
        let runs = self.runs.clone();
        handle.spawn(async move {
            if let Err(e) = runs.save(&run).await {
                tracing::warn!(error = %e, run = %run.id, "historique des tâches : opération non reflétée");
            }
        });
    }
    fn load(&self, kind: &str, limit: usize) -> Vec<String> {
        self.inner.load(kind, limit)
    }
    fn load_view(&self, kind: &str, limit: usize) -> Vec<String> {
        self.inner.load_view(kind, limit)
    }
    fn is_foreign(&self, kind: &str, id: &str) -> bool {
        self.inner.is_foreign(kind, id)
    }
    fn acquire(&self, name: &str, holder: &str, ttl_secs: i64) -> Result<(), String> {
        self.inner.acquire(name, holder, ttl_secs)
    }
    fn release(&self, name: &str, holder: &str) {
        self.inner.release(name, holder)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn now() -> DateTime<Utc> {
        Utc::now()
    }

    #[test]
    fn a_running_traefik_operation_is_a_running_task() {
        let json = format!(
            r#"{{"id":"t1","type":"synchronisation","etat":"en_cours","debut":"{}","cibles":{{"data2":{{"etat":"en_cours"}}}}}}"#,
            now().to_rfc3339()
        );
        let r = run_of_operation(KIND_TRAEFIK, "t1", now(), &json).unwrap();
        assert_eq!(r.id, "traefik-synchronisation-t1");
        assert_eq!(r.pipeline, "traefik-synchronisation");
        assert_eq!(r.status, RunStatus::Running);
        assert_eq!(r.trigger.kind, "github");
        assert!(r.report.is_none());
    }

    #[test]
    fn a_failed_operation_carries_the_error_and_each_target() {
        let json = format!(
            r#"{{"id":"c1","etat":"echec","dry_run":false,"debut":"{0}","fin":"{0}","erreur":"Healthchecks injoignable","cibles":{{}}}}"#,
            now().to_rfc3339()
        );
        let r = run_of_operation(KIND_CRONS, "c1", now(), &json).unwrap();
        assert_eq!(r.pipeline, "crons-synchronisation");
        assert_eq!(r.status, RunStatus::Failed);
        let rep = r.report.unwrap();
        assert!(rep.summary.contains("Healthchecks injoignable"));
        assert!(r.events.iter().any(|e| e.level == Level::Error));

        let json = format!(
            r#"{{"id":"t2","type":"restauration","etat":"echec","debut":"{0}","fin":"{0}","cibles":{{"data2":{{"etat":"echec","erreur":"disque plein"}}}}}}"#,
            now().to_rfc3339()
        );
        let r = run_of_operation(KIND_TRAEFIK, "t2", now(), &json).unwrap();
        assert_eq!(r.pipeline, "traefik-restauration");
        let rep = r.report.unwrap();
        assert_eq!(rep.steps[0].status, StepStatus::Failed);
        assert!(r.events.iter().any(|e| e.message.contains("disque plein")));
    }

    #[test]
    fn other_kinds_and_unreadable_documents_are_ignored() {
        assert!(run_of_operation("sauvegardes-ui", "x", now(), "{}").is_none());
        assert!(run_of_operation(KIND_BACKUPS, "x", now(), "pas du json").is_none());
        assert!(run_of_operation(KIND_BACKUPS, "x", now(), r#"{"etat":"reussi"}"#).is_some());
    }
}
