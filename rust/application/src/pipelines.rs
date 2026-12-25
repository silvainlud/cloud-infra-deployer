use crate::ports::{Clock, CoolifyReader, InfraRepo};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::{
    check_consistency, ConsistencyInput, Level, PipelineSpec, Report, Run, Severity, StepElement,
    StepReport, StepStatus,
};
use std::collections::BTreeSet;
use std::future::Future;
use std::sync::{Arc, Mutex};

/// Contexte d'exécution : trace dans le run partagé (visible en direct) et enregistre les étapes.
#[derive(Clone)]
pub struct RunContext {
    pub(crate) run: Arc<Mutex<Run>>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) steps: Arc<Mutex<Vec<StepReport>>>,
    pub(crate) params: serde_json::Value,
}

impl RunContext {
    /// Paramètres du lancement (`null` si aucun) : la pipeline les relit, ils ne contiennent jamais de secret.
    pub fn params(&self) -> &serde_json::Value {
        &self.params
    }
    /// Qui a lancé le run (identité de la session, ou `schedule`).
    pub fn actor(&self) -> String {
        self.run.lock().unwrap().trigger.actor.clone()
    }
    pub fn run_id(&self) -> String {
        self.run.lock().unwrap().id.clone()
    }
    pub fn log(&self, level: Level, step: &str, message: impl Into<String>) {
        self.run
            .lock()
            .unwrap()
            .log(self.clock.now(), level, step, message);
    }
    pub fn info(&self, step: &str, message: impl Into<String>) {
        self.log(Level::Info, step, message)
    }
    pub fn warn(&self, step: &str, message: impl Into<String>) {
        self.log(Level::Warn, step, message)
    }

    /// Exécute une étape chronométrée ; son échec est tracé et rapporté puis propagé.
    pub async fn step<T, Fut>(&self, name: &str, fut: Fut) -> Result<T, AppError>
    where
        Fut: Future<Output = Result<(T, String), AppError>>,
    {
        let timer = self.begin_step(name);
        let res = fut.await;
        let outcome = match &res {
            Ok((_, d)) => StepOutcome::ok(d.clone()),
            Err(e) => StepOutcome::failed(e.to_string()),
        };
        self.end_step(timer, outcome);
        res.map(|(v, _)| v)
    }

    /// Comme [`Self::step`], avec les éléments traités (type, clé, action, résultat, cause) : ils sont tracés un par un et rapportés.
    /// Le statut de l'étape vient du résultat ; un élément en échec la fait passer en avertissement.
    pub async fn step_with<T, Fut>(&self, name: &str, fut: Fut) -> Result<T, AppError>
    where
        Fut: Future<Output = Result<(T, StepOutcome), AppError>>,
    {
        let timer = self.begin_step(name);
        let res = fut.await;
        let (outcome, value) = match res {
            Ok((v, o)) => (o, Ok(v)),
            Err(e) => (StepOutcome::failed(e.to_string()), Err(e)),
        };
        self.end_step(timer, outcome);
        value
    }

    /// Ouvre une étape (trace « début ») ; à refermer par [`Self::end_step`]. Pour les phases qui ne s'écrivent pas en une seule fonction.
    pub fn begin_step(&self, name: &str) -> StepTimer {
        let t = StepTimer {
            name: name.into(),
            started: self.clock.now(),
        };
        self.info(name, "début");
        t
    }

    pub fn end_step(&self, timer: StepTimer, mut o: StepOutcome) {
        let ms = (self.clock.now() - timer.started).num_milliseconds();
        let name = timer.name.as_str();
        for e in &o.elements {
            let level = match e.status {
                StepStatus::Failed => Level::Error,
                StepStatus::Warning => Level::Warn,
                StepStatus::Ok => Level::Info,
            };
            let ns = if e.namespace.is_empty() {
                String::new()
            } else {
                format!(" [{}]", e.namespace)
            };
            let d = if e.detail.is_empty() {
                String::new()
            } else {
                format!(" : {}", e.detail)
            };
            self.log(
                level,
                name,
                format!("{} {}{ns} → {}{d}", e.kind, e.key, e.action),
            );
        }
        if o.status == StepStatus::Ok && o.elements.iter().any(|e| e.status == StepStatus::Failed) {
            o.status = StepStatus::Warning;
        }
        let items = o.elements.len() as u32;
        match o.status {
            StepStatus::Failed => self.log(
                Level::Error,
                name,
                format!("échec en {ms} ms : {}", o.detail),
            ),
            StepStatus::Warning => self.warn(
                name,
                format!("terminé avec avertissement en {ms} ms : {}", o.detail),
            ),
            StepStatus::Ok => self.info(name, format!("terminé en {ms} ms : {}", o.detail)),
        }
        self.steps.lock().unwrap().push(StepReport {
            name: timer.name.clone(),
            status: o.status,
            duration_ms: ms,
            detail: o.detail,
            started_at: Some(timer.started),
            items,
            elements: o.elements,
        });
    }
}

/// Étape ouverte (voir [`RunContext::begin_step`]).
#[derive(Debug, Clone)]
pub struct StepTimer {
    name: String,
    started: chrono::DateTime<chrono::Utc>,
}

/// Résultat d'une étape : statut, détail lisible et éléments traités.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepOutcome {
    pub status: StepStatus,
    pub detail: String,
    pub elements: Vec<StepElement>,
}

impl StepOutcome {
    pub fn ok(detail: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Ok,
            detail: detail.into(),
            elements: vec![],
        }
    }
    pub fn failed(detail: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Failed,
            detail: detail.into(),
            elements: vec![],
        }
    }
    pub fn with_elements(mut self, e: Vec<StepElement>) -> Self {
        self.elements = e;
        self
    }
}

#[async_trait]
pub trait Pipeline: Send + Sync {
    fn spec(&self) -> PipelineSpec;
    /// Le statut du run est « échec » si le rapport contient une erreur ou si l'exécution échoue.
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError>;
}

#[derive(Default, Clone)]
pub struct PipelineRegistry {
    items: Vec<Arc<dyn Pipeline>>,
}

impl PipelineRegistry {
    pub fn with(mut self, p: Arc<dyn Pipeline>) -> Self {
        self.items.push(p);
        self
    }
    pub fn get(&self, id: &str) -> Option<Arc<dyn Pipeline>> {
        self.items.iter().find(|p| p.spec().id == id).cloned()
    }
    pub fn specs(&self) -> Vec<PipelineSpec> {
        self.items.iter().map(|p| p.spec()).collect()
    }
}

/// Vérifie la cohérence dépôt cloud-infra ↔ diagramme ↔ Coolify (lecture seule).
pub struct ConsistencyPipeline {
    pub repo: Arc<dyn InfraRepo>,
    pub coolify: Arc<dyn CoolifyReader>,
}

#[async_trait]
impl Pipeline for ConsistencyPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: "verification-coherence".into(),
            title: "Vérification de cohérence".into(),
            description: "Compare les stacks du dépôt cloud-infra, le diagramme réseau et les ressources Coolify (lecture seule).".into(),
            launchable: true,
            read_only: true,
        }
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let (catalog, diagram) = ctx
            .step("Lecture du dépôt", async {
                let c = self.repo.catalog().await?;
                let d = self.repo.diagram().await?;
                let detail = format!(
                    "{} dossiers, {} flux, révision {}",
                    c.nodes.len(),
                    d.flux.len(),
                    c.revision.as_deref().unwrap_or("inconnue")
                );
                Ok(((c, d), detail))
            })
            .await?;
        let teams: Vec<String> = catalog
            .nodes
            .values()
            .filter_map(|n| n.link.as_ref())
            .map(|l| l.coolify.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let inventory = ctx
            .step("Lecture de Coolify", async {
                let inv = self.coolify.inventory(&teams).await;
                let n: usize = inv.teams.values().map(Vec::len).sum();
                for (t, why) in &inv.unreachable {
                    ctx.warn(
                        "Lecture de Coolify",
                        format!("équipe {t} illisible : {why}"),
                    );
                }
                Ok((
                    inv.clone(),
                    format!(
                        "{n} ressources, {} équipe(s) illisible(s)",
                        inv.unreachable.len()
                    ),
                ))
            })
            .await?;
        let findings = ctx
            .step("Vérifications", async {
                let f = check_consistency(&ConsistencyInput {
                    catalog: &catalog,
                    diagram: &diagram,
                    coolify: &inventory,
                });
                for x in &f {
                    let lvl = match x.severity {
                        Severity::Error => Level::Error,
                        Severity::Warning => Level::Warn,
                        Severity::Info => Level::Info,
                    };
                    ctx.log(
                        lvl,
                        "Vérifications",
                        format!("[{}] {} : {}", x.code, x.subject, x.message),
                    );
                }
                let detail = format!("{} constat(s)", f.len());
                Ok((f, detail))
            })
            .await?;
        let count = |s: Severity| findings.iter().filter(|f| f.severity == s).count();
        let summary = format!(
            "{} erreur(s), {} avertissement(s), {} information(s)",
            count(Severity::Error),
            count(Severity::Warning),
            count(Severity::Info)
        );
        let steps = ctx.steps.lock().unwrap().clone();
        Ok(Report {
            summary,
            steps,
            findings,
        })
    }
}
