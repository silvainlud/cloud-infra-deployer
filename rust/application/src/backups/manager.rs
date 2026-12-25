//! Une synchronisation à la fois, en tâche de fond ; les dernières opérations restent consultables.

use super::sync::{missing_secrets, synchronize, EnvFn, Report, SyncDeps, SyncOptions};
use super::BackupError;
use crate::operations::{OperationStore, INTERRUPTED, KIND_BACKUPS, LOCK_BACKUPS};
use chrono::{DateTime, Utc};
use deployer_domain::backups::Plan;
use deployer_domain::deploy::BackupsConfig;
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const STATE_RUNNING: &str = "en_cours";
pub const STATE_SUCCEEDED: &str = "reussi";
pub const STATE_FAILED: &str = "echec";
const KEPT_OPERATIONS: usize = 20;

/// Demande reçue par la gateway. Les URL et les secrets ne viennent jamais d'elle.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct SyncRequest {
    #[serde(default)]
    pub commit: String,
    /// Absent = simulation.
    #[serde(default)]
    pub dry_run: Option<bool>,
    #[serde(default, rename = "supprimer_orphelins")]
    pub delete_orphans: bool,
    #[serde(default)]
    pub plan: Option<Plan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    #[serde(rename = "etat")]
    pub state: String,
    pub dry_run: bool,
    pub commit: String,
    #[serde(rename = "debut")]
    pub started: DateTime<Utc>,
    #[serde(rename = "fin", default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<DateTime<Utc>>,
    #[serde(rename = "erreur", default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(rename = "rapport", default, skip_serializing_if = "Option::is_none")]
    pub report: Option<Report>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LaunchError {
    /// Demande refusée (400).
    BadRequest(String),
    /// Une opération est déjà en cours (409).
    Busy(String),
}

/// Construit les clients des outils d'après l'URL de la configuration de la gateway (jamais celle du plan) et l'identifiant
/// d'opération.
pub type DepsFactory = Arc<dyn Fn(&Plan, &str) -> SyncDeps + Send + Sync>;

#[derive(Default)]
struct Ops {
    list: VecDeque<Operation>,
    active: String,
}

pub struct BackupManager {
    cfg: BackupsConfig,
    env: EnvFn,
    deps: DepsFactory,
    ops: Arc<Mutex<Ops>>,
    store: Option<Arc<dyn OperationStore>>,
}

impl BackupManager {
    pub fn new(cfg: BackupsConfig, env: EnvFn, deps: DepsFactory) -> Self {
        Self {
            cfg,
            env,
            deps,
            ops: Arc::default(),
            store: None,
        }
    }

    /// Persiste les opérations et recharge l'historique : une opération restée `en_cours` est marquée en échec.
    pub fn with_store(mut self, store: Arc<dyn OperationStore>) -> Self {
        {
            let mut g = self.ops.lock().unwrap();
            let mut loaded: Vec<Operation> = store
                .load(KIND_BACKUPS, KEPT_OPERATIONS)
                .iter()
                .filter_map(|j| serde_json::from_str(j).ok())
                .collect();
            loaded.reverse();
            for op in &mut loaded {
                if op.state == STATE_RUNNING && !store.is_foreign(KIND_BACKUPS, &op.id) {
                    op.state = STATE_FAILED.into();
                    op.finished = Some(Utc::now());
                    op.error = INTERRUPTED.into();
                    persist(Some(&store), op);
                }
            }
            g.list.extend(loaded);
        }
        self.store = Some(store);
        self
    }

    /// Opérations connues, de la plus récente à la plus ancienne.
    pub fn list(&self) -> Vec<Operation> {
        self.ops
            .lock()
            .unwrap()
            .list
            .iter()
            .rev()
            .cloned()
            .collect()
    }

    pub fn config(&self) -> &BackupsConfig {
        &self.cfg
    }

    /// Valide la demande puis démarre la synchronisation en arrière-plan.
    pub fn launch(&self, req: SyncRequest) -> Result<Operation, LaunchError> {
        let bad = |m: String| LaunchError::BadRequest(m);
        let Some(mut plan) = req.plan else {
            return Err(bad("plan absent".into()));
        };
        plan.check().map_err(|e| bad(e.to_string()))?;
        for ns in plan
            .jobs
            .iter()
            .map(|j| &j.namespace)
            .chain(plan.files.iter().map(|f| &f.namespace))
        {
            if !self.cfg.allows_namespace(ns) {
                return Err(bad(format!(
                    "namespace {ns:?} non autorisé sur cette gateway"
                )));
            }
        }
        if !plan.files.is_empty() && self.cfg.zerobyte_url.is_empty() {
            return Err(bad("le plan contient des jobs `files` mais zerobyte_url n'est pas défini dans sauvegardes de ressources.yaml de la gateway".into()));
        }
        // les URL viennent de la configuration de la gateway, jamais du plan
        plan.zerobyte_url = self.cfg.zerobyte_url.trim_end_matches('/').into();
        plan.databasus_url = self.cfg.databasus_url.clone();
        plan.healthchecks_url = self.cfg.healthchecks_url.clone();
        plan.healthchecks_ping_url = self.cfg.healthchecks_ping_url.trim_end_matches('/').into();
        plan.healthchecks_site_url = self.cfg.healthchecks_site_url.trim_end_matches('/').into();
        let missing = missing_secrets(&plan, &*self.env);
        if !missing.is_empty() {
            return Err(bad(format!(
                "variables d'environnement absentes sur la gateway : {}",
                missing.join(", ")
            )));
        }
        let dry = req.dry_run.unwrap_or(true);
        let mut ops = self.ops.lock().unwrap();
        if !ops.active.is_empty() {
            return Err(LaunchError::Busy(ops.active.clone()));
        }
        let mut b = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut b);
        let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
        // Une seule synchronisation à la fois, aussi entre processus (l'interface lance les siennes sur la même base).
        let lease = i64::from(self.cfg.delay_minutes.max(1)) * 60 + 120;
        if let Some(Err(m)) = self
            .store
            .as_ref()
            .map(|s| s.acquire(LOCK_BACKUPS, &id, lease))
        {
            return Err(LaunchError::Busy(m));
        }
        let op = Operation {
            id: id.clone(),
            state: STATE_RUNNING.into(),
            dry_run: dry,
            commit: req.commit.clone(),
            started: Utc::now(),
            finished: None,
            error: String::new(),
            report: None,
        };
        persist(self.store.as_ref(), &op);
        ops.list.push_back(op.clone());
        while ops.list.len() > KEPT_OPERATIONS {
            ops.list.pop_front();
        }
        ops.active = id.clone();
        drop(ops);
        tracing::info!(id = %id, dry_run = dry, commit = %req.commit, jobs = plan.jobs.len(), fichiers = plan.files.len(),
            "📥 synchronisation des sauvegardes acceptée");
        let deps = (self.deps)(&plan, &id);
        let (ops, env, store) = (self.ops.clone(), self.env.clone(), self.store.clone());
        let id_task = id.clone();
        let minutes = u64::from(self.cfg.delay_minutes.max(1));
        let delete = req.delete_orphans;
        tokio::spawn(async move {
            let opts = SyncOptions {
                dry_run: dry,
                delete_orphans: delete,
                env,
                op: id_task.clone(),
            };
            let mut report = Report::default();
            let res = tokio::time::timeout(
                Duration::from_secs(minutes * 60),
                synchronize(&plan, &deps, &opts, &mut report),
            )
            .await
            .unwrap_or(Err(BackupError::Timeout));
            let mut g = ops.lock().unwrap();
            if let Some(op) = g.list.iter_mut().find(|o| o.id == id_task) {
                op.finished = Some(Utc::now());
                op.report = Some(report.clone());
                op.state = STATE_SUCCEEDED.into();
                if let Err(e) = &res {
                    op.state = STATE_FAILED.into();
                    op.error = e.reduced(&id_task);
                }
                persist(store.as_ref(), op);
            }
            g.active.clear();
            drop(g);
            if let Some(s) = &store {
                s.release(LOCK_BACKUPS, &id_task);
            }
            if let Err(e) = &res {
                tracing::error!(op = %id_task, erreur = %e, echecs = report.failures, delai_global_depasse = e.is_timeout(), delai_minutes = minutes,
                    "❌ synchronisation des sauvegardes");
            }
            tracing::info!(id_task = %id_task, dry_run = dry, bilan = ?report.counts(), "🏁 synchronisation des sauvegardes terminée");
        });
        Ok(op)
    }

    pub fn get(&self, id: &str) -> Option<Operation> {
        self.ops
            .lock()
            .unwrap()
            .list
            .iter()
            .find(|o| o.id == id)
            .cloned()
    }

    /// Identifiant de l'opération en cours, vide sinon.
    pub fn active(&self) -> String {
        self.ops.lock().unwrap().active.clone()
    }
}

fn persist(store: Option<&Arc<dyn OperationStore>>, op: &Operation) {
    if let (Some(s), Ok(j)) = (store, serde_json::to_string(op)) {
        s.save(KIND_BACKUPS, &op.id, op.started, &j);
    }
}
