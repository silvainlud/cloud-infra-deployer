use crate::pipelines::{Audience, PipelineRegistry, RunContext};
use crate::ports::{Clock, RunStore};
use crate::AppError;
use deployer_domain::deploy::Claims;
use deployer_domain::{Level, Report, Run, RunStatus, Severity, StepReport, Trigger};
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
    /// Une tâche de même clé est déjà en cours (409) ; le message nomme la tâche détentrice.
    Busy(String),
    /// Une tâche en conflit déclaré est en cours (409 `en_conflit`) ; le message nomme la tâche en cause.
    Conflict(String),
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
            Self::Busy(m) | Self::Conflict(m) => write!(f, "{m}"),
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
            TaskError::NotLaunchable(_) | TaskError::Busy(_) | TaskError::Conflict(_) => {
                AppError::Conflict(e.to_string())
            }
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
    /// Tâches enfants d'une tâche donnée (son identifiant) ; sans ce critère, les tâches enfants sont masquées sauf `include_children`.
    pub parent: Option<String>,
    /// Inclut les tâches enfants dans la liste (masquées par défaut : seules les tâches racines apparaissent).
    pub include_children: bool,
    /// Recherche texte (sans casse) dans l'identifiant, le type, l'auteur, la ressource et le résumé de la tâche.
    pub text: Option<String>,
    pub since: Option<chrono::DateTime<chrono::Utc>>,
    pub until: Option<chrono::DateTime<chrono::Utc>>,
    pub sort: RunSort,
    pub ascending: bool,
    pub limit: usize,
    pub offset: usize,
    /// Visibilité par périmètre (appliquée avant le total et la pagination) ; `None` : aucune restriction (modèle historique).
    pub visibility: Option<RunVisibility>,
}

/// Tâches visibles pour un utilisateur (DROITS-PERIMETRES.md §5 « Exécutions ») : une tâche n'est visible que si **tous** ses
/// impacts sont autorisés ; une tâche globale ou d'impact inconnu ne l'est qu'avec `include_unscoped`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RunVisibility {
    /// Stacks principales autorisées ; `None` : toutes (`tous`), sous réserve d'un impact connu.
    pub allowed: Option<std::collections::BTreeSet<String>>,
    pub include_unscoped: bool,
}

impl RunVisibility {
    pub fn admits(&self, r: &Run) -> bool {
        match &r.impact {
            Some(impact) if !impact.is_empty() => match &self.allowed {
                None => true,
                Some(set) => impact.iter().all(|s| set.contains(s)),
            },
            _ => self.include_unscoped,
        }
    }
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
        let family = match (&self.parent, self.include_children) {
            (Some(parent), _) => r.parent_id.as_deref() == Some(parent.as_str()),
            (None, true) => true,
            (None, false) => r.parent_id.is_none(),
        };
        family
            && self.visibility.as_ref().is_none_or(|v| v.admits(r))
            && (self.pipelines.is_empty() || self.pipelines.contains(&r.pipeline))
            && !self.exclude_pipelines.contains(&r.pipeline)
            && (self.statuses.is_empty() || self.statuses.contains(&r.status))
            && self
                .resource
                .as_deref()
                .is_none_or(|x| resource() == Some(x))
            && self.origin.as_deref().is_none_or(|x| r.trigger.kind == x)
            && self.actor.as_deref().is_none_or(|x| r.trigger.actor == x)
            && self.text.as_deref().is_none_or(|t| {
                let t = t.to_lowercase();
                [
                    r.id.as_str(),
                    r.pipeline.as_str(),
                    r.trigger.actor.as_str(),
                    resource().unwrap_or(""),
                    r.report.as_ref().map_or("", |x| x.summary.as_str()),
                ]
                .iter()
                .any(|f| f.to_lowercase().contains(&t))
            })
            && self.since.is_none_or(|t| r.started_at >= t)
            && self.until.is_none_or(|t| r.started_at < t)
    }
}

/// Lancement et suivi des exécutions. Les runs en cours restent en mémoire (lecture en direct) puis sont persistés.
/// Exécution en cours (partagée avec ses observateurs) et sa clé d'exclusion.
struct LiveRun {
    run: Arc<Mutex<Run>>,
    key: String,
    /// Pipeline, familles et conflits déclarés (voir `Pipeline::conflicts_with`) : lus dans les deux sens à chaque soumission.
    pipeline: String,
    families: Vec<String>,
    conflicts: Vec<String>,
    steps: Arc<Mutex<Vec<StepReport>>>,
    /// Arrête l'exécution en cours (débloquer une ressource interrompt la tâche qui la détient).
    abort: Option<tokio::task::AbortHandle>,
}

type FinishedObserver = Arc<dyn Fn(&Run, bool) + Send + Sync>;

pub struct RunService {
    pipelines: PipelineRegistry,
    store: Arc<dyn RunStore>,
    clock: Arc<dyn Clock>,
    /// Exécutions en cours : la ligne et sa clé d'exclusion (voir `Pipeline::concurrency_key`).
    live: Mutex<HashMap<String, LiveRun>>,
    seq: AtomicU64,
    finished_observer: Mutex<Option<FinishedObserver>>,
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
            finished_observer: Mutex::new(None),
        })
    }

    /// Observe les fins de tâches, y compris les échecs et interruptions.
    pub fn observe_finished(&self, observer: FinishedObserver) {
        *self.finished_observer.lock().unwrap() = Some(observer);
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

    /// Vérifie les entrées d'une action critique avant de construire une intention, sans créer de tâche.
    pub fn preparer_action_step_up(
        &self,
        pipeline_id: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, TaskError> {
        use deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE;
        use deployer_domain::keycloak::PIPELINE_APPLICATION;
        if !matches!(
            pipeline_id,
            PIPELINE_CLUSTER_REDEMARRAGE | PIPELINE_APPLICATION
        ) {
            return Err(TaskError::Forbidden(
                "cette action ne relève pas du step-up".into(),
            ));
        }
        let pipeline = self
            .pipelines
            .get(pipeline_id)
            .ok_or_else(|| TaskError::Unknown(pipeline_id.into()))?;
        if !pipeline.spec().launchable || !pipeline.audience().serves(Audience::Interface) {
            return Err(TaskError::NotLaunchable(pipeline_id.into()));
        }
        let params = pipeline.admit(None, params)?;
        if pipeline_id == PIPELINE_CLUSTER_REDEMARRAGE
            && params.get("apercu").and_then(serde_json::Value::as_bool) == Some(true)
        {
            return Err(TaskError::Forbidden(
                "un aperçu ne nécessite pas de step-up".into(),
            ));
        }
        Ok(params)
    }

    /// Prépare les paramètres liés à l'intention ; le mot est vérifié lors de la soumission finale.
    pub fn preparer_intention_step_up(
        &self,
        pipeline_id: &str,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, TaskError> {
        let mut params = params.clone();
        if pipeline_id == deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE {
            if let Some(objet) = params.as_object_mut() {
                objet.entry("confirmation").or_insert_with(|| {
                    serde_json::json!(deployer_domain::cluster::mot_de_confirmation())
                });
            }
        }
        let mut params = self.preparer_action_step_up(pipeline_id, &params)?;
        if pipeline_id == deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE {
            if let Some(objet) = params.as_object_mut() {
                objet.remove("confirmation");
            }
        }
        Ok(params)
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
        self.dispatch(pipeline_id, trigger, None, params, None, None, None)
            .await
    }

    /// Comme `submit`, en enregistrant l'impact (stacks principales) fixé à l'admission pour le filtrage par périmètre.
    pub async fn submit_scoped(
        self: &Arc<Self>,
        pipeline_id: &str,
        trigger: Trigger,
        params: serde_json::Value,
        impact: Option<Vec<String>>,
    ) -> Result<String, TaskError> {
        self.dispatch(pipeline_id, trigger, None, params, None, None, impact)
            .await
    }

    /// Lance une tâche enfant d'une tâche en cours : elle porte l'identifiant de son parent (liste, flux et en-tête de la tâche).
    pub async fn submit_child(
        self: &Arc<Self>,
        parent_id: &str,
        pipeline_id: &str,
        trigger: Trigger,
        params: serde_json::Value,
    ) -> Result<String, TaskError> {
        self.dispatch(
            pipeline_id,
            trigger,
            None,
            params,
            None,
            Some(parent_id.to_string()),
            None,
        )
        .await
    }

    /// Soumet un redémarrage d'interface avec un instantané conservé côté serveur.
    /// L'appelant doit avoir vérifié l'autorisation associée à cet instantané.
    pub async fn submit_cluster_avec_snapshot(
        self: &Arc<Self>,
        trigger: Trigger,
        params: serde_json::Value,
        snapshot: crate::cluster::SnapshotRedemarrage,
    ) -> Result<String, TaskError> {
        self.submit_cluster_scoped(trigger, params, snapshot, None)
            .await
    }

    /// Comme `submit_cluster_avec_snapshot`, en enregistrant l'impact (stacks du cluster) pour le filtrage des exécutions par périmètre.
    pub async fn submit_cluster_scoped(
        self: &Arc<Self>,
        trigger: Trigger,
        params: serde_json::Value,
        snapshot: crate::cluster::SnapshotRedemarrage,
        impact: Option<Vec<String>>,
    ) -> Result<String, TaskError> {
        self.dispatch(
            deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE,
            trigger,
            None,
            params,
            Some(snapshot),
            None,
            impact,
        )
        .await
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
        self.dispatch(pipeline_id, trigger, Some(claims), params, None, None, None)
            .await
    }

    #[allow(clippy::too_many_arguments)]
    async fn dispatch(
        self: &Arc<Self>,
        pipeline_id: &str,
        trigger: Trigger,
        claims: Option<Claims>,
        params: serde_json::Value,
        cluster_snapshot: Option<crate::cluster::SnapshotRedemarrage>,
        parent_id: Option<String>,
        impact: Option<Vec<String>>,
    ) -> Result<String, TaskError> {
        // Une tâche enfant hérite de l'impact de sa tâche parente (jamais d'un impact plus large ni inconnu).
        let impact = impact.or_else(|| {
            let parent = parent_id.as_deref()?;
            self.live
                .lock()
                .unwrap()
                .get(parent)
                .and_then(|l| l.run.lock().unwrap().impact.clone())
        });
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
        if !pipeline.audience().serves(expected) {
            return Err(TaskError::Forbidden(match expected {
                Audience::Github => {
                    "cette tâche n'est pas lançable depuis un workflow GitHub".into()
                }
                Audience::Interface | Audience::Both => {
                    "cette tâche est réservée aux workflows GitHub".into()
                }
            }));
        }
        // 2. admission : droits, limite de débit, validation des entrées
        let params = pipeline.admit(claims.as_ref(), &params)?;
        let key = pipeline.concurrency_key(&params);
        let families = pipeline.families();
        let conflicts = if let Some(snapshot) = &cluster_snapshot {
            let def = snapshot.definition();
            let groupes = crate::cluster::Demande::depuis(&params)
                .map_err(|e| TaskError::Invalid(vec![e]))?
                .groupes_optionnels;
            deployer_domain::cluster::conflits_du_cluster(def, def.groupes_a_impact(&groupes))
        } else {
            pipeline.conflicts_with(&params)
        };
        // 3. ligne d'exécution
        let now = self.clock.now();
        let id = format!(
            "run-{}-{:03}",
            now.format("%Y%m%d-%H%M%S"),
            self.seq.fetch_add(1, Ordering::Relaxed) % 1000
        );
        let run = Arc::new(Mutex::new(
            Run::new(id.clone(), pipeline_id, trigger, now)
                .with_params(pipeline.stored_params(&params))
                .with_parent(parent_id)
                .with_impact(impact),
        ));
        {
            let mut live = self.live.lock().unwrap();
            if let Some(h) = live.values().find(|l| l.key == key) {
                let r = h.run.lock().unwrap();
                return Err(TaskError::Busy(format!(
                    "la tâche {key} est déjà en cours : {} ({}), lancée par {} à {}. Voir /runs/{}",
                    r.id,
                    r.pipeline,
                    r.trigger.actor,
                    r.started_at.format("%H:%M:%S UTC"),
                    r.id
                )));
            }
            if let Some(h) = live.values().find(|l| {
                deployer_domain::cluster::en_conflit(&conflicts, &l.pipeline, &l.families)
                    || deployer_domain::cluster::en_conflit(&l.conflicts, pipeline_id, &families)
            }) {
                let r = h.run.lock().unwrap();
                return Err(TaskError::Conflict(format!(
                    "la tâche {} est en conflit avec la tâche en cours {} ({}), lancée par {} à {}. Voir /runs/{}",
                    pipeline_id,
                    r.id,
                    r.pipeline,
                    r.trigger.actor,
                    r.started_at.format("%H:%M:%S UTC"),
                    r.id
                )));
            }
            live.insert(
                id.clone(),
                LiveRun {
                    run: run.clone(),
                    key,
                    pipeline: pipeline_id.to_string(),
                    families,
                    conflicts,
                    steps: Arc::new(Mutex::new(vec![])),
                    abort: None,
                },
            );
        }
        // Run visible d'emblée dans la base partagée (tant que le signe de vie est rafraîchi, il est « en cours »).
        let first = run.lock().unwrap().clone();
        if let Err(e) = self.store.save(&first).await {
            self.live.lock().unwrap().remove(&id);
            return Err(TaskError::Store(e.to_string()));
        }
        // 4. exécution asynchrone
        let steps = self.live.lock().unwrap()[&id].steps.clone();
        let ctx = RunContext {
            run: run.clone(),
            clock: self.clock.clone(),
            steps,
            params,
            cluster_snapshot,
            claims,
            store: self.store.clone(),
            control: self.clone(),
        };
        let svc = self.clone();
        let handle = tokio::spawn(async move {
            let outcome = pipeline.execute(&ctx).await;
            svc.conclude(&run, &ctx, outcome).await;
        });
        if let Some(l) = self.live.lock().unwrap().get_mut(&id) {
            l.abort = Some(handle.abort_handle());
        }
        Ok(id)
    }

    /// Termine l'exécution d'après le résultat de la pipeline (ou de sa reprise), l'enregistre et libère sa clé d'exclusion.
    async fn conclude(
        &self,
        run: &Arc<Mutex<Run>>,
        ctx: &RunContext,
        outcome: Result<Report, AppError>,
    ) {
        let now = self.clock.now();
        let snapshot = {
            let mut r = run.lock().unwrap();
            // Déjà conclue (arrêt propre du service qui l'a marquée interrompue) : rien à écraser.
            if r.status != RunStatus::Running {
                r.clone()
            } else {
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
            }
        };
        if let Err(e) = self.store.save(&snapshot).await {
            tracing::error!(error = %e, run = %snapshot.id, "enregistrement du run impossible");
        }
        self.live.lock().unwrap().remove(&snapshot.id);
        self.released(&snapshot);
    }

    /// Une tâche est terminée : sa pipeline libère ce qu'elle détenait (verrou de ressource).
    fn released(&self, run: &Run) {
        if run.status != RunStatus::Running {
            if let Some(p) = self.pipelines.get(&run.pipeline) {
                p.on_finished(run);
                let observer = self.finished_observer.lock().unwrap().clone();
                if let Some(observer) = observer {
                    observer(run, p.spec().read_only);
                }
            }
        }
    }

    /// Reprise au démarrage : les tâches « en cours » de ce processus qui portent un point de reprise (le deployer qui se redéploie
    /// lui-même) sont remises en exécution, chacune par `Pipeline::resume`. Les clés d'exclusion sont reprises tout de suite (aucune
    /// nouvelle tâche ne peut doubler un déploiement en cours de reprise), la reprise elle-même tourne en arrière-plan. Renvoie le nombre
    /// de tâches reprises (leurs points de reprise).
    pub async fn resume_pending(
        self: &Arc<Self>,
    ) -> Result<Vec<deployer_domain::Resume>, AppError> {
        let mut resumed = vec![];
        for stored in self.store.resumable().await? {
            let Some(point) = stored.resume.clone() else {
                continue;
            };
            let id = stored.id.clone();
            let Some(pipeline) = self.pipelines.get(&stored.pipeline) else {
                self.interrupt_stored(
                    stored,
                    &format!(
                        "reprise impossible : la tâche {} n'existe plus dans cette version du service",
                        id
                    ),
                )
                .await;
                continue;
            };
            let key = pipeline.concurrency_key(&stored.params);
            let params = stored.params.clone();
            let steps: Vec<StepReport> = stored
                .report
                .as_ref()
                .map(|r| r.steps.clone())
                .unwrap_or_default();
            let steps = Arc::new(Mutex::new(steps));
            let run = Arc::new(Mutex::new(stored));
            self.live.lock().unwrap().insert(
                id.clone(),
                LiveRun {
                    run: run.clone(),
                    key,
                    pipeline: pipeline.spec().id,
                    families: pipeline.families(),
                    conflicts: pipeline.conflicts_with(&params),
                    steps: steps.clone(),
                    abort: None,
                },
            );
            let ctx = RunContext {
                run: run.clone(),
                clock: self.clock.clone(),
                steps,
                params,
                cluster_snapshot: None,
                claims: None,
                store: self.store.clone(),
                control: self.clone(),
            };
            ctx.log(
                Level::Info,
                "Reprise",
                format!(
                    "reprise au démarrage du service : point de reprise « {} » ({} {}, version attendue « {} »)",
                    point.step, point.kind, point.resource, point.expected_version
                ),
            );
            resumed.push(point.clone());
            let svc = self.clone();
            let handle = tokio::spawn(async move {
                let outcome = pipeline.resume(&ctx, &point).await;
                svc.conclude(&run, &ctx, outcome).await;
            });
            if let Some(l) = self.live.lock().unwrap().get_mut(&id) {
                l.abort = Some(handle.abort_handle());
            }
        }
        Ok(resumed)
    }

    async fn interrupt_stored(&self, mut run: Run, cause: &str) {
        run.interrupt(self.clock.now(), cause);
        if let Err(e) = self.store.save(&run).await {
            tracing::error!(error = %e, run = %run.id, "enregistrement du run impossible");
        }
        self.released(&run);
    }

    /// Arrêt propre du service (SIGTERM, Ctrl-C) : les tâches encore en cours passent à « interrompue » avec la cause, sauf celles qui ont
    /// posé un point de reprise (elles sont reprises au démarrage suivant). Renvoie le nombre de tâches interrompues.
    pub async fn interrupt_running(&self, cause: &str) -> usize {
        let now = self.clock.now();
        let mut snapshots = vec![];
        {
            let live = self.live.lock().unwrap();
            for l in live.values() {
                let (run, steps) = (&l.run, &l.steps);
                let mut r = run.lock().unwrap();
                if r.status != RunStatus::Running || r.resume.is_some() {
                    continue;
                }
                r.report = Some(Report {
                    steps: steps.lock().unwrap().clone(),
                    ..Report::default()
                });
                r.interrupt(now, cause);
                snapshots.push(r.clone());
            }
        }
        for s in &snapshots {
            if let Err(e) = self.store.save(s).await {
                tracing::error!(error = %e, run = %s.id, "enregistrement du run interrompu impossible");
            }
            self.released(s);
        }
        snapshots.len()
    }

    /// Enregistre périodiquement un instantané des exécutions en cours (traces et étapes déjà écrites) : après un arrêt brutal, la tâche
    /// interrompue garde ses traces jusqu'à la dernière période.
    pub fn spawn_snapshots(
        self: &Arc<Self>,
        every: std::time::Duration,
    ) -> tokio::task::JoinHandle<()> {
        let svc = self.clone();
        tokio::spawn(async move {
            let mut tick = tokio::time::interval(every);
            loop {
                tick.tick().await;
                let snaps: Vec<Run> = {
                    let live = svc.live.lock().unwrap();
                    live.values()
                        .filter_map(|l| {
                            let (run, steps) = (&l.run, &l.steps);
                            let r = run.lock().unwrap();
                            (r.status == RunStatus::Running).then(|| {
                                let mut s = r.clone();
                                s.report = Some(Report {
                                    summary: "en cours".into(),
                                    steps: steps.lock().unwrap().clone(),
                                    ..Report::default()
                                });
                                s
                            })
                        })
                        .collect()
                };
                for s in snaps {
                    if let Err(e) = svc.store.save(&s).await {
                        tracing::warn!(error = %e, run = %s.id, "instantané du run impossible");
                    }
                }
            }
        })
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
        if let Some(l) = self.live.lock().unwrap().get(id) {
            return Ok(l.run.lock().unwrap().clone());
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
            RunStatus::Failed | RunStatus::Interrupted => 1,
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
            .map(|l| l.run.lock().unwrap().clone())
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

#[async_trait::async_trait]
impl crate::pipelines::RunControl for RunService {
    /// Interrompt la tâche `id` à la main (débloquer une ressource) : son exécution est arrêtée, elle passe à « interrompue » avec la
    /// cause, sa clé d'exclusion est libérée et sa pipeline libère ce qu'elle détenait. `false` si elle n'est plus en cours.
    async fn interrupt_run(&self, id: &str, cause: &str) -> bool {
        let now = self.clock.now();
        let live = self.live.lock().unwrap().remove(id);
        let snapshot = if let Some(l) = live {
            if let Some(a) = &l.abort {
                a.abort();
            }
            let mut r = l.run.lock().unwrap();
            if r.status != RunStatus::Running {
                return false;
            }
            r.report = Some(Report {
                steps: l.steps.lock().unwrap().clone(),
                ..Report::default()
            });
            r.interrupt(now, cause);
            r.clone()
        } else {
            match self.store.get(id).await {
                Ok(Some(mut r)) if r.status == RunStatus::Running => {
                    r.interrupt(now, cause);
                    r
                }
                _ => return false,
            }
        };
        if let Err(e) = self.store.save(&snapshot).await {
            tracing::error!(error = %e, run = %snapshot.id, "enregistrement du run interrompu impossible");
        }
        self.released(&snapshot);
        true
    }
}

#[cfg(test)]
mod parent_tests {
    use super::*;
    use deployer_domain::Trigger;

    fn run(id: &str, parent: Option<&str>) -> Run {
        Run::new(
            id.into(),
            "p",
            Trigger {
                kind: "manual".into(),
                actor: "a".into(),
            },
            chrono::Utc::now(),
        )
        .with_parent(parent.map(String::from))
    }

    #[test]
    fn les_taches_enfants_sont_masquees_par_defaut() {
        let q = RunQuery::default();
        assert!(q.matches(&run("racine", None)));
        assert!(!q.matches(&run("enfant", Some("racine"))));
    }

    #[test]
    fn les_enfants_sont_listes_par_leur_parent_ou_sur_demande() {
        let par_parent = RunQuery {
            parent: Some("racine".into()),
            ..Default::default()
        };
        assert!(par_parent.matches(&run("e1", Some("racine"))));
        assert!(!par_parent.matches(&run("e2", Some("autre"))));
        assert!(!par_parent.matches(&run("racine", None)));
        let tout = RunQuery {
            include_children: true,
            ..Default::default()
        };
        assert!(tout.matches(&run("e1", Some("racine"))) && tout.matches(&run("racine", None)));
    }
}
