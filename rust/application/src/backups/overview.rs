//! État agrégé des sauvegardes pour l'interface (lecture seule : jobs de `jobs.yaml`, état côté Databasus et Zerobyte, état des checks
//! Healthchecks) et synchronisation lancée depuis l'interface comme une pipeline (`sauvegardes-sync`), avec traces.
//! Un outil injoignable donne une entrée dans `indisponible` avec son motif, jamais une erreur globale.

use super::healthchecks::{Check, HealthchecksPort, TAG_CRONS};
use super::manager::{LaunchError, Operation, STATE_FAILED, STATE_RUNNING, STATE_SUCCEEDED};
use super::sync::{missing_secrets, EnvFn, SinkHandle, StepSink, SyncDeps};
use super::zerobyte::{Schedule, ZerobytePort};
use super::{synchronize, BackupError, Report, SyncOptions};
use crate::operations::{OperationStore, INTERRUPTED, KIND_BACKUPS_UI, LOCK_BACKUPS};
use crate::pipelines::{Pipeline, RunContext, StepOutcome, StepTimer};
use crate::{AppError, RunService};
use async_trait::async_trait;
use chrono::{DateTime, TimeZone, Utc};
use deployer_domain::backups::env as envv;
use deployer_domain::backups::{Plan, Retention, MANAGED_PREFIX};
use deployer_domain::{
    InputSpec, PipelineSpec, Report as RunReport, StepElement, StepStatus, Trigger,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

pub const PIPELINE_ID: &str = "sauvegardes-sync";
pub const READ_PIPELINE_ID: &str = "sauvegardes-lecture";
const KEPT: usize = 20;
const CACHE: Duration = Duration::from_secs(15);
const SYNC_TIMEOUT: Duration = Duration::from_secs(15 * 60);

/// Job décrit dans `jobs.yaml` mais inactif : affiché, jamais synchronisé.
#[derive(Debug, Clone, Default)]
pub struct InactiveJob {
    pub key: String,
    pub name: String,
    pub namespace: String,
    pub sources: Vec<String>,
    pub cron: String,
    pub slug: String,
}

/// Tout ce qu'il faut pour lire l'état ou synchroniser : plan résolu depuis le dépôt, clients des outils, secrets.
pub struct Loaded {
    pub plan: Plan,
    pub inactive: Vec<InactiveJob>,
    pub deps: SyncDeps,
    pub env: EnvFn,
}

#[async_trait]
pub trait BackupsSource: Send + Sync {
    /// Lit `jobs.yaml` dans le dépôt cloud-infra et construit les clients ; `op` identifie l'opération dans les journaux.
    async fn load(&self, op: &str) -> Result<Loaded, String>;
}

// --- Vue (contrat de GET /api/sauvegardes, voir web/src/types.ts) ---

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct NamespaceView {
    pub id: String,
    #[serde(rename = "nom")]
    pub name: String,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
pub enum Reach {
    #[serde(rename = "ok")]
    Ok,
    #[serde(rename = "injoignable")]
    Unreachable,
    #[serde(rename = "non_configure")]
    NotConfigured,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Tools {
    pub databasus: Reach,
    pub zerobyte: Reach,
    pub healthchecks: Reach,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct LastRun {
    pub at: Option<String>,
    /// `ok`, `echec`, `en_cours` ou `unknown`.
    pub state: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct HcView {
    pub slug: String,
    /// `up`, `late`, `down`, `new`, `paused` ou `unknown`.
    pub state: String,
    pub last_ping: Option<String>,
    pub period_s: Option<u32>,
    pub grace_s: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct JobView {
    pub id: String,
    #[serde(rename = "nom")]
    pub name: String,
    pub namespace: String,
    pub tool: String,
    pub kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub db_type: Option<String>,
    pub sources: Vec<String>,
    pub stack: Option<String>,
    pub cron: String,
    pub tz: String,
    pub retention: String,
    pub active: bool,
    pub last_run: LastRun,
    pub healthcheck: HcView,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tool_url: Option<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct OrphanView {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "cle")]
    pub key: String,
    pub namespace: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncState {
    pub running: bool,
    pub current_id: Option<String>,
    pub last: Option<SyncOpView>,
    /// Les 10 dernières, de la plus récente à la plus ancienne.
    pub history: Vec<SyncOpView>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct BackupsView {
    pub generated_at: String,
    pub namespaces: Vec<NamespaceView>,
    pub tools: Tools,
    /// Outil → motif (sans secret) pour chaque outil injoignable.
    pub indisponible: BTreeMap<String, String>,
    pub jobs: Vec<JobView>,
    #[serde(rename = "orphelins")]
    pub orphans: Vec<OrphanView>,
    #[serde(rename = "avertissements")]
    pub warnings: Vec<String>,
    /// État interne des synchronisations ; non exposé : l'historique se lit dans la recherche de tâches (`pipeline=sauvegardes-sync`).
    #[serde(skip)]
    pub sync: SyncState,
    /// `jobs.yaml` illisible ou invalide : la vue est vide et ce motif (sans secret) l'explique.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jobs_error: Option<String>,
}

// --- Opération de synchronisation vue de l'interface ---

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncElementView {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "cle")]
    pub key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub namespace: String,
    /// Vocabulaire du moteur : `cree`, `mis_a_jour`, `inchange`, `orphelin`, `supprime`, `echec` (suffixe « (simulation) » en simulation).
    pub action: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub project_id: String,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncReportView {
    pub elements: Vec<SyncElementView>,
    #[serde(rename = "echecs")]
    pub failures: u32,
    #[serde(rename = "avertissements")]
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct SyncOpView {
    pub id: String,
    #[serde(rename = "etat")]
    pub state: String,
    pub dry_run: bool,
    pub commit: String,
    #[serde(rename = "debut")]
    pub started: DateTime<Utc>,
    #[serde(rename = "fin", skip_serializing_if = "Option::is_none")]
    pub finished: Option<DateTime<Utc>>,
    #[serde(rename = "erreur", skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(rename = "rapport", skip_serializing_if = "Option::is_none")]
    pub report: Option<SyncReportView>,
    /// Le run de pipeline qui porte les traces (même identifiant que l'opération).
    pub run_id: String,
}

impl SyncOpView {
    pub fn from_op(op: &Operation) -> Self {
        Self {
            id: op.id.clone(),
            state: op.state.clone(),
            dry_run: op.dry_run,
            commit: op.commit.clone(),
            started: op.started,
            finished: op.finished,
            error: op.error.clone(),
            report: op.report.as_ref().map(|r| SyncReportView {
                elements: r
                    .elements
                    .iter()
                    .map(|e| SyncElementView {
                        kind: e.kind.clone(),
                        key: e.key.clone(),
                        namespace: e.namespace.clone(),
                        action: e.action.clone(),
                        detail: e.detail.clone(),
                        project_id: e.project_id.clone(),
                    })
                    .collect(),
                failures: r.failures,
                warnings: r.warnings.clone(),
            }),
            run_id: op.id.clone(),
        }
    }
}

/// Paramètres d'une synchronisation lancée depuis l'interface (sérialisés dans `RunContext::params`).
#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct SyncParams {
    #[serde(default)]
    pub apply: bool,
    #[serde(default)]
    pub delete_orphans: bool,
}

// --- Journal des synchronisations de l'interface ---

#[derive(Default)]
struct LogState {
    list: VecDeque<Operation>,
    active: String,
}

#[derive(Default)]
struct SyncLog {
    state: Mutex<LogState>,
    store: Option<Arc<dyn OperationStore>>,
}

impl SyncLog {
    fn persist(&self, op: &Operation) {
        if let (Some(s), Ok(j)) = (&self.store, serde_json::to_string(op)) {
            s.save(KIND_BACKUPS_UI, &op.id, op.started, &j);
        }
    }
    fn begin(&self, id: &str, dry: bool, commit: &str) {
        let op = Operation {
            id: id.into(),
            state: STATE_RUNNING.into(),
            dry_run: dry,
            commit: commit.into(),
            started: Utc::now(),
            finished: None,
            error: String::new(),
            report: None,
        };
        let mut g = self.state.lock().unwrap();
        if g.list.iter().any(|o| o.id == id) {
            return;
        }
        self.persist(&op);
        g.list.push_back(op);
        while g.list.len() > KEPT {
            g.list.pop_front();
        }
        g.active = id.into();
    }
    fn finish(&self, id: &str, error: Option<String>, report: Report) {
        let mut g = self.state.lock().unwrap();
        if let Some(op) = g.list.iter_mut().find(|o| o.id == id) {
            op.finished = Some(Utc::now());
            op.report = Some(report);
            match error {
                Some(e) => {
                    op.state = STATE_FAILED.into();
                    op.error = e;
                }
                None => op.state = STATE_SUCCEEDED.into(),
            }
            let snapshot = op.clone();
            drop(g);
            self.persist(&snapshot);
            g = self.state.lock().unwrap();
        }
        if g.active == id {
            g.active.clear();
        }
    }
    fn get(&self, id: &str) -> Option<Operation> {
        self.state
            .lock()
            .unwrap()
            .list
            .iter()
            .find(|o| o.id == id)
            .cloned()
    }
    fn snapshot(&self) -> SyncState {
        let g = self.state.lock().unwrap();
        SyncState {
            running: !g.active.is_empty(),
            current_id: (!g.active.is_empty()).then(|| g.active.clone()),
            last: g.list.back().map(SyncOpView::from_op),
            history: g
                .list
                .iter()
                .rev()
                .take(10)
                .map(SyncOpView::from_op)
                .collect(),
        }
    }
}

// --- Service ---

pub struct BackupsUi {
    source: Arc<dyn BackupsSource>,
    log: SyncLog,
    cache: Mutex<Option<(Instant, BackupsView)>>,
}

impl BackupsUi {
    pub fn new(source: Arc<dyn BackupsSource>) -> Self {
        Self {
            source,
            log: SyncLog::default(),
            cache: Mutex::new(None),
        }
    }

    /// Persiste les synchronisations ; celle qui tournait à l'arrêt est marquée en échec.
    pub fn with_store(mut self, store: Arc<dyn OperationStore>) -> Self {
        let mut loaded: Vec<Operation> = store
            .load(KIND_BACKUPS_UI, KEPT)
            .iter()
            .filter_map(|j| serde_json::from_str(j).ok())
            .collect();
        loaded.reverse();
        for op in &mut loaded {
            if op.state == STATE_RUNNING {
                op.state = STATE_FAILED.into();
                op.finished = Some(Utc::now());
                op.error = INTERRUPTED.into();
                if let Ok(j) = serde_json::to_string(op) {
                    store.save(KIND_BACKUPS_UI, &op.id, op.started, &j);
                }
            }
        }
        self.log.state.lock().unwrap().list.extend(loaded);
        self.log.store = Some(store);
        self
    }

    pub fn sync_state(&self) -> SyncState {
        self.log.snapshot()
    }

    /// Synchronisation connue (en cours ou terminée).
    pub fn sync_op(&self, id: &str) -> Option<SyncOpView> {
        self.log.get(id).map(|o| SyncOpView::from_op(&o))
    }

    /// État agrégé ; `Err` seulement si `jobs.yaml` est illisible (aucune vue possible).
    pub async fn view(&self) -> BackupsView {
        let cached = {
            let g = self.cache.lock().unwrap();
            g.as_ref()
                .filter(|(t, _)| t.elapsed() < CACHE)
                .map(|(_, v)| v.clone())
        };
        let mut v = match cached {
            Some(v) => v,
            None => match self.source.load("lecture").await {
                Ok(loaded) => {
                    let v = build_view(&loaded).await;
                    *self.cache.lock().unwrap() = Some((Instant::now(), v.clone()));
                    v
                }
                Err(e) => empty_view(e),
            },
        };
        v.sync = self.log.snapshot();
        v
    }

    /// Lance la synchronisation comme un run de pipeline (traces dans l'historique de l'interface). Refus avant tout démarrage si
    /// `jobs.yaml` est invalide ou si des variables d'environnement manquent (noms seulement) ; une seule à la fois.
    pub async fn launch(
        &self,
        runs: &Arc<RunService>,
        actor: &str,
        params: SyncParams,
    ) -> Result<SyncOpView, LaunchError> {
        let loaded = self
            .source
            .load("verification")
            .await
            .map_err(LaunchError::BadRequest)?;
        let env = |k: &str| (loaded.env)(k);
        let missing = missing_secrets(&loaded.plan, &env);
        if !missing.is_empty() {
            return Err(LaunchError::BadRequest(format!(
                "variables d'environnement absentes : {}",
                missing.join(", ")
            )));
        }
        let value = serde_json::to_value(&params).unwrap_or_default();
        let id = runs
            .submit(
                PIPELINE_ID,
                Trigger {
                    kind: "manual".into(),
                    actor: actor.into(),
                },
                value,
            )
            .await
            .map_err(|e| match e {
                crate::TaskError::Busy(_) | crate::TaskError::NotLaunchable(_) => {
                    LaunchError::Busy(e.to_string())
                }
                other => LaunchError::BadRequest(other.to_string()),
            })?;
        self.log.begin(&id, !params.apply, &format!("web:{actor}"));
        self.forget();
        Ok(self.sync_op(&id).expect("opération enregistrée"))
    }

    fn forget(&self) {
        *self.cache.lock().unwrap() = None;
    }
}

/// Libère le verrou inter-processus à la sortie, quelle que soit l'issue.
struct LockGuard {
    store: Arc<dyn OperationStore>,
    holder: String,
}

impl Drop for LockGuard {
    fn drop(&mut self) {
        self.store.release(LOCK_BACKUPS, &self.holder);
    }
}

fn empty_view(reason: String) -> BackupsView {
    BackupsView {
        generated_at: Utc::now().to_rfc3339(),
        namespaces: vec![],
        tools: Tools {
            databasus: Reach::NotConfigured,
            zerobyte: Reach::NotConfigured,
            healthchecks: Reach::NotConfigured,
        },
        indisponible: BTreeMap::new(),
        jobs: vec![],
        orphans: vec![],
        warnings: vec![],
        sync: SyncState {
            running: false,
            current_id: None,
            last: None,
            history: vec![],
        },
        jobs_error: Some(reason),
    }
}

fn why(e: &BackupError) -> String {
    match e.classify() {
        Some((code, msg)) => format!("{msg} [{code}]"),
        None => "erreur (voir les journaux du service)".into(),
    }
}

fn iso(v: &Value) -> Option<String> {
    match v {
        Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        Value::Number(n) => {
            let x = n.as_i64()?;
            let ms = if x > 100_000_000_000 { x } else { x * 1000 };
            Utc.timestamp_millis_opt(ms)
                .single()
                .map(|d| d.to_rfc3339())
        }
        _ => None,
    }
}

fn run_state(at: Option<&Value>, status: &str, error: &str) -> LastRun {
    let when = at.and_then(iso);
    let s = status.to_ascii_lowercase();
    let state = if !error.trim().is_empty()
        || ["error", "failed", "failure", "echec"].contains(&s.as_str())
    {
        "echec"
    } else if ["running", "in_progress", "en_cours"].contains(&s.as_str()) {
        "en_cours"
    } else if when.is_some() {
        "ok"
    } else {
        "unknown"
    };
    LastRun {
        at: when,
        state: state.into(),
        detail: (!error.trim().is_empty()).then(|| error.trim().chars().take(300).collect()),
    }
}

fn unknown_run() -> LastRun {
    LastRun {
        at: None,
        state: "unknown".into(),
        detail: None,
    }
}

pub fn retention_label(r: &Retention) -> String {
    let mut p = vec![];
    for (n, unit) in [
        (r.hourly, "h"),
        (r.daily, "j"),
        (r.weekly, "sem."),
        (r.monthly, "mois"),
        (r.yearly, "an"),
    ] {
        if n > 0 {
            p.push(format!("{n} {unit}"));
        }
    }
    if p.is_empty() {
        "aucune".into()
    } else {
        p.join(" · ")
    }
}

fn hc_state(status: &str) -> &'static str {
    match status {
        "up" => "up",
        "grace" => "late",
        "down" => "down",
        "new" => "new",
        "paused" => "paused",
        _ => "unknown",
    }
}

fn stack_of(declared: &str) -> Option<String> {
    let mut it = declared.split('#').next()?.split('/');
    let (a, b) = (it.next()?, it.next()?);
    (!a.is_empty() && !b.is_empty()).then(|| format!("{a}/{b}"))
}

fn hc_view(slug: &str, grace: u32, check: Option<&Check>, site: &str) -> HcView {
    match check {
        Some(c) => HcView {
            slug: slug.into(),
            state: hc_state(&c.status).into(),
            last_ping: (!c.last_ping.is_empty()).then(|| c.last_ping.clone()),
            period_s: (c.timeout > 0).then_some(c.timeout),
            grace_s: if c.grace > 0 { c.grace } else { grace },
            url: (!site.is_empty() && !c.uuid.is_empty())
                .then(|| format!("{site}/checks/{}/details/", c.uuid)),
        },
        None => HcView {
            slug: slug.into(),
            state: "unknown".into(),
            last_ping: None,
            period_s: None,
            grace_s: grace,
            url: None,
        },
    }
}

fn is_managed_schedule(p: &Schedule) -> bool {
    p.notifications
        .iter()
        .any(|n| n.name.starts_with(MANAGED_PREFIX))
        || p.volume
            .as_ref()
            .is_some_and(|v| v.name.starts_with(MANAGED_PREFIX))
}

async fn build_view(l: &Loaded) -> BackupsView {
    let p = &l.plan;
    let env = |k: &str| (l.env)(k).unwrap_or_default();
    let mut unavailable: BTreeMap<String, String> = BTreeMap::new();
    let mut warnings: Vec<String> = vec![];
    let mut orphans: Vec<OrphanView> = vec![];

    // Healthchecks : un projet (une clé d'API) par namespace.
    let mut checks: BTreeMap<String, Vec<Check>> = BTreeMap::new();
    let (mut hc_ok, mut hc_fail, mut hc_off) = (0, 0, 0);
    for ns in &p.namespaces {
        let var = envv::healthchecks_api_key_var(&ns.key);
        let key = env(&var);
        if key.is_empty() {
            hc_off += 1;
            warnings.push(format!(
                "{var} absente : état Healthchecks de « {} » inconnu",
                ns.key
            ));
            continue;
        }
        let client: Arc<dyn HealthchecksPort> = l.deps.hc.client(&key);
        match client.list().await {
            Ok(c) => {
                hc_ok += 1;
                checks.insert(ns.key.clone(), c);
            }
            Err(e) => {
                hc_fail += 1;
                tracing::warn!(namespace = %ns.key, erreur = %e, "lecture de l'état Healthchecks impossible");
                warnings.push(format!("Healthchecks « {} » : {}", ns.key, why(&e)));
                unavailable
                    .entry("healthchecks".into())
                    .or_insert_with(|| why(&e));
            }
        }
    }
    let healthchecks = if hc_ok > 0 {
        Reach::Ok
    } else if hc_fail > 0 {
        Reach::Unreachable
    } else {
        let _ = hc_off;
        Reach::NotConfigured
    };

    // Databasus : une base par job, dans l'espace du namespace.
    let mut databases: BTreeMap<String, Vec<super::databasus::Database>> = BTreeMap::new();
    let databasus = if p.jobs.is_empty() {
        Reach::NotConfigured
    } else if let Some(dbs) = &l.deps.databasus {
        match dbs
            .connect(&env(envv::DATABASUS_EMAIL), &env(envv::DATABASUS_PASSWORD))
            .await
        {
            Err(e) => {
                tracing::warn!(erreur = %e, "connexion à Databasus impossible");
                unavailable.insert("databasus".into(), why(&e));
                Reach::Unreachable
            }
            Ok(()) => match dbs.list_workspaces().await {
                Err(e) => {
                    unavailable.insert("databasus".into(), why(&e));
                    Reach::Unreachable
                }
                Ok(ws) => {
                    for ns in &p.namespaces {
                        let wname = if ns.workspace.is_empty() {
                            &ns.name
                        } else {
                            &ns.workspace
                        };
                        if let Some(w) = ws.iter().rfind(|w| &w.name == wname) {
                            match dbs.list_databases(&w.id).await {
                                Ok(b) => {
                                    databases.insert(ns.key.clone(), b);
                                }
                                Err(e) => {
                                    warnings.push(format!("Databasus « {} » : {}", ns.key, why(&e)))
                                }
                            }
                        }
                    }
                    Reach::Ok
                }
            },
        }
    } else {
        Reach::NotConfigured
    };

    // Zerobyte : un planning par job `files`.
    let mut schedules: Vec<Schedule> = vec![];
    let zerobyte = if p.files.is_empty() && l.inactive.is_empty() {
        Reach::NotConfigured
    } else if let Some(z) = &l.deps.zerobyte {
        let z: &dyn ZerobytePort = &**z;
        match z.schedules().await {
            Ok(s) => {
                schedules = s;
                Reach::Ok
            }
            Err(e) => {
                tracing::warn!(erreur = %e, "lecture de Zerobyte impossible");
                unavailable.insert("zerobyte".into(), why(&e));
                Reach::Unreachable
            }
        }
    } else {
        Reach::NotConfigured
    };

    let site = p.healthchecks_site_url.trim_end_matches('/');
    let find_check = |ns: &str, slug: &str| -> Option<&Check> {
        checks
            .get(ns)
            .and_then(|c| c.iter().find(|c| c.slug == slug))
    };
    let mut jobs: Vec<JobView> = vec![];
    for j in &p.jobs {
        let name = if j.name.is_empty() {
            j.key.clone()
        } else {
            j.name.clone()
        };
        let db = databases
            .get(&j.namespace)
            .and_then(|b| b.iter().rfind(|d| d.name == name || d.name == j.key));
        let last_run = db.map_or_else(unknown_run, |d| {
            run_state(
                d.last_backup_time.as_ref(),
                "",
                d.last_backup_error_message.as_deref().unwrap_or(""),
            )
        });
        jobs.push(JobView {
            id: format!("database/{}", j.key),
            name,
            namespace: j.namespace.clone(),
            tool: "databasus".into(),
            kind: "base".into(),
            db_type: Some(j.kind.clone()),
            sources: vec![j.source.clone()],
            stack: stack_of(&j.source),
            cron: if j.local_cron.is_empty() {
                j.cron.clone()
            } else {
                j.local_cron.clone()
            },
            tz: j.timezone.clone(),
            retention: retention_label(&j.retention),
            active: true,
            last_run,
            healthcheck: hc_view(
                &j.slug,
                j.grace_secs,
                find_check(&j.namespace, &j.slug),
                site,
            ),
            tool_url: (!p.databasus_url.is_empty()).then(|| p.databasus_url.clone()),
        });
    }
    for f in &p.files {
        let name = if f.name.is_empty() {
            f.key.clone()
        } else {
            f.name.clone()
        };
        let sched = schedules.iter().rfind(|s| s.name == f.schedule);
        let last_run = sched.map_or_else(unknown_run, |s| {
            run_state(
                s.last_backup_at.as_ref(),
                s.last_backup_status.as_deref().unwrap_or(""),
                s.last_backup_error.as_deref().unwrap_or(""),
            )
        });
        jobs.push(JobView {
            id: format!("files/{}", f.key),
            name,
            namespace: f.namespace.clone(),
            tool: "zerobyte".into(),
            kind: "fichiers".into(),
            db_type: None,
            sources: f.sources.iter().map(|s| s.declared.clone()).collect(),
            stack: f.sources.first().and_then(|s| stack_of(&s.declared)),
            cron: f.cron.clone(),
            tz: f.timezone.clone(),
            retention: retention_label(&f.retention),
            active: true,
            last_run,
            healthcheck: hc_view(
                &f.slug,
                f.grace_secs,
                find_check(&f.namespace, &f.slug),
                site,
            ),
            tool_url: (!p.zerobyte_url.is_empty()).then(|| p.zerobyte_url.clone()),
        });
    }
    for i in &l.inactive {
        jobs.push(JobView {
            id: format!("files/{}", i.key),
            name: if i.name.is_empty() {
                i.key.clone()
            } else {
                i.name.clone()
            },
            namespace: i.namespace.clone(),
            tool: "zerobyte".into(),
            kind: "fichiers".into(),
            db_type: None,
            sources: i.sources.clone(),
            stack: i.sources.first().and_then(|s| stack_of(s)),
            cron: i.cron.clone(),
            tz: String::new(),
            retention: "aucune".into(),
            active: false,
            last_run: unknown_run(),
            healthcheck: hc_view(&i.slug, 0, None, site),
            tool_url: None,
        });
    }

    // Orphelins : présents côté outil, absents de jobs.yaml (jamais supprimés sans demande explicite).
    let wanted_slugs: BTreeSet<&str> = p
        .jobs
        .iter()
        .map(|j| j.slug.as_str())
        .chain(p.files.iter().map(|f| f.slug.as_str()))
        .chain(l.inactive.iter().map(|i| i.slug.as_str()))
        .collect();
    for (ns, list) in &checks {
        for c in list {
            if c.is_managed() && !c.has_tag(TAG_CRONS) && !wanted_slugs.contains(c.slug.as_str()) {
                orphans.push(OrphanView {
                    kind: "check".into(),
                    key: c.slug.clone(),
                    namespace: ns.clone(),
                });
            }
        }
    }
    for (ns, list) in &databases {
        let wanted: BTreeSet<String> = p
            .jobs
            .iter()
            .filter(|j| &j.namespace == ns)
            .flat_map(|j| {
                [
                    j.key.clone(),
                    if j.name.is_empty() {
                        j.key.clone()
                    } else {
                        j.name.clone()
                    },
                ]
            })
            .collect();
        for d in list {
            if !wanted.contains(&d.name) {
                orphans.push(OrphanView {
                    kind: "base".into(),
                    key: d.name.clone(),
                    namespace: ns.clone(),
                });
            }
        }
    }
    let wanted_schedules: BTreeSet<&str> = p
        .files
        .iter()
        .map(|f| f.schedule.as_str())
        .chain(l.inactive.iter().map(|i| i.name.as_str()))
        .collect();
    for s in &schedules {
        if is_managed_schedule(s) && !wanted_schedules.contains(s.name.as_str()) {
            orphans.push(OrphanView {
                kind: "planning".into(),
                key: s.name.clone(),
                namespace: String::new(),
            });
        }
    }
    orphans.sort_by(|a, b| (&a.kind, &a.key).cmp(&(&b.kind, &b.key)));

    BackupsView {
        generated_at: Utc::now().to_rfc3339(),
        namespaces: p
            .namespaces
            .iter()
            .map(|n| NamespaceView {
                id: n.key.clone(),
                name: n.name.clone(),
            })
            .collect(),
        tools: Tools {
            databasus,
            zerobyte,
            healthchecks,
        },
        indisponible: unavailable,
        jobs,
        orphans,
        warnings,
        sync: SyncState {
            running: false,
            current_id: None,
            last: None,
            history: vec![],
        },
        jobs_error: None,
    }
}

// --- Pipeline ---

/// Synchronisation des sauvegardes lancée depuis l'interface : `RunContext::params` = `SyncParams` (absent = simulation).
/// Relie les étapes de la synchronisation au `RunContext` (une étape du run par phase, avec ses éléments).
struct CtxSink {
    ctx: RunContext,
    open: Mutex<Vec<StepTimer>>,
}

impl StepSink for CtxSink {
    fn begin(&self, name: &str) {
        let t = self.ctx.begin_step(name);
        self.open.lock().unwrap().push(t);
    }
    fn end(&self, _name: &str, outcome: StepOutcome) {
        if let Some(t) = self.open.lock().unwrap().pop() {
            self.ctx.end_step(t, outcome);
        }
    }
}

pub struct BackupsSyncPipeline {
    pub ui: Arc<BackupsUi>,
}

#[async_trait]
impl Pipeline for BackupsSyncPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_ID.into(),
            title: "Synchronisation des sauvegardes".into(),
            description: "Aligne Databasus, Zerobyte et Healthchecks sur jobs.yaml (simulation par défaut ; l'application demande le rôle opérateur).".into(),
            launchable: true,
            read_only: false,
            inputs: vec![
                InputSpec::new("apply", "boolean", false, "appliquer les changements (simulation si absent ou faux)"),
                InputSpec::new("delete_orphans", "boolean", false, "supprimer les éléments gérés absents de jobs.yaml"),
            ],
        }
    }

    async fn execute(&self, ctx: &RunContext) -> Result<RunReport, AppError> {
        let params: SyncParams = if ctx.params().is_null() {
            SyncParams::default()
        } else {
            serde_json::from_value(ctx.params().clone())
                .map_err(|e| AppError::Other(format!("paramètres invalides : {e}")))?
        };
        let id = ctx.run_id();
        // Verrou inter-processus : le proxy GitHub (`/v1/sauvegardes`) partage Databasus, Zerobyte et Healthchecks avec l'interface.
        let _lock = match &self.ui.log.store {
            Some(s) => {
                s.acquire(LOCK_BACKUPS, &id, SYNC_TIMEOUT.as_secs() as i64 + 120)
                    .map_err(AppError::Conflict)?;
                Some(LockGuard {
                    store: s.clone(),
                    holder: id.clone(),
                })
            }
            None => None,
        };
        let mode = if params.apply {
            "application"
        } else {
            "simulation"
        };
        let actor = ctx.actor();
        self.ui
            .log
            .begin(&id, !params.apply, &format!("web:{actor}"));
        tracing::info!(run = %id, acteur = %actor, mode, "synchronisation des sauvegardes lancée depuis l'interface");
        let outcome = async {
            let loaded = ctx
                .step_with("Lecture de jobs.yaml et des stacks", async {
                    let l = self.ui.source.load(&id).await.map_err(AppError::Other)?;
                    let d = format!(
                        "{} job(s) database, {} job(s) files, {} namespace(s)",
                        l.plan.jobs.len(),
                        l.plan.files.len(),
                        l.plan.namespaces.len()
                    );
                    let el = |kind: &str, key: &str, ns: &str, action: &str| StepElement {
                        kind: kind.into(),
                        key: key.into(),
                        namespace: ns.into(),
                        action: action.into(),
                        status: StepStatus::Ok,
                        detail: String::new(),
                    };
                    let mut els: Vec<StepElement> = vec![];
                    els.extend(l.plan.jobs.iter().map(|j| el("job database", &j.key, &j.namespace, "lu")));
                    els.extend(l.plan.files.iter().map(|f| el("job files", &f.key, &f.namespace, "lu")));
                    Ok((l, StepOutcome::ok(d).with_elements(els)))
                })
                .await?;
            // Calcul du plan : outils concernés et secrets attendus (noms seulement).
            ctx.step_with("Contrôle de la configuration des outils", async {
                let mut els = vec![];
                let tool = |name: &str, on: bool, detail: &str| StepElement {
                    kind: "outil".into(),
                    key: name.into(),
                    namespace: String::new(),
                    action: if on { "configuré" } else { "non utilisé" }.into(),
                    status: StepStatus::Ok,
                    detail: detail.into(),
                };
                els.push(tool("Databasus", loaded.deps.databasus.is_some(), "jobs database"));
                els.push(tool("Zerobyte", loaded.deps.zerobyte.is_some(), "jobs files"));
                els.push(tool("Healthchecks", true, "un projet par namespace"));
                els.push(tool("Coolify", loaded.deps.variables.is_some(), "identifiants des bases"));
                let missing = missing_secrets(&loaded.plan, &*loaded.env);
                if !missing.is_empty() {
                    els.push(StepElement {
                        kind: "secrets".into(),
                        key: "variables manquantes".into(),
                        action: "absent".into(),
                        status: StepStatus::Warning,
                        detail: missing.join(", "),
                        ..Default::default()
                    });
                }
                let n = els.len();
                let mut o = StepOutcome::ok(format!("{n} contrôle(s)")).with_elements(els);
                if !missing.is_empty() {
                    o.status = StepStatus::Warning;
                }
                Ok(((), o))
            })
            .await?;
            let opts = SyncOptions {
                dry_run: !params.apply,
                delete_orphans: params.delete_orphans,
                env: loaded.env.clone(),
                op: id.clone(),
            };
            let mut report = Report {
                sink: Some(SinkHandle(Arc::new(CtxSink {
                    ctx: ctx.clone(),
                    open: Mutex::new(vec![]),
                }))),
                ..Default::default()
            };
            ctx.info(
                "Synchronisation",
                format!("mode {mode} : les étapes suivantes détaillent chaque outil et chaque namespace"),
            );
            let r = tokio::time::timeout(
                SYNC_TIMEOUT,
                synchronize(&loaded.plan, &loaded.deps, &opts, &mut report),
            )
            .await
            .unwrap_or(Err(BackupError::Timeout));
            for w in &report.warnings {
                ctx.warn("Synchronisation", w.clone());
            }
            let res = match r {
                Ok(()) => Ok(()),
                Err(e) => {
                    let msg = e.reduced(&id);
                    let t = ctx.begin_step("Fin de la synchronisation");
                    ctx.end_step(t, StepOutcome::failed(msg.clone()));
                    Err(AppError::Other(msg))
                }
            };
            Ok::<_, AppError>((res, report))
        }
        .await;
        let (res, report) = match outcome {
            Ok(x) => x,
            Err(e) => {
                self.ui
                    .log
                    .finish(&id, Some(e.to_string()), Report::default());
                self.ui.forget();
                return Err(e);
            }
        };
        let error = res.as_ref().err().map(|e| e.to_string());
        let counts = report.counts();
        let mut report = report;
        report.sink = None;
        self.ui.log.finish(&id, error, report);
        self.ui.forget();
        // Le résultat porte l'opération (éléments, avertissements, échecs) : l'historique de la page se lit dans les tâches.
        let result = json!(self.ui.sync_op(&id));
        let steps = ctx.steps.lock().unwrap().clone();
        if let Err(e) = res {
            let why = e.to_string();
            return Ok(RunReport {
                summary: format!("échec : {why}"),
                steps,
                findings: vec![deployer_domain::Finding::new(
                    "operation-echec",
                    deployer_domain::Severity::Error,
                    "",
                    why,
                )],
                result,
            });
        }
        Ok(RunReport {
            summary: format!("synchronisation ({mode}) terminée : {counts:?}"),
            steps,
            findings: vec![],
            result,
        })
    }
}

/// Pipeline de lecture `sauvegardes-lecture` : jobs de `jobs.yaml`, état Databasus/Zerobyte, checks Healthchecks, orphelins. Un outil
/// injoignable donne une entrée `indisponible`, jamais un échec. Remplace l'ancienne route `GET /api/sauvegardes` ; l'historique des
/// synchronisations est celui de la pipeline `sauvegardes-sync` (`GET /api/tasks?pipeline=sauvegardes-sync&avec=resultat`).
pub struct BackupsReadPipeline {
    pub ui: Arc<BackupsUi>,
}

#[async_trait]
impl Pipeline for BackupsReadPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: READ_PIPELINE_ID.into(),
            title: "Lecture de l'état des sauvegardes".into(),
            description: "Lit jobs.yaml et l'état courant des outils de sauvegarde. Lecture seule, ouverte au rôle lecteur.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }

    fn open_to_viewers(&self) -> bool {
        true
    }

    fn concurrency_key(&self, _params: &Value) -> String {
        crate::pipelines::parallel_key(READ_PIPELINE_ID)
    }

    async fn execute(&self, ctx: &RunContext) -> Result<RunReport, AppError> {
        let timer = ctx.begin_step("Lecture des outils");
        let view = self.ui.view().await;
        let down = view.indisponible.len();
        ctx.end_step(
            timer,
            StepOutcome::ok(format!(
                "{} job(s), {down} outil(s) injoignable(s)",
                view.jobs.len()
            )),
        );
        Ok(RunReport {
            summary: format!("{} job(s) lu(s)", view.jobs.len()),
            steps: ctx.steps.lock().unwrap().clone(),
            findings: vec![],
            result: json!(view),
        })
    }
}
