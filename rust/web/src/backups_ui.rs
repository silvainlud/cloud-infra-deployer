//! Source des données de la page Sauvegardes : `jobs.yaml` du dépôt cloud-infra (`src/data2/backups/jobs.yaml`), analysé contre le
//! dépôt, avec les clients HTTP des outils. Les secrets viennent de l'environnement du service, jamais d'une requête.

use crate::cli_backups::{analyze_jobs, prepare};
use async_trait::async_trait;
use deployer_application::backups::overview::{BackupsSource, InactiveJob, Loaded};
use deployer_application::backups::variables::{AliasVariableReader, CoolifyVariableSource};
use deployer_application::backups::EnvFn;
use deployer_application::backups::SyncDeps;
use deployer_domain::backups::jobs::JobsFile;
use deployer_domain::backups::Plan;
use deployer_domain::deploy::BackupsConfig;
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Emplacement de `jobs.yaml` dans le dépôt cloud-infra.
pub const JOBS_PATH: &str = "src/data2/backups/jobs.yaml";

/// Lecture des identifiants via Coolify : disponible quand `ressources.yaml` (bloc `sauvegardes`) est chargé.
pub struct CoolifyVariables {
    pub cfg: BackupsConfig,
    pub clients: BTreeMap<String, Arc<dyn CoolifyVariableSource>>,
}

/// Construction des clients des outils d'après le plan (HTTP en production, faux dans les tests).
pub type DepsBuilder = Arc<dyn Fn(&mut Plan, &EnvFn) -> Result<SyncDeps, String> + Send + Sync>;

pub struct InfraBackupsSource {
    pub infra_dir: PathBuf,
    /// `jobs.yaml` relatif au dépôt (`BACKUPS_JOBS_FILE`, sinon `JOBS_PATH`).
    pub jobs_file: PathBuf,
    pub env: EnvFn,
    pub variables: Option<CoolifyVariables>,
    pub deps: DepsBuilder,
}

impl InfraBackupsSource {
    pub fn new(infra_dir: PathBuf, env: EnvFn, variables: Option<CoolifyVariables>) -> Self {
        let jobs_file = match env("BACKUPS_JOBS_FILE") {
            Some(f) => infra_dir.join(f),
            None => infra_dir.join(JOBS_PATH),
        };
        Self {
            infra_dir,
            jobs_file,
            env,
            variables,
            deps: Arc::new(|plan, env| {
                let e = |k: &str| env(k);
                prepare(plan, &e)
            }),
        }
    }
}

#[async_trait]
impl BackupsSource for InfraBackupsSource {
    async fn load(&self, op: &str) -> Result<Loaded, String> {
        let jobs = self.jobs_file.clone();
        let jobs_s = jobs.to_string_lossy().to_string();
        let depot = self.infra_dir.to_string_lossy().to_string();
        let env = self.env.clone();
        let (file, analysis) = tokio::task::spawn_blocking({
            let env = env.clone();
            move || {
                let e = |k: &str| env(k);
                analyze_jobs(&jobs_s, &depot, false, &e).map(|(f, a, _, _)| (f, a))
            }
        })
        .await
        .map_err(|e| e.to_string())??;
        if !analysis.ok() {
            let first = analysis
                .errors()
                .first()
                .map(|d| d.to_string())
                .unwrap_or_default();
            return Err(format!(
                "jobs.yaml invalide ({} erreur(s)) : {first}",
                analysis.errors().len()
            ));
        }
        let mut plan = analysis.plan;
        let mut deps = (self.deps)(&mut plan, &self.env)?;
        if let Some(v) = &self.variables {
            deps.variables = Some(Arc::new(AliasVariableReader {
                cfg: v.cfg.clone(),
                clients: v.clients.clone(),
                op: op.into(),
            }));
        }
        Ok(Loaded {
            plan,
            inactive: inactive_jobs(&file),
            deps,
            env: self.env.clone(),
        })
    }
}

fn inactive_jobs(f: &JobsFile) -> Vec<InactiveJob> {
    f.jobs
        .files
        .iter()
        .filter(|(_, j)| !j.is_active())
        .map(|(k, j)| InactiveJob {
            key: k.clone(),
            name: j.name.clone(),
            namespace: j.namespace.clone(),
            sources: j.sources.clone(),
            cron: j.cron.clone(),
            slug: if j.check.slug.is_empty() {
                k.clone()
            } else {
                j.check.slug.clone()
            },
        })
        .collect()
}

/// Environnement du processus, figé : les valeurs vides sont absentes.
pub fn process_env_arc() -> EnvFn {
    let own: BTreeMap<String, String> = std::env::vars().collect();
    Arc::new(move |k: &str| own.get(k).cloned().filter(|v| !v.is_empty()))
}
