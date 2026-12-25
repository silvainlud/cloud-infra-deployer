use crate::pipelines::{PipelineRegistry, RunContext};
use crate::ports::{Clock, RunStore};
use crate::AppError;
use deployer_domain::{Level, Report, Run, RunStatus, Severity, Trigger};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Lancement et suivi des exécutions. Les runs en cours restent en mémoire (lecture en direct) puis sont persistés.
pub struct RunService {
    pipelines: PipelineRegistry,
    store: Arc<dyn RunStore>,
    clock: Arc<dyn Clock>,
    live: Mutex<HashMap<String, Arc<Mutex<Run>>>>,
    seq: AtomicU64,
}

impl RunService {
    pub fn new(
        pipelines: PipelineRegistry,
        store: Arc<dyn RunStore>,
        clock: Arc<dyn Clock>,
    ) -> Arc<Self> {
        Arc::new(Self {
            pipelines,
            store,
            clock,
            live: Mutex::new(HashMap::new()),
            seq: AtomicU64::new(0),
        })
    }

    pub fn pipelines(&self) -> Vec<deployer_domain::PipelineSpec> {
        self.pipelines.specs()
    }

    /// Démarre la pipeline en arrière-plan ; une seule exécution à la fois par pipeline.
    pub fn launch(
        self: &Arc<Self>,
        pipeline_id: &str,
        trigger: Trigger,
    ) -> Result<String, AppError> {
        self.launch_with(pipeline_id, trigger, serde_json::Value::Null)
    }

    /// Comme `launch`, avec des paramètres lus par la pipeline (`RunContext::params`).
    pub fn launch_with(
        self: &Arc<Self>,
        pipeline_id: &str,
        trigger: Trigger,
        params: serde_json::Value,
    ) -> Result<String, AppError> {
        let pipeline = self
            .pipelines
            .get(pipeline_id)
            .ok_or_else(|| AppError::NotFound(format!("pipeline {pipeline_id}")))?;
        if !pipeline.spec().launchable {
            return Err(AppError::Conflict(format!(
                "la pipeline {pipeline_id} n'est pas lançable depuis l'interface"
            )));
        }
        let now = self.clock.now();
        let id = format!(
            "run-{}-{:03}",
            now.format("%Y%m%d-%H%M%S"),
            self.seq.fetch_add(1, Ordering::Relaxed) % 1000
        );
        let run = Arc::new(Mutex::new(Run::new(id.clone(), pipeline_id, trigger, now)));
        {
            let mut live = self.live.lock().unwrap();
            if live
                .values()
                .any(|r| r.lock().unwrap().pipeline == pipeline_id)
            {
                return Err(AppError::Conflict(format!(
                    "la pipeline {pipeline_id} est déjà en cours"
                )));
            }
            live.insert(id.clone(), run.clone());
        }
        let svc = self.clone();
        let ctx = RunContext {
            run: run.clone(),
            clock: self.clock.clone(),
            steps: Arc::new(Mutex::new(vec![])),
            params,
        };
        tokio::spawn(async move {
            // Run visible d'emblée dans la base partagée (l'autre processus le voit « en cours » tant que le signe de vie est rafraîchi).
            let first = run.lock().unwrap().clone();
            if let Err(e) = svc.store.save(&first).await {
                tracing::warn!(error = %e, run = %first.id, "enregistrement du début du run impossible");
            }
            let outcome = pipeline.execute(&ctx).await;
            let now = svc.clock.now();
            let snapshot = {
                let mut r = run.lock().unwrap();
                match outcome {
                    Ok(report) => {
                        let failed = report
                            .findings
                            .iter()
                            .any(|f| f.severity == Severity::Error);
                        r.log(
                            now,
                            if failed { Level::Error } else { Level::Info },
                            "fin",
                            report.summary.clone(),
                        );
                        r.finish(
                            now,
                            if failed {
                                RunStatus::Failed
                            } else {
                                RunStatus::Succeeded
                            },
                            report,
                        );
                    }
                    Err(e) => {
                        r.log(now, Level::Error, "fin", e.to_string());
                        let steps = ctx.steps.lock().unwrap().clone();
                        r.finish(
                            now,
                            RunStatus::Failed,
                            Report {
                                summary: format!("échec : {e}"),
                                steps,
                                findings: vec![],
                            },
                        );
                    }
                }
                r.clone()
            };
            if let Err(e) = svc.store.save(&snapshot).await {
                tracing::error!(error = %e, run = %snapshot.id, "enregistrement du run impossible");
            }
            svc.live.lock().unwrap().remove(&snapshot.id);
        });
        Ok(id)
    }

    pub async fn get(&self, id: &str) -> Result<Run, AppError> {
        if let Some(r) = self.live.lock().unwrap().get(id) {
            return Ok(r.lock().unwrap().clone());
        }
        self.store
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("run {id}")))
    }

    pub async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError> {
        let mut all: Vec<Run> = self
            .live
            .lock()
            .unwrap()
            .values()
            .map(|r| r.lock().unwrap().clone())
            .collect();
        for r in self.store.list(limit).await? {
            if !all.iter().any(|x| x.id == r.id) {
                all.push(r);
            }
        }
        all.sort_by_key(|r| std::cmp::Reverse(r.started_at));
        all.truncate(limit);
        Ok(all)
    }
}
