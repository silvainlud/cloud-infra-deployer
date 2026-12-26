use crate::pipelines::{Audience, PipelineRegistry, RunContext};
use crate::ports::{Clock, RunStore};
use crate::AppError;
use deployer_domain::deploy::Claims;
use deployer_domain::{Level, Report, Run, RunStatus, Severity, Trigger};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

/// Refus d'une demande de tâche, avant toute exécution.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskError {
    /// Aucune pipeline de cet identifiant (404).
    Unknown(String),
    /// La pipeline existe mais n'est pas lançable (409).
    NotLaunchable(String),
    /// Entrées refusées, une phrase par problème (422).
    Invalid(Vec<String>),
    /// La pipeline est déjà en cours (409).
    Busy(String),
    /// Impossible d'enregistrer la ligne d'exécution (500).
    Store(String),
    /// Le demandeur n'a pas le droit de lancer cette tâche (403) ; le message ne dit rien de la liste blanche.
    Forbidden(String),
    /// Limite de débit atteinte (429) : secondes avant de réessayer.
    RateLimited(u32),
}

impl std::fmt::Display for TaskError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unknown(p) => write!(f, "pipeline {p} inconnue"),
            Self::NotLaunchable(p) => {
                write!(f, "la pipeline {p} n'est pas lançable depuis l'interface")
            }
            Self::Invalid(m) => write!(f, "entrées invalides : {}", m.join(" ; ")),
            Self::Busy(p) => write!(f, "la pipeline {p} est déjà en cours"),
            Self::Store(m) => write!(f, "enregistrement impossible : {m}"),
            Self::Forbidden(m) => write!(f, "{m}"),
            Self::RateLimited(_) => write!(f, "limite de débit atteinte"),
        }
    }
}

impl From<TaskError> for AppError {
    fn from(e: TaskError) -> Self {
        match e {
            TaskError::Unknown(_) => AppError::NotFound(e.to_string()),
            TaskError::NotLaunchable(_) | TaskError::Busy(_) => AppError::Conflict(e.to_string()),
            TaskError::Invalid(_) => AppError::Other(e.to_string()),
            TaskError::Store(m) => AppError::Store(m),
            TaskError::Forbidden(_) | TaskError::RateLimited(_) => AppError::Other(e.to_string()),
        }
    }
}

/// Plafond de lignes parcourues par une recherche (la rétention de 90 jours reste en dessous pour l'usage normal).
const SEARCH_SCAN: usize = 10_000;

/// Critère de tri d'une recherche de tâches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RunSort {
    #[default]
    Start,
    End,
    Pipeline,
    Status,
}

/// Recherche de tâches (`GET /api/tasks`) : tous les critères renseignés se cumulent (ET) ; une liste (`pipelines`, `statuses`) est un OU.
#[derive(Debug, Clone, Default)]
pub struct RunQuery {
    pub pipelines: Vec<String>,
    /// Types de tâche écartés (par exemple les lectures périodiques de l'état courant, qui encombreraient un historique).
    pub exclude_pipelines: Vec<String>,
    pub statuses: Vec<RunStatus>,
    /// Entrée `ressource` de la tâche (alias de ressources.yaml, y compris `plan.ressource` des synchronisations de crons).
    pub resource: Option<String>,
    /// Type de déclencheur : `manual`, `github`, `webhook`…
    pub origin: Option<String>,
    pub actor: Option<String>,
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    pub sort: RunSort,
    pub ascending: bool,
    pub limit: usize,
    pub offset: usize,
}

/// Une page de résultats et le nombre total de tâches qui correspondent (avant pagination).
#[derive(Debug, Clone)]
pub struct RunPage {
    pub total: usize,
    pub items: Vec<Run>,
}

impl RunQuery {
    fn matches(&self, r: &Run) -> bool {
        let resource = || {
            r.params
                .get("ressource")
                .or_else(|| r.params.pointer("/plan/ressource"))
                .and_then(|v| v.as_str())
        };
        (self.pipelines.is_empty() || self.pipelines.contains(&r.pipeline))
            && !self.exclude_pipelines.contains(&r.pipeline)
            && (self.statuses.is_empty() || self.statuses.contains(&r.status))
            && self
                .resource
                .as_deref()
                .is_none_or(|x| resource() == Some(x))
            && self.origin.as_deref().is_none_or(|x| r.trigger.kind == x)
            && self.actor.as_deref().is_none_or(|x| r.trigger.actor == x)
            && self.since.is_none_or(|t| r.started_at >= t)
            && self.until.is_none_or(|t| r.started_at < t)
    }
}

/// Lancement et suivi des exécutions. Les runs en cours restent en mémoire (lecture en direct) puis sont persistés.
/// Exécution en cours (partagée avec ses observateurs) et sa clé d'exclusion.
type LiveRun = (Arc<Mutex<Run>>, String);

pub struct RunService {
    pipelines: PipelineRegistry,
    store: Arc<dyn RunStore>,
    clock: Arc<dyn Clock>,
    /// Exécutions en cours : la ligne et sa clé d'exclusion (voir `Pipeline::concurrency_key`).
    live: Mutex<HashMap<String, LiveRun>>,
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

    /// Pipelines que l'interface peut lancer, avec leurs entrées.
    pub fn pipelines(&self) -> Vec<deployer_domain::PipelineSpec> {
        self.pipelines.specs_for(Audience::Interface)
    }

    /// Pipelines que les workflows GitHub peuvent lancer, avec leurs entrées.
    pub fn github_pipelines(&self) -> Vec<deployer_domain::PipelineSpec> {
        self.pipelines.specs_for(Audience::Github)
    }

    /// Résultat d'une tâche tel que le voit le workflow qui l'a soumise (voir `Pipeline::result_for_caller`).
    pub fn result_for_caller(&self, run: &Run, claims: &Claims) -> Option<serde_json::Value> {
        self.pipelines
            .get(&run.pipeline)?
            .result_for_caller(run, claims)
    }

    /// Point d'entrée unique des tâches : le répartiteur choisit la pipeline, ses entrées sont validées, la ligne d'exécution est
    /// enregistrée, puis la pipeline part en arrière-plan. Renvoie l'identifiant dès que la ligne existe (le résultat se lit avec
    /// [`Self::get`]). Une seule exécution à la fois par pipeline.
    pub async fn submit(
        self: &Arc<Self>,
        pipeline_id: &str,
        trigger: Trigger,
        params: serde_json::Value,
    ) -> Result<String, TaskError> {
        self.dispatch(pipeline_id, trigger, None, params).await
    }

    /// Soumission par un workflow GitHub : les revendications du jeton (déjà vérifié) servent à l'admission de la pipeline.
    /// L'exécution est rattachée au dépôt appelant (déclencheur `github`, acteur = dépôt) : lui seul la relit.
    pub async fn submit_github(
        self: &Arc<Self>,
        pipeline_id: &str,
        claims: Claims,
        params: serde_json::Value,
    ) -> Result<String, TaskError> {
        let trigger = Trigger {
            kind: "github".into(),
            actor: claims.repository.clone(),
        };
        self.dispatch(pipeline_id, trigger, Some(claims), params)
            .await
    }

    async fn dispatch(
        self: &Arc<Self>,
        pipeline_id: &str,
        trigger: Trigger,
        claims: Option<Claims>,
        params: serde_json::Value,
    ) -> Result<String, TaskError> {
        // 1. répartition
        let pipeline = self
            .pipelines
            .get(pipeline_id)
            .ok_or_else(|| TaskError::Unknown(pipeline_id.into()))?;
        if !pipeline.spec().launchable {
            return Err(TaskError::NotLaunchable(pipeline_id.into()));
        }
        let expected = if claims.is_some() {
            Audience::Github
        } else {
            Audience::Interface
        };
        if pipeline.audience() != expected {
            return Err(TaskError::Forbidden(match expected {
                Audience::Github => {
                    "cette tâche n'est pas lançable depuis un workflow GitHub".into()
                }
                Audience::Interface => "cette tâche est réservée aux workflows GitHub".into(),
            }));
        }
        // 2. admission : droits, limite de débit, validation des entrées
        let params = pipeline.admit(claims.as_ref(), &params)?;
        let key = pipeline.concurrency_key(&params);
        // 3. ligne d'exécution
        let now = self.clock.now();
        let id = format!(
            "run-{}-{:03}",
            now.format("%Y%m%d-%H%M%S"),
            self.seq.fetch_add(1, Ordering::Relaxed) % 1000
        );
        let run = Arc::new(Mutex::new(
            Run::new(id.clone(), pipeline_id, trigger, now)
                .with_params(pipeline.stored_params(&params)),
        ));
        {
            let mut live = self.live.lock().unwrap();
            if live.values().any(|(_, k)| *k == key) {
                return Err(TaskError::Busy(key));
            }
            live.insert(id.clone(), (run.clone(), key));
        }
        // Run visible d'emblée dans la base partagée (tant que le signe de vie est rafraîchi, il est « en cours »).
        let first = run.lock().unwrap().clone();
        if let Err(e) = self.store.save(&first).await {
            self.live.lock().unwrap().remove(&id);
            return Err(TaskError::Store(e.to_string()));
        }
        // 4. exécution asynchrone
        let svc = self.clone();
        let ctx = RunContext {
            run: run.clone(),
            clock: self.clock.clone(),
            steps: Arc::new(Mutex::new(vec![])),
            params,
            claims,
        };
        tokio::spawn(async move {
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
                                result: serde_json::Value::Null,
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

    /// Attend la fin d'une tâche (au plus `timeout`) : pour les routes historiques qui répondaient d'un seul coup.
    /// Au délai, renvoie l'exécution telle qu'elle est (encore « en cours »).
    pub async fn wait_finished(
        &self,
        id: &str,
        timeout: std::time::Duration,
    ) -> Result<Run, AppError> {
        let deadline = tokio::time::Instant::now() + timeout;
        loop {
            let run = self.get(id).await?;
            if run.status != RunStatus::Running || tokio::time::Instant::now() >= deadline {
                return Ok(run);
            }
            tokio::time::sleep(std::time::Duration::from_millis(25)).await;
        }
    }

    /// La pipeline est une lecture seule que le rôle lecteur peut lancer.
    pub fn open_to_viewers(&self, pipeline: &str) -> bool {
        self.pipelines
            .get(pipeline)
            .is_some_and(|p| p.open_to_viewers())
    }

    pub async fn get(&self, id: &str) -> Result<Run, AppError> {
        if let Some((r, _)) = self.live.lock().unwrap().get(id) {
            return Ok(r.lock().unwrap().clone());
        }
        self.store
            .get(id)
            .await?
            .ok_or_else(|| AppError::NotFound(format!("run {id}")))
    }

    /// Recherche filtrée, triée et paginée (en mémoire sur les `SEARCH_SCAN` exécutions les plus récentes, en cours comprises).
    pub async fn search(&self, q: &RunQuery) -> Result<RunPage, AppError> {
        let mut found: Vec<Run> = self
            .list(SEARCH_SCAN)
            .await?
            .into_iter()
            .filter(|r| q.matches(r))
            .collect();
        let status_rank = |r: &Run| match r.status {
            RunStatus::Running => 0,
            RunStatus::Failed => 1,
            RunStatus::Succeeded => 2,
        };
        match q.sort {
            RunSort::Start => {
                found.sort_by(|a, b| (a.started_at, &a.id).cmp(&(b.started_at, &b.id)))
            }
            // Les tâches en cours (sans fin) passent après les terminées en ordre croissant.
            RunSort::End => found.sort_by(|a, b| {
                (a.finished_at.is_none(), a.finished_at, &a.id).cmp(&(
                    b.finished_at.is_none(),
                    b.finished_at,
                    &b.id,
                ))
            }),
            RunSort::Pipeline => found.sort_by(|a, b| {
                (&a.pipeline, a.started_at, &a.id).cmp(&(&b.pipeline, b.started_at, &b.id))
            }),
            RunSort::Status => found.sort_by(|a, b| {
                (status_rank(a), a.started_at, &a.id).cmp(&(status_rank(b), b.started_at, &b.id))
            }),
        }
        if !q.ascending {
            found.reverse();
        }
        let total = found.len();
        let items = found.into_iter().skip(q.offset).take(q.limit).collect();
        Ok(RunPage { total, items })
    }

    pub async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError> {
        let mut all: Vec<Run> = self
            .live
            .lock()
            .unwrap()
            .values()
            .map(|(r, _)| r.lock().unwrap().clone())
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
