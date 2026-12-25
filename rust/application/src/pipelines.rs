use crate::ports::{Clock, CoolifyReader, InfraRepo};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::{
    check_consistency, ConsistencyInput, Level, PipelineSpec, Report, Run, Severity, StepReport,
    StepStatus,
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
        let t0 = self.clock.now();
        self.info(name, "début");
        let res = fut.await;
        let ms = (self.clock.now() - t0).num_milliseconds();
        let (status, detail) = match &res {
            Ok((_, d)) => (StepStatus::Ok, d.clone()),
            Err(e) => (StepStatus::Failed, e.to_string()),
        };
        match &res {
            Ok((_, d)) => self.info(name, format!("terminé en {ms} ms : {d}")),
            Err(e) => self.log(Level::Error, name, format!("échec : {e}")),
        }
        self.steps.lock().unwrap().push(StepReport {
            name: name.into(),
            status,
            duration_ms: ms,
            detail,
        });
        res.map(|(v, _)| v)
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
