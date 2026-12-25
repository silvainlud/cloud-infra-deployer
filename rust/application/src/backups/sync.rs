//! Réconciliation d'un plan de sauvegardes avec Databasus et Healthchecks.io : idempotent (lit, compare, n'écrit que ce qui diffère),
//! simulation par défaut, rapport créé / mis à jour / inchangé / orphelin. Les secrets viennent de l'environnement (jamais du plan) et ne
//! sont ni journalisés ni placés dans le rapport.

use super::databasus::{
    BackupConfig, BackupSettings, Database, DatabasusPort, DbSettings, GfsRetention, Notifier,
    S3Storage, Schedule, Storage, Webhook, TARGET_VERSION,
};
use super::healthchecks::{
    resolve_channels, Channel, HealthchecksFactory, HealthchecksPort, Spec, TAG_CRONS, TAG_MANAGED,
    WORD_FAILURE, WORD_SUCCESS,
};
use super::variables::{has_special_chars, VarError, VarValue, VariableReader};
use super::zerobyte::{self, ZerobytePort};
use super::BackupError;
use deployer_domain::backups::env::{self as envv, switch};
use deployer_domain::backups::{
    AlertChannel, FilesPlan, JobPlan, NamespacePlan, Plan, StoragePlan,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Actions d'un élément du rapport.
pub mod action {
    pub const CREATED: &str = "cree";
    pub const UPDATED: &str = "mis_a_jour";
    pub const UNCHANGED: &str = "inchange";
    pub const ORPHAN: &str = "orphelin";
    pub const DELETED: &str = "supprime";
    pub const FAILED: &str = "echec";
    pub const SIM_CREATED: &str = "cree (simulation)";
    pub const SIM_UPDATED: &str = "mis_a_jour (simulation)";
}
use action as act;

// Réglages fixés dans le code : choix de conception documentés dans le README.
const ENCRYPTION: &str = "ENCRYPTED";
const MAX_TRIES: u32 = 3;
/// Réseau Docker interne ou tunnel Tailscale (WireGuard) ; à durcir par base si besoin.
const SSL_MODE: &str = "disable";
const RETENTION_PERIOD: &str = "THREE_MONTHS";
const MONGO_AUTH_DB: &str = "admin";
const TRIGGERS: [&str; 2] = ["BACKUP_FAILED", "BACKUP_SUCCESS"];

/// Lecture de l'environnement de la gateway.
pub type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Element {
    /// espace | stockage | notifier | check | base | planning (Databasus) ; depot | volume | destination | tache (Zerobyte).
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "cle")]
    pub key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub namespace: String,
    #[serde(rename = "action")]
    pub action: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
    /// Projet Healthchecks attendu pour un check ; le check est créé et lu avec la clé d'API de ce projet.
    #[serde(
        rename = "projet_id",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub project_id: String,
}

/// Projet Healthchecks d'un namespace.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectInfo {
    pub namespace: String,
    #[serde(rename = "nom", default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    pub id: String,
    #[serde(rename = "lien", default, skip_serializing_if = "String::is_empty")]
    pub link: String,
    #[serde(rename = "jobs", default, skip_serializing_if = "Vec::is_empty")]
    pub jobs: Vec<String>,
}

/// D'où viennent les comptes administrateurs des bases (noms de variables et de ressources, jamais de valeur).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub job: String,
    #[serde(rename = "origine")]
    pub origin: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub dry_run: bool,
    #[serde(rename = "jobs_sha256")]
    pub sha256: String,
    #[serde(
        rename = "version_databasus",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub databasus_version: String,
    pub elements: Vec<Element>,
    #[serde(rename = "echecs")]
    pub failures: u32,
    #[serde(
        rename = "avertissements",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub warnings: Vec<String>,
    #[serde(
        rename = "projets_healthchecks",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub projects: Vec<ProjectInfo>,
    #[serde(
        rename = "identifiants_bases",
        default,
        skip_serializing_if = "Vec::is_empty"
    )]
    pub credentials: Vec<Origin>,
    /// Destinataire des étapes en cours de synchronisation (jamais sérialisé) : la pipeline y branche le `RunContext`.
    #[serde(skip)]
    pub sink: Option<SinkHandle>,
}

/// Reçoit les étapes fines de la synchronisation (ouverture, puis fermeture avec les éléments traités).
pub trait StepSink: Send + Sync {
    fn begin(&self, name: &str);
    fn end(&self, name: &str, outcome: crate::StepOutcome);
}

#[derive(Clone)]
pub struct SinkHandle(pub Arc<dyn StepSink>);

impl std::fmt::Debug for SinkHandle {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SinkHandle")
    }
}
impl PartialEq for SinkHandle {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}
impl Eq for SinkHandle {}

fn step_element(e: &Element) -> deployer_domain::StepElement {
    use deployer_domain::StepStatus;
    deployer_domain::StepElement {
        kind: e.kind.clone(),
        key: e.key.clone(),
        namespace: e.namespace.clone(),
        action: e.action.clone(),
        status: match e.action.as_str() {
            act::FAILED => StepStatus::Failed,
            act::ORPHAN => StepStatus::Warning,
            _ => StepStatus::Ok,
        },
        detail: e.detail.clone(),
    }
}

fn emoji(a: &str) -> &'static str {
    match a {
        act::CREATED => "✅",
        act::UPDATED => "✏️",
        act::UNCHANGED => "⏭️",
        act::ORPHAN => "👻",
        act::DELETED => "🗑️",
        act::FAILED => "❌",
        act::SIM_CREATED => "🆕",
        act::SIM_UPDATED => "📝",
        _ => "",
    }
}

impl Report {
    pub fn push(&mut self, e: Element) {
        if e.action == act::FAILED {
            self.failures += 1;
        }
        self.elements.push(e);
    }

    /// Nombre d'éléments par action.
    pub fn counts(&self) -> BTreeMap<String, u32> {
        let mut m = BTreeMap::new();
        for e in &self.elements {
            *m.entry(e.action.clone()).or_insert(0) += 1;
        }
        m
    }

    /// Rapport lisible (terminal).
    pub fn text(&self) -> String {
        let mode = if self.dry_run {
            "SIMULATION (aucune écriture)"
        } else {
            "APPLICATION"
        };
        let mut b = format!(
            "Synchronisation des sauvegardes : {mode} · jobs.yaml {}\n",
            self.sha256.chars().take(12).collect::<String>()
        );
        for e in &self.elements {
            let mut d = String::new();
            if !e.detail.is_empty() {
                d = format!(" ({})", e.detail);
            }
            if !e.project_id.is_empty() {
                d += &format!(" [namespace {}, projet {}]", e.namespace, e.project_id);
            }
            b += &format!(
                "  {} {:<11} {:<34} {}{}\n",
                emoji(&e.action),
                e.kind,
                e.key,
                e.action,
                d
            );
        }
        for p in &self.projects {
            b += &format!(
                "  🩺 projet Healthchecks {} ({}) : {} {} · jobs : {}\n",
                p.name,
                p.namespace,
                p.id,
                p.link,
                p.jobs.join(", ")
            );
        }
        for o in &self.credentials {
            b += &format!("  🔑 {} : {}\n", o.job, o.origin);
        }
        for a in &self.warnings {
            b += &format!("  ⚠️ {a}\n");
        }
        if self.failures > 0 {
            b += &format!("  ❌ {} échec(s) :\n", self.failures);
            for e in self.elements.iter().filter(|e| e.action == act::FAILED) {
                let ns = if e.namespace.is_empty() {
                    String::new()
                } else {
                    format!(" [namespace {}]", e.namespace)
                };
                b += &format!("     - {} {}{ns} : {}\n", e.kind, e.key, e.detail);
            }
        }
        let parts: Vec<String> = self
            .counts()
            .iter()
            .map(|(a, n)| format!("{n} {a}"))
            .collect();
        b += &format!("Bilan : {}\n", parts.join(" · "));
        b
    }

    /// Résumé de job GitHub.
    pub fn markdown(&self) -> String {
        let mut t = "Synchronisation des sauvegardes".to_string();
        if self.dry_run {
            t += " (simulation)";
        }
        let mut b = format!(
            "### {t}\n\n| Type | Élément | Namespace | Action | Détail |\n|---|---|---|---|---|\n"
        );
        for e in &self.elements {
            let mut ns = e.namespace.clone();
            if !e.project_id.is_empty() {
                ns += &format!(" (projet `{}`)", e.project_id);
            }
            b += &format!(
                "| {} | `{}` | {} | {} {} | {} |\n",
                e.kind,
                e.key,
                ns,
                emoji(&e.action),
                e.action,
                e.detail
            );
        }
        for p in &self.projects {
            if p.link.is_empty() {
                b += &format!(
                    "\n🩺 Projet Healthchecks « {} » ({}) : `{}` · jobs : {}\n",
                    p.name,
                    p.namespace,
                    p.id,
                    p.jobs.join(", ")
                );
            } else {
                b += &format!(
                    "\n🩺 Projet Healthchecks « {} » ({}) : [{}]({}) · jobs : {}\n",
                    p.name,
                    p.namespace,
                    p.id,
                    p.link,
                    p.jobs.join(", ")
                );
            }
        }
        for o in &self.credentials {
            b += &format!("\n🔑 `{}` : {}\n", o.job, o.origin);
        }
        for a in &self.warnings {
            b += &format!("\n⚠️ {a}\n");
        }
        b
    }
}

/// Clients des outils (injectables pour les tests).
#[derive(Clone)]
pub struct SyncDeps {
    pub databasus: Option<Arc<dyn DatabasusPort>>,
    /// Client Zerobyte (jobs `files`) ; `None` si le plan n'en contient pas.
    pub zerobyte: Option<Arc<dyn ZerobytePort>>,
    /// Lecture des identifiants dans Coolify ; `None` = seulement les variables d'environnement `DBADMIN_*`.
    pub variables: Option<Arc<dyn VariableReader>>,
    /// Client Healthchecks d'un projet d'après sa clé d'API.
    pub hc: Arc<dyn HealthchecksFactory>,
}

#[derive(Clone)]
pub struct SyncOptions {
    pub dry_run: bool,
    /// Seulement les checks Healthchecks portant la marque du deployer.
    pub delete_orphans: bool,
    pub env: EnvFn,
    /// Identifiant d'opération ajouté à chaque ligne de journal.
    pub op: String,
}

impl SyncOptions {
    fn var(&self, k: &str) -> String {
        (self.env)(k).unwrap_or_default()
    }
}

/// Variables d'environnement absentes (noms seulement) pour ce plan.
pub fn missing_secrets(p: &Plan, env: &dyn Fn(&str) -> Option<String>) -> Vec<String> {
    let mut seen = BTreeSet::new();
    let mut missing = vec![];
    let mut need = |n: String| {
        if env(&n).unwrap_or_default().is_empty() && seen.insert(n.clone()) {
            missing.push(n);
        }
    };
    if !p.jobs.is_empty() {
        need(envv::DATABASUS_EMAIL.into());
        need(envv::DATABASUS_PASSWORD.into());
    }
    if !p.files.is_empty() {
        need(envv::ZEROBYTE_API_KEY.into());
    }
    for f in &p.files {
        need(envv::healthchecks_api_key_var(&f.namespace));
        need(envv::s3_access_var(&f.storage));
        need(envv::s3_secret_var(&f.storage));
        need(envv::restic_password_var(&f.storage));
    }
    for j in &p.jobs {
        need(envv::healthchecks_api_key_var(&j.namespace));
        need(envv::s3_access_var(&j.storage));
        need(envv::s3_secret_var(&j.storage));
        // DBADMIN_<JOB>_* : repli facultatif (les identifiants viennent de Coolify).
    }
    missing.sort();
    missing
}

/// Ce que Healthchecks doit connaître d'un job, `database` (ping par webhook Databasus) ou `files` (ping par destination Zerobyte).
struct CheckJob {
    key: String,
    slug: String,
    name: String,
    cron: String,
    tz: String,
    grace_secs: u32,
    channels: Vec<AlertChannel>,
    channels_defined: bool,
    files: bool,
}

/// Planning du check Healthchecks, dans le fuseau d'origine (natif, suit l'heure d'été). Un plan sans `cron_local` retombe sur le
/// cron UTC.
fn local_cron(j: &JobPlan) -> String {
    if j.local_cron.is_empty() {
        j.cron.clone()
    } else {
        j.local_cron.clone()
    }
}
fn timezone_of(j: &JobPlan) -> String {
    if j.local_cron.is_empty() || j.timezone.is_empty() {
        "UTC".into()
    } else {
        j.timezone.clone()
    }
}
/// Libellé du job (ancien format « Sauvegarde <clé> » si le plan n'en porte pas).
fn check_name(j: &JobPlan) -> String {
    if j.name.is_empty() {
        format!("Sauvegarde {}", j.key)
    } else {
        j.name.clone()
    }
}
fn job_name(j: &JobPlan) -> String {
    if j.name.is_empty() {
        j.key.clone()
    } else {
        j.name.clone()
    }
}

fn check_of_job(j: &JobPlan) -> CheckJob {
    CheckJob {
        key: j.key.clone(),
        slug: j.slug.clone(),
        name: check_name(j),
        cron: local_cron(j),
        tz: timezone_of(j),
        grace_secs: j.grace_secs,
        channels: j.channels.clone(),
        channels_defined: j.channels_defined,
        files: false,
    }
}

fn check_of_files(f: &FilesPlan) -> CheckJob {
    CheckJob {
        key: f.key.clone(),
        slug: f.slug.clone(),
        name: f.name.clone(),
        cron: f.cron.clone(),
        tz: if f.timezone.is_empty() {
            "UTC".into()
        } else {
            f.timezone.clone()
        },
        grace_secs: f.grace_secs,
        channels: f.channels.clone(),
        channels_defined: f.channels_defined,
        files: true,
    }
}

fn check_spec(ns: &NamespacePlan, j: &CheckJob) -> Spec {
    let mut s = Spec {
        name: j.name.clone(),
        slug: j.slug.clone(),
        tags: format!("{TAG_MANAGED} databasus {}", ns.key),
        desc: "Géré par cloud-infra-deployer d'après jobs.yaml : ne pas modifier à la main".into(),
        schedule: j.cron.clone(),
        tz: j.tz.clone(),
        grace_secs: j.grace_secs,
        methods: "POST".into(),
        filter_http_body: true,
        success_kw: WORD_SUCCESS.into(),
        failure_kw: WORD_FAILURE.into(),
        ..Default::default()
    };
    if j.files {
        // Zerobyte envoie un message libre (destination « generic ») : pas de filtre sur le corps, le succès est un ping simple,
        // l'échec un ping /fail.
        s.tags = format!("{TAG_MANAGED} zerobyte {}", ns.key);
        s.methods.clear();
        s.filter_http_body = false;
        s.success_kw.clear();
        s.failure_kw.clear();
    }
    s
}

/// « rattacherait / rattaché : canal e-mail (5dff4735…) » : identifiants abrégés, jamais d'adresse.
fn channel_detail(spec: &Spec, simulation: bool) -> String {
    if !spec.channels_set || spec.channels.is_empty() {
        return String::new();
    }
    let ab: Vec<String> = spec
        .channels
        .split(',')
        .map(|id| {
            if id.chars().count() > 8 {
                format!("{}…", id.chars().take(8).collect::<String>())
            } else {
                id.to_string()
            }
        })
        .collect();
    let verb = if simulation {
        "rattacherait le canal"
    } else {
        "canal rattaché"
    };
    format!("{verb} ({})", ab.join(", "))
}

fn same_set(a: &[String], b: &[String]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort();
    b.sort();
    a == b
}

fn workspace_name(ns: &NamespacePlan) -> String {
    if ns.workspace.is_empty() {
        ns.name.clone()
    } else {
        ns.workspace.clone()
    }
}

fn s3_prefix(st: &StoragePlan, ns: &str) -> String {
    format!("{}/{}", st.prefix.trim_matches('/'), ns)
        .trim_matches('/')
        .to_string()
}

fn notifier_name(j: &JobPlan) -> String {
    format!("ping-{}", j.slug)
}

fn wanted_webhook(url: &str) -> Webhook {
    Webhook {
        kind: "WEBHOOK".into(),
        webhook_url: url.into(),
        webhook_method: "POST".into(),
        body_template: r#"{"heading":"{{heading}}","message":"{{message}}"}"#.into(),
        headers: vec![],
        accepted_categories: TRIGGERS.iter().map(|s| s.to_string()).collect(),
    }
}

fn db_settings(j: &JobPlan, base: &str, user: &str, password: &str) -> DbSettings {
    let mut r = DbSettings {
        host: j.host.clone(),
        port: j.port,
        username: user.into(),
        password: password.into(),
        database: base.into(),
        cpu_count: 1,
        ..Default::default()
    };
    if j.kind == "mongodb" {
        r.kind = "MONGODB".into();
        r.auth_database = if j.auth_database.is_empty() {
            MONGO_AUTH_DB.into()
        } else {
            j.auth_database.clone()
        };
        r.is_direct_connection = j.direct_connection;
    } else {
        r.kind = "POSTGRES_LOGICAL".into();
        r.ssl_mode = SSL_MODE.into();
    }
    r
}

fn wanted_config(j: &JobPlan, storage_id: &str) -> BackupConfig {
    let r = j.retention;
    BackupConfig {
        database_id: String::new(),
        is_backups_enabled: true,
        storage_id: Some(storage_id.into()),
        encryption: ENCRYPTION.into(),
        settings: BackupSettings {
            kind: "LOGICAL".into(),
            schedule: Schedule {
                kind: "CRON".into(),
                cron_expression: j.cron.clone(),
            },
            retention: GfsRetention {
                policy: "GFS".into(),
                period: RETENTION_PERIOD.into(),
                count: 7,
                gfs_hours: r.hourly,
                gfs_days: r.daily,
                gfs_weeks: r.weekly,
                gfs_months: r.monthly,
                gfs_years: r.yearly,
            },
            is_retry_if_failed: true,
            max_failed_tries_count: MAX_TRIES,
            notification_triggers: TRIGGERS.iter().map(|s| s.to_string()).collect(),
        },
    }
}

fn config_differences(g: &BackupConfig, v: &BackupConfig) -> Vec<&'static str> {
    let mut d = vec![];
    if g.is_backups_enabled != v.is_backups_enabled {
        d.push("activation");
    }
    if g.storage_id.is_none() || v.storage_id.is_none() || g.storage_id != v.storage_id {
        d.push("stockage");
    }
    if g.encryption != v.encryption {
        d.push("chiffrement");
    }
    let (gs, vs) = (&g.settings, &v.settings);
    if gs.kind != vs.kind
        || gs.schedule.kind != vs.schedule.kind
        || gs.schedule.cron_expression != vs.schedule.cron_expression
    {
        d.push("planning");
    }
    let (gr, vr) = (&gs.retention, &vs.retention);
    if gr.policy != vr.policy
        || gr.gfs_hours != vr.gfs_hours
        || gr.gfs_days != vr.gfs_days
        || gr.gfs_weeks != vr.gfs_weeks
        || gr.gfs_months != vr.gfs_months
        || gr.gfs_years != vr.gfs_years
    {
        d.push("rétention");
    }
    if gs.is_retry_if_failed != vs.is_retry_if_failed
        || gs.max_failed_tries_count != vs.max_failed_tries_count
    {
        d.push("reprises");
    }
    if !same_set(&gs.notification_triggers, &vs.notification_triggers) {
        d.push("notifications");
    }
    d
}

pub(super) struct Pair {
    user: String,
    password: String,
    origin: String,
}

pub(super) struct Synchro<'a> {
    pub(super) p: &'a Plan,
    pub(super) d: &'a SyncDeps,
    pub(super) o: &'a SyncOptions,
    pub(super) r: &'a mut Report,
    /// Identifiants déjà lus, par groupe (les jobs qui partagent un serveur ne lisent qu'une fois).
    cache: BTreeMap<String, Pair>,
    /// uuid du check Healthchecks de chaque job, par slug.
    pub(super) uuids: BTreeMap<String, String>,
    pub(super) create_schedules: bool,
    pub(super) remove_old: bool,
    pub(super) adopt_repository: bool,
}

/// Applique le plan. En simulation, aucune écriture : seules des lectures (et la connexion). Le rapport est rempli au fil de l'eau :
/// il reste exploitable si l'appelant interrompt la future (délai global).
pub async fn synchronize(
    p: &Plan,
    d: &SyncDeps,
    o: &SyncOptions,
    r: &mut Report,
) -> Result<(), BackupError> {
    r.dry_run = o.dry_run;
    r.sha256 = p.sha256.clone();
    let env = |k: &str| (o.env)(k);
    let missing = missing_secrets(p, &env);
    if !missing.is_empty() {
        return Err(BackupError::config(format!(
            "variables d'environnement absentes : {}",
            missing.join(", ")
        )));
    }
    // Une même clé d'API pour deux namespaces rangerait les checks de l'un dans le projet de l'autre : refus avant toute écriture.
    let mut seen: BTreeMap<String, String> = BTreeMap::new();
    for ns in &p.namespaces {
        let name = envv::healthchecks_api_key_var(&ns.key);
        let v = o.var(&name);
        if v.is_empty() {
            continue;
        }
        if let Some(other) = seen.get(&v) {
            return Err(BackupError::config(format!("{other} et {name} contiennent la même clé d'API Healthchecks : chaque namespace doit avoir la clé de son propre projet")));
        }
        seen.insert(v, name);
    }
    let (mut create, mut remove, mut adopt) = (true, false, false);
    if !p.files.is_empty() {
        create = switch(
            env(envv::ZEROBYTE_CREATE_SCHEDULES).as_deref(),
            envv::ZEROBYTE_CREATE_SCHEDULES,
        )
        .map_err(BackupError::Config)?;
        remove = switch(
            env(envv::ZEROBYTE_REMOVE_OLD).as_deref(),
            envv::ZEROBYTE_REMOVE_OLD,
        )
        .map_err(BackupError::Config)?;
        if remove && !create {
            return Err(BackupError::config(format!(
                "{}=true avec {}=false refusé : on couperait les anciennes sauvegardes sans que les nouvelles existent",
                envv::ZEROBYTE_REMOVE_OLD,
                envv::ZEROBYTE_CREATE_SCHEDULES
            )));
        }
        adopt = switch(
            env(envv::ZEROBYTE_ADOPT_REPOSITORY).as_deref(),
            envv::ZEROBYTE_ADOPT_REPOSITORY,
        )
        .map_err(BackupError::Config)?;
    }
    let mut s = Synchro {
        p,
        d,
        o,
        r,
        cache: BTreeMap::new(),
        uuids: BTreeMap::new(),
        create_schedules: create,
        remove_old: remove,
        adopt_repository: adopt,
    };
    s.run().await
}

impl Synchro<'_> {
    async fn run(&mut self) -> Result<(), BackupError> {
        let (p, d, o) = (self.p, self.d, self.o);
        let mode = if o.dry_run {
            "simulation"
        } else {
            "application"
        };
        tracing::info!(op = %o.op, mode, jobs = p.jobs.len(), fichiers = p.files.len(), namespaces = p.namespaces.len(),
            orphelins_supprimes = o.delete_orphans, "🚀 synchronisation des sauvegardes");
        if !p.files.is_empty() && d.zerobyte.is_none() {
            return Err(BackupError::config("le plan contient des jobs `files` mais aucun client Zerobyte n'est configuré (zerobyte_url de ressources.yaml)"));
        }
        let mut workspaces = vec![];
        if !p.jobs.is_empty() {
            let Some(dbs) = d.databasus.as_ref() else {
                return Err(BackupError::config("aucun client Databasus configuré"));
            };
            tracing::info!(op = %o.op, url = %p.databasus_url, "🔐 connexion à Databasus");
            let (email, pw) = (
                o.var(envv::DATABASUS_EMAIL),
                o.var(envv::DATABASUS_PASSWORD),
            );
            self.step_begin("Connexion à Databasus");
            if let Err(e) = dbs.connect(&email, &pw).await {
                self.log_stop("connexion à Databasus", &e);
                self.step_fail("Connexion à Databasus", &e);
                return Err(e);
            }
            let mark = self.r.elements.len();
            self.step_end("Connexion à Databasus", mark, "session ouverte");
            self.step_begin("Version de Databasus");
            match dbs.version().await {
                Ok(v) => {
                    self.r.databasus_version = v.clone();
                    tracing::info!(op = %o.op, version = %v, "🗄️ Databasus joint");
                    if v != TARGET_VERSION {
                        self.r.warnings.push(format!("Databasus {v} : le contrat de l'API est figé sur {TARGET_VERSION} (vérifier les tests de contrat avant de monter de version)"));
                    }
                    self.step_end("Version de Databasus", mark, format!("version {v}"));
                }
                Err(e) => {
                    self.step_fail("Version de Databasus", &e);
                }
            }
            self.step_begin("Lecture des espaces de travail Databasus");
            match dbs.list_workspaces().await {
                Ok(w) => {
                    let n = w.len();
                    workspaces = w;
                    self.step_end(
                        "Lecture des espaces de travail Databasus",
                        mark,
                        format!("{n} espace(s) de travail"),
                    );
                }
                Err(e) => {
                    self.log_stop("liste des workspaces Databasus", &e);
                    self.step_fail("Lecture des espaces de travail Databasus", &e);
                    return Err(e);
                }
            }
        }
        for ns in &p.namespaces {
            let jobs: Vec<&JobPlan> = p.jobs.iter().filter(|j| j.namespace == ns.key).collect();
            let files: Vec<&FilesPlan> = p.files.iter().filter(|f| f.namespace == ns.key).collect();
            if jobs.len() + files.len() == 0 {
                continue;
            }
            tracing::info!(op = %o.op, namespace = %ns.key, jobs = jobs.len(), fichiers = files.len(), "📦 namespace");
            let mut checks: Vec<CheckJob> = jobs.iter().map(|j| check_of_job(j)).collect();
            checks.extend(files.iter().map(|f| check_of_files(f)));
            let name = format!("Healthchecks · {}", ns.key);
            self.step_begin(&name);
            let mark = self.r.elements.len();
            self.checks(ns, &checks).await;
            self.step_end(&name, mark, format!("{} check(s) attendu(s)", checks.len()));
            if !jobs.is_empty() {
                tracing::info!(op = %o.op, namespace = %ns.key, "🗄️ Databasus");
                let name = format!("Databasus · {}", ns.key);
                self.step_begin(&name);
                let mark = self.r.elements.len();
                self.databasus(ns, &jobs, &workspaces).await;
                self.step_end(&name, mark, format!("{} job(s) database", jobs.len()));
            }
        }
        if !p.files.is_empty() {
            tracing::info!(op = %o.op, url = %p.zerobyte_url, "📁 Zerobyte");
            self.step_begin("Zerobyte (fichiers)");
            let mark = self.r.elements.len();
            zerobyte::sync_files(self).await;
            self.step_end(
                "Zerobyte (fichiers)",
                mark,
                format!("{} job(s) files", p.files.len()),
            );
        }
        for a in &self.r.warnings {
            tracing::warn!(op = %o.op, "⚠️ {a}");
        }
        tracing::info!(op = %o.op, bilan = ?self.r.counts(), echecs = self.r.failures, "🏁 synchronisation terminée");
        let failed: Vec<String> = self
            .r
            .elements
            .iter()
            .filter(|e| e.action == act::FAILED)
            .map(|e| {
                let ns = if e.namespace.is_empty() {
                    String::new()
                } else {
                    format!(" (namespace {})", e.namespace)
                };
                format!("{} {}{ns} : {}", e.kind, e.key, e.detail)
            })
            .collect();
        if let Some(h) = &self.r.sink {
            h.0.begin("Bilan de la synchronisation");
            let mut o = crate::StepOutcome::ok(format!(
                "{} élément(s), {} échec(s), {} orphelin(s)",
                self.r.elements.len(),
                self.r.failures,
                self.r
                    .elements
                    .iter()
                    .filter(|e| e.action == act::ORPHAN)
                    .count()
            ));
            o.elements = self
                .r
                .elements
                .iter()
                .filter(|e| e.action == act::FAILED || e.action == act::ORPHAN)
                .map(step_element)
                .collect();
            if self.r.failures > 0 {
                o.status = deployer_domain::StepStatus::Failed;
            }
            h.0.end("Bilan de la synchronisation", o);
        }
        if self.r.failures > 0 {
            return Err(BackupError::config(format!(
                "{} élément(s) en échec : {}",
                self.r.failures,
                failed.join(" ; ")
            )));
        }
        Ok(())
    }

    fn step_begin(&self, name: &str) {
        if let Some(h) = &self.r.sink {
            h.0.begin(name);
        }
    }

    /// Ferme l'étape : les éléments ajoutés depuis `mark` y sont rattachés ; un échec les fait passer l'étape en échec.
    fn step_end(&self, name: &str, mark: usize, detail: impl Into<String>) {
        let Some(h) = &self.r.sink else { return };
        let els: Vec<_> = self.r.elements[mark..].iter().map(step_element).collect();
        let failed = els
            .iter()
            .filter(|e| e.status == deployer_domain::StepStatus::Failed)
            .count();
        let mut detail: String = detail.into();
        if failed > 0 {
            detail = format!("{detail} · {failed} échec(s)");
        }
        let mut o = crate::StepOutcome::ok(detail).with_elements(els);
        if failed > 0 {
            o.status = deployer_domain::StepStatus::Failed;
        }
        h.0.end(name, o);
    }

    fn step_fail(&self, name: &str, e: &BackupError) {
        if let Some(h) = &self.r.sink {
            h.0.end(name, crate::StepOutcome::failed(e.reduced(&self.o.op)));
        }
    }

    fn log_stop(&self, step: &str, e: &BackupError) {
        let (code, _) = e.classify().unwrap_or(("", ""));
        tracing::error!(op = %self.o.op, etape = step, code, erreur = %e, delai_global = e.is_timeout(), "❌ arrêt de la synchronisation");
    }

    /// Ajoute un élément au rapport et le journalise (erreur pour un échec, info sinon).
    pub(super) fn add(&mut self, e: Element) {
        let (op, a) = (self.o.op.clone(), e.action.clone());
        if a == act::FAILED {
            tracing::error!(op = %op, r#type = %e.kind, cle = %e.key, namespace = %e.namespace, detail = %e.detail, "❌ {} {} en échec", e.kind, e.key);
        } else {
            tracing::info!(op = %op, r#type = %e.kind, cle = %e.key, namespace = %e.namespace, action = %a, detail = %e.detail, "{} {} {} : {}", emoji(&a), e.kind, e.key, a);
        }
        self.r.push(e);
    }

    fn el(kind: &str, key: &str, ns: &str, action: &str, detail: impl Into<String>) -> Element {
        Element {
            kind: kind.into(),
            key: key.into(),
            namespace: ns.into(),
            action: action.into(),
            detail: detail.into(),
            project_id: String::new(),
        }
    }

    /// Échec : cause technique (délai, réseau, réponse d'une API) = détail complet dans les journaux, résumé court pour l'appelant ;
    /// erreur de configuration : détail conservé, il est actionnable.
    pub(super) fn fail(&mut self, kind: &str, key: &str, ns: &str, err: &BackupError) {
        let (code, _) = err.classify().unwrap_or(("", ""));
        tracing::error!(op = %self.o.op, phase = %format!("synchronisation {kind}"), ressource = key, code, technique = err.classify().is_some(),
            erreur = %err, namespace = ns, "❌ synchronisation {kind} : {key}");
        let detail = err.reduced(&self.o.op);
        self.add(Self::el(kind, key, ns, act::FAILED, detail));
    }

    pub(super) fn simulate(&self, created: bool) -> &'static str {
        match (created, self.o.dry_run) {
            (true, true) => act::SIM_CREATED,
            (true, false) => act::CREATED,
            (false, true) => act::SIM_UPDATED,
            (false, false) => act::UPDATED,
        }
    }

    fn namespace_of_slug(&self, slug: &str) -> Option<&str> {
        self.p
            .jobs
            .iter()
            .find(|j| j.slug == slug)
            .map(|j| j.namespace.as_str())
            .or_else(|| {
                self.p
                    .files
                    .iter()
                    .find(|f| f.slug == slug)
                    .map(|f| f.namespace.as_str())
            })
    }

    fn note_uuid(&mut self, slug: &str, uuid: &str) {
        if !uuid.is_empty() {
            self.uuids.insert(slug.into(), uuid.into());
        }
    }

    // ---- Healthchecks.io ----

    async fn checks(&mut self, ns: &NamespacePlan, jobs: &[CheckJob]) {
        let hc: Arc<dyn HealthchecksPort> = self
            .d
            .hc
            .client(&self.o.var(&envv::healthchecks_api_key_var(&ns.key)));
        let project = if ns.healthchecks_project.is_empty() {
            ns.name.clone()
        } else {
            ns.healthchecks_project.clone()
        };
        if !ns.healthchecks_project_id.is_empty() {
            let mut info = ProjectInfo {
                namespace: ns.key.clone(),
                name: project.clone(),
                id: ns.healthchecks_project_id.clone(),
                ..Default::default()
            };
            if !self.p.healthchecks_site_url.is_empty() {
                info.link = format!(
                    "{}/projects/{}/checks/",
                    self.p.healthchecks_site_url, ns.healthchecks_project_id
                );
            }
            info.jobs = jobs.iter().map(|j| j.key.clone()).collect();
            tracing::info!(op = %self.o.op, namespace = %ns.key, projet = %project, id = %info.id, lien = %info.link,
                jobs = %info.jobs.join(","), cle_api = %envv::healthchecks_api_key_var(&ns.key), "🩺 projet Healthchecks");
            self.r.projects.push(info);
        }
        let mut channels: Vec<Channel> = vec![];
        let no_channel = jobs.iter().filter(|j| j.channels.is_empty()).count();
        if jobs.iter().any(|j| !j.channels.is_empty()) {
            match hc.channels().await {
                Ok(c) => channels = c,
                Err(e) => {
                    self.fail("check", "(canaux)", &ns.key, &e);
                    return;
                }
            }
        }
        if no_channel > 0 {
            let msg = format!("namespace {} : {no_channel} job(s) sans canal d'alerte : les échecs ne seront pas notifiés", ns.key);
            tracing::warn!(op = %self.o.op, namespace = %ns.key, "⚠️ {msg}");
            self.r.warnings.push(msg);
        }
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        for j in jobs {
            wanted.insert(j.slug.clone());
            let mut spec = check_spec(ns, j);
            if j.channels_defined {
                // clé absente : « channels » non envoyé, canaux d'un check existant inchangés ; liste vide : canaux retirés
                match resolve_channels(&j.channels, &channels, &project) {
                    Ok(ids) => {
                        spec.channels = ids;
                        spec.channels_set = true;
                    }
                    Err(e) => {
                        self.fail("check", &j.slug, &ns.key, &e);
                        continue;
                    }
                }
            }
            let existing = match hc.read(&j.slug).await {
                Ok(c) => c,
                Err(e) => {
                    self.fail("check", &j.slug, &ns.key, &e);
                    continue;
                }
            };
            if existing.as_ref().is_some_and(|c| c.has_tag(TAG_CRONS)) {
                let e = BackupError::config(format!("le check de ce slug appartient aux crons applicatifs (tag {TAG_CRONS}) : jamais écrasé par les sauvegardes"));
                self.fail("check", &j.slug, &ns.key, &e);
                continue;
            }
            let mut el = Self::el("check", &j.slug, &ns.key, "", "");
            el.project_id = ns.healthchecks_project_id.clone();
            match existing {
                None => {
                    if !self.o.dry_run {
                        match hc.upsert(&spec).await {
                            Ok((n, _)) => self.note_uuid(&j.slug, &n.uuid),
                            Err(e) => {
                                self.fail("check", &j.slug, &ns.key, &e);
                                continue;
                            }
                        }
                    }
                    el.action = self.simulate(true).into();
                    el.detail = channel_detail(&spec, self.o.dry_run);
                }
                Some(ck) => {
                    self.note_uuid(&j.slug, &ck.uuid);
                    let diff = spec.differences(&ck);
                    if diff.is_empty() {
                        el.action = act::UNCHANGED.into();
                    } else {
                        if !self.o.dry_run {
                            if let Err(e) = hc.upsert(&spec).await {
                                self.fail("check", &j.slug, &ns.key, &e);
                                continue;
                            }
                        }
                        el.action = self.simulate(false).into();
                        el.detail = diff.join(", ");
                        let cd = channel_detail(&spec, self.o.dry_run);
                        if !cd.is_empty() && diff.contains(&"channels") {
                            el.detail += &format!(" ; {cd}");
                        }
                    }
                }
            }
            self.add(el);
        }
        let all = match hc.list().await {
            Ok(a) => a,
            Err(e) => {
                self.fail("check", "(liste)", &ns.key, &e);
                return;
            }
        };
        for ck in all {
            if wanted.contains(&ck.slug) || !ck.is_managed() || ck.has_tag(TAG_CRONS) {
                continue; // jamais un check des crons applicatifs, même s'il portait aussi la marque des sauvegardes
            }
            let mut e = Self::el(
                "check",
                &ck.slug,
                &ns.key,
                act::ORPHAN,
                "marqué cloud-infra-deployer, absent de jobs.yaml",
            );
            e.project_id = ns.healthchecks_project_id.clone();
            let mut misplaced = false;
            match self.namespace_of_slug(&ck.slug).map(String::from) {
                Some(other) if other != ns.key => {
                    // jamais supprimé automatiquement : à déplacer ou supprimer à la main après vérification
                    misplaced = true;
                    e.detail = format!("mal rangé : le job de ce slug appartient au namespace {other}, ce check est dans le projet du namespace {}", ns.key);
                    let msg = format!("check {:?} : {}", ck.slug, e.detail);
                    tracing::warn!(op = %self.o.op, namespace = %ns.key, "⚠️ {msg}");
                    self.r.warnings.push(msg);
                }
                None => self.r.warnings.push(format!(
                    "check {:?} du projet du namespace {} : marqué cloud-infra-deployer mais sans job dans jobs.yaml (orphelin)",
                    ck.slug, ns.key
                )),
                _ => {}
            }
            if self.o.delete_orphans && !self.o.dry_run && !misplaced {
                if let Err(err) = hc.delete(&ck.uuid).await {
                    self.fail("check", &ck.slug, &ns.key, &err);
                    continue;
                }
                e.action = act::DELETED.into();
            }
            self.add(e);
        }
    }

    // ---- Databasus ----

    fn dbs(&self) -> Arc<dyn DatabasusPort> {
        self.d.databasus.clone().expect("client Databasus vérifié")
    }

    async fn storage(
        &mut self,
        ns: &NamespacePlan,
        ws: &str,
        key: &str,
        list: &[Storage],
    ) -> Option<String> {
        let Some(plan) = self.p.storages.iter().find(|s| s.key == key).cloned() else {
            self.fail(
                "stockage",
                key,
                &ns.key,
                &BackupError::config("stockage absent du plan"),
            );
            return None;
        };
        let wanted = S3Storage {
            kind: "S3".into(),
            s3_bucket: plan.bucket.clone(),
            s3_region: plan.region.clone(),
            s3_endpoint: plan.endpoint.clone(),
            s3_prefix: s3_prefix(&plan, &ns.key),
            is_virtual_hosted_style: !plan.path_style,
            ..Default::default()
        };
        let mut with_keys = wanted.clone();
        with_keys.s3_access_key = self.o.var(&envv::s3_access_var(key));
        with_keys.s3_secret_key = self.o.var(&envv::s3_secret_var(key));
        let Some(ex) = list.iter().rfind(|s| s.name == key) else {
            let mut id = "(à créer)".to_string();
            if !self.o.dry_run && !ws.is_empty() {
                match self.dbs().create_storage(ws, key, &with_keys).await {
                    Ok(s) => id = s.id,
                    Err(e) => {
                        self.fail("stockage", key, &ns.key, &e);
                        return None;
                    }
                }
            }
            let a = self.simulate(true);
            self.add(Self::el("stockage", key, &ns.key, a, ""));
            return Some(id);
        };
        let got = &ex.settings;
        let mut diff = vec![];
        if got.s3_bucket != wanted.s3_bucket {
            diff.push("bucket");
        }
        if got.s3_region != wanted.s3_region {
            diff.push("region");
        }
        if got.s3_endpoint != wanted.s3_endpoint {
            diff.push("endpoint");
        }
        if got.s3_prefix != wanted.s3_prefix {
            diff.push("prefix");
        }
        if got.is_virtual_hosted_style != wanted.is_virtual_hosted_style {
            diff.push("virtual-hosted");
        }
        if diff.is_empty() {
            self.add(Self::el("stockage", key, &ns.key, act::UNCHANGED, ""));
            return Some(ex.id.clone());
        }
        if !self.o.dry_run {
            if let Err(e) = self.dbs().update_storage(&ex.id, key, &with_keys).await {
                self.fail("stockage", key, &ns.key, &e);
                return None;
            }
        }
        let a = self.simulate(false);
        self.add(Self::el("stockage", key, &ns.key, a, diff.join(", ")));
        Some(ex.id.clone())
    }

    /// `<domaine de ping>/<uuid du check>` ; vide si le check n'existe pas encore (simulation).
    fn ping_url(&self, j: &JobPlan) -> String {
        match self.uuids.get(&j.slug) {
            Some(u) if !u.is_empty() => format!("{}/{u}", self.p.healthchecks_ping_url),
            _ => String::new(),
        }
    }

    async fn notifier(
        &mut self,
        ns: &NamespacePlan,
        ws: &str,
        j: &JobPlan,
        list: &[Notifier],
    ) -> Option<String> {
        let name = notifier_name(j);
        let url = self.ping_url(j);
        if url.is_empty() && !self.o.dry_run {
            self.fail("notifier", &name, &ns.key, &BackupError::config("uuid du check Healthchecks inconnu : le check n'a pas pu être créé ou lu (voir l'élément check)"));
            return None;
        }
        let wanted = wanted_webhook(&url);
        let Some(ex) = list.iter().rfind(|n| n.name == name) else {
            let mut id = "(à créer)".to_string();
            if !self.o.dry_run && !ws.is_empty() {
                match self.dbs().create_notifier(ws, &name, &wanted).await {
                    Ok(n) => id = n.id,
                    Err(e) => {
                        self.fail("notifier", &name, &ns.key, &e);
                        return None;
                    }
                }
            }
            let a = self.simulate(true);
            self.add(Self::el("notifier", &name, &ns.key, a, ""));
            return Some(id);
        };
        let g = &ex.settings;
        let mut diff = vec![];
        if !url.is_empty() && g.webhook_url != wanted.webhook_url {
            diff.push("url");
        }
        if g.webhook_method != wanted.webhook_method {
            diff.push("méthode");
        }
        if g.body_template != wanted.body_template {
            diff.push("corps");
        }
        if !g.headers.is_empty() {
            diff.push("en-têtes");
        }
        if !same_set(&g.accepted_categories, &wanted.accepted_categories) {
            diff.push("catégories");
        }
        if diff.is_empty() {
            self.add(Self::el("notifier", &name, &ns.key, act::UNCHANGED, ""));
            return Some(ex.id.clone());
        }
        if !self.o.dry_run {
            if let Err(e) = self.dbs().update_notifier(&ex.id, &name, &wanted).await {
                self.fail("notifier", &name, &ns.key, &e);
                return None;
            }
        }
        let a = self.simulate(false);
        self.add(Self::el("notifier", &name, &ns.key, a, diff.join(", ")));
        Some(ex.id.clone())
    }

    /// Pour un échec d'authentification MongoDB, journalise un diagnostic sans secret et ajoute au message court la cause probable.
    fn annotate_auth(&self, j: &JobPlan, user: &str, err: BackupError) -> BackupError {
        let t = err.to_string();
        if t.contains("25006") || t.contains("read-only transaction") {
            return err.annotate("la base est en lecture seule (réplique ?) : définir compte_lecture_seule: utiliser_existant pour ce job");
        }
        if j.kind != "mongodb"
            || !(t.contains("AuthenticationFailed") || t.contains("unable to authenticate"))
        {
            return err;
        }
        let auth = if j.auth_database.is_empty() {
            MONGO_AUTH_DB
        } else {
            &j.auth_database
        };
        let masked = match user.chars().next() {
            Some(c) => format!("{c}… ({} caractères)", user.chars().count()),
            None => "(vide)".into(),
        };
        tracing::error!(op = %self.o.op, job = %j.key, auth_source = auth, utilisateur = %masked, hote_port = %format!("{}:{}", j.host, j.port),
            connexion_directe = j.direct_connection, "❌ authentification MongoDB refusée : authSource, utilisateur ou mot de passe ?");
        err.annotate(format!("échec d'authentification MongoDB : vérifier l'utilisateur, le mot de passe et la base d'authentification (auth_database, actuellement « {auth} »)"))
    }

    /// Compte administrateur du job : variables `DBADMIN_<JOB>_*` si elles sont toutes les deux présentes (repli), sinon variables de
    /// la ressource Coolify de la stack de la source, sinon erreur. Une valeur lue n'est jamais journalisée ; seule l'origine l'est.
    async fn credentials(&mut self, j: &JobPlan) -> Result<(String, String), BackupError> {
        let (u, m) = (
            self.o.var(&envv::admin_user_var(&j.key)),
            self.o.var(&envv::admin_password_var(&j.key)),
        );
        if !u.is_empty() && !m.is_empty() {
            let o = format!(
                "variables DBADMIN_{}_* de la gateway (repli)",
                j.key.to_uppercase().replace('-', "_")
            );
            self.origin(j, &o);
            return Ok((u, m));
        }
        let Some(reader) = self.d.variables.clone() else {
            return Err(BackupError::config(format!(
                "identifiants de la base absents : aucune lecture Coolify configurée (sauvegardes.ressources de ressources.yaml) ; repli : {} et {}",
                envv::admin_user_var(&j.key),
                envv::admin_password_var(&j.key)
            )));
        };
        let c = &j.credentials;
        let key = format!(
            "{:?}|{}|{}",
            c.resources,
            c.user.join(","),
            c.password.join(",")
        );
        if let Some(p) = self.cache.get(&key) {
            let (user, pw, origin) = (p.user.clone(), p.password.clone(), p.origin.clone());
            self.origin(j, &origin);
            return Ok((user, pw));
        }
        let (user, user_origin): (VarValue, String) = match reader.read(&c.resources, &c.user).await
        {
            Ok(v) => {
                let o = format!("{} (ressource {})", v.variable, v.resource);
                (v, o)
            }
            Err(VarError::Absent(_)) if !c.declared_user.is_empty() => (
                VarValue {
                    value: c.declared_user.clone(),
                    ..Default::default()
                },
                "déclaré dans le dépôt (compose, stack.env) ou défaut de l'image".into(),
            ),
            Err(e) => return Err(BackupError::config(format!("utilisateur de la base : {e}"))),
        };
        let pw = reader
            .read(&c.resources, &c.password)
            .await
            .map_err(|e| BackupError::config(format!("mot de passe de la base : {e}")))?;
        let origin = format!(
            "utilisateur ← {user_origin} ; mot de passe ← {} (ressource {})",
            pw.variable, pw.resource
        );
        let (uv, pv) = (user.value.trim().to_string(), pw.value.trim().to_string());
        self.cache.insert(
            key,
            Pair {
                user: uv.clone(),
                password: pv.clone(),
                origin: origin.clone(),
            },
        );
        self.origin(j, &origin);
        tracing::info!(op = %self.o.op, job = %j.key, origine = %origin, utilisateur_longueur = uv.chars().count(), utilisateur_source = %user.source,
            mdp_longueur = pv.chars().count(), mdp_source = %pw.source, mdp_reference_resolue = pw.reference && pw.source == "real_value",
            mdp_guillemets_retires = pw.unquoted, mdp_caracteres_speciaux = has_special_chars(&pv), "🔑 identifiants de la base lus dans Coolify");
        Ok((uv, pv))
    }

    fn origin(&mut self, j: &JobPlan, o: &str) {
        if !self.r.credentials.iter().any(|x| x.job == j.key) {
            self.r.credentials.push(Origin {
                job: j.key.clone(),
                origin: o.into(),
            });
        }
    }

    /// Compte utilisé par Databasus : un compte en lecture seule créé sur la base (sauf `utiliser_existant`).
    async fn limited_account(
        &mut self,
        j: &JobPlan,
        ws: &str,
        base: &str,
    ) -> Result<(String, String, String), BackupError> {
        let (user, pw) = self.credentials(j).await?;
        tracing::info!(op = %self.o.op, hote_port = %format!("{}:{}", j.host, j.port), chemin = %j.path, namespace = %j.namespace,
            "🗄️ base {} : hôte fourni à Databasus", j.key);
        let admin = db_settings(j, base, &user, &pw);
        if j.readonly_account != "creer" {
            return Ok((
                admin.username,
                admin.password,
                "compte administrateur conservé (compte_lecture_seule: utiliser_existant)".into(),
            ));
        }
        let dbs = self.dbs();
        let v = dbs
            .check_limited_account(ws, &admin)
            .await
            .map_err(|e| self.annotate_auth(j, &user, e))?;
        if !v.is_advisable {
            return Ok((
                admin.username,
                admin.password,
                "le compte fourni est déjà limité".into(),
            ));
        }
        let c = dbs
            .create_limited_account(ws, &admin)
            .await
            .map_err(|e| self.annotate_auth(j, &user, e))?;
        Ok((
            c.username,
            c.password,
            "compte en lecture seule créé".into(),
        ))
    }

    async fn base(
        &mut self,
        ns: &NamespacePlan,
        ws: &str,
        j: &JobPlan,
        notifier_id: &str,
        list: &[Database],
    ) -> Option<(String, bool)> {
        let base = j.database.clone();
        let name = job_name(j);
        let mut ex = list.iter().rfind(|d| d.name == name);
        if ex.is_none() && name != j.key {
            ex = list.iter().rfind(|d| d.name == j.key); // ancien nom (clé du job) : renommé à la synchronisation
        }
        let notifiers: Vec<String> = if !notifier_id.is_empty() && !notifier_id.starts_with('(') {
            vec![notifier_id.into()]
        } else {
            vec![]
        };
        let Some(ex) = ex else {
            let mut id = "(à créer)".to_string();
            let mut detail = "compte en lecture seule à créer".to_string();
            if !self.o.dry_run
                && !ws.is_empty()
                && !ws.starts_with('(')
                && (notifier_id.is_empty() || !notifier_id.starts_with('('))
            {
                let (u, m, d) = match self.limited_account(j, ws, &base).await {
                    Ok(x) => x,
                    Err(e) => {
                        self.fail("base", &j.key, &ns.key, &e);
                        return None;
                    }
                };
                match self
                    .dbs()
                    .create_database(ws, &name, &db_settings(j, &base, &u, &m), &notifiers)
                    .await
                {
                    Ok(b) => {
                        id = b.id;
                        detail = d;
                    }
                    Err(e) => {
                        let e = self.annotate_auth(j, &u, e);
                        self.fail("base", &j.key, &ns.key, &e);
                        return None;
                    }
                }
            }
            let a = self.simulate(true);
            self.add(Self::el("base", &j.key, &ns.key, a, detail));
            return Some((id, false));
        };
        let g = &ex.settings;
        let mut diff = vec![];
        if ex.name != name {
            diff.push("nom");
        }
        if g.host != j.host {
            diff.push("hôte");
        }
        if g.port != j.port {
            diff.push("port");
        }
        if g.database != base {
            diff.push("base");
        }
        if !same_set(&ex.notifier_ids, &notifiers) {
            diff.push("notifiers");
        }
        if diff.is_empty() {
            self.add(Self::el("base", &j.key, &ns.key, act::UNCHANGED, ""));
            return Some((ex.id.clone(), true));
        }
        if !self.o.dry_run {
            // même adresse : le serveur conserve le mot de passe stocké
            let (mut user, mut pw) = (g.username.clone(), String::new());
            if g.host != j.host || g.port != j.port {
                // autre adresse : le secret doit être renvoyé, donc un nouveau compte
                match self.limited_account(j, ws, &base).await {
                    Ok((u, m, _)) => {
                        user = u;
                        pw = m;
                    }
                    Err(e) => {
                        self.fail("base", &j.key, &ns.key, &e);
                        return None;
                    }
                }
            }
            if let Err(e) = self
                .dbs()
                .update_database(
                    &ex.id,
                    &name,
                    &db_settings(j, &base, &user, &pw),
                    &notifiers,
                )
                .await
            {
                let e = self.annotate_auth(j, &user, e);
                self.fail("base", &j.key, &ns.key, &e);
                return None;
            }
        }
        let a = self.simulate(false);
        self.add(Self::el("base", &j.key, &ns.key, a, diff.join(", ")));
        Some((ex.id.clone(), true))
    }

    async fn schedule(
        &mut self,
        ns: &NamespacePlan,
        j: &JobPlan,
        base_id: &str,
        storage_id: &str,
        base_existed: bool,
    ) {
        let wanted = wanted_config(j, storage_id);
        let mut diff: Vec<&str> = vec![];
        if base_existed && !base_id.starts_with('(') && !storage_id.starts_with('(') {
            match self.dbs().read_backup_config(base_id).await {
                Ok(g) => diff = config_differences(&g, &wanted),
                Err(e) => {
                    self.fail("planning", &j.key, &ns.key, &e);
                    return;
                }
            }
            if diff.is_empty() {
                self.add(Self::el("planning", &j.key, &ns.key, act::UNCHANGED, ""));
                return;
            }
        }
        let creation = !base_existed;
        if base_existed && storage_id.starts_with('(') {
            diff = vec!["stockage"];
        }
        if !self.o.dry_run && !base_id.starts_with('(') && !storage_id.starts_with('(') {
            if let Err(e) = self.dbs().save_backup_config(base_id, &wanted).await {
                self.fail("planning", &j.key, &ns.key, &e);
                return;
            }
        }
        let a = self.simulate(creation);
        self.add(Self::el("planning", &j.key, &ns.key, a, diff.join(", ")));
    }

    async fn databasus(
        &mut self,
        ns: &NamespacePlan,
        jobs: &[&JobPlan],
        workspaces: &[super::databasus::Workspace],
    ) {
        let wname = workspace_name(ns);
        let mut ws = workspaces
            .iter()
            .rfind(|w| w.name == wname)
            .map(|w| w.id.clone())
            .unwrap_or_default();
        if ws.is_empty() {
            ws = "(à créer)".into();
            if !self.o.dry_run {
                match self.dbs().create_workspace(&wname).await {
                    Ok(e) => ws = e.id,
                    Err(e) => {
                        self.fail("espace", &wname, &ns.key, &e);
                        return;
                    }
                }
            }
            let a = self.simulate(true);
            self.add(Self::el("espace", &wname, &ns.key, a, ""));
        } else {
            self.add(Self::el("espace", &wname, &ns.key, act::UNCHANGED, ""));
        }
        let (mut storages, mut notifiers, mut bases) = (vec![], vec![], vec![]);
        if !ws.starts_with('(') {
            let dbs = self.dbs();
            match dbs.list_storages(&ws).await {
                Ok(v) => storages = v,
                Err(e) => return self.fail("stockage", "(liste)", &ns.key, &e),
            }
            match dbs.list_notifiers(&ws).await {
                Ok(v) => notifiers = v,
                Err(e) => return self.fail("notifier", "(liste)", &ns.key, &e),
            }
            match dbs.list_databases(&ws).await {
                Ok(v) => bases = v,
                Err(e) => return self.fail("base", "(liste)", &ns.key, &e),
            }
        }
        let mut storage_ids: BTreeMap<String, String> = BTreeMap::new();
        for j in jobs {
            if !storage_ids.contains_key(&j.storage) {
                let id = self
                    .storage(ns, &ws, &j.storage, &storages)
                    .await
                    .unwrap_or_default();
                storage_ids.insert(j.storage.clone(), id);
            }
        }
        let mut wanted: BTreeSet<String> = BTreeSet::new();
        for j in jobs {
            wanted.insert(j.key.clone());
            wanted.insert(job_name(j));
            if j.database.is_empty() {
                self.fail(
                    "base",
                    &j.key,
                    &ns.key,
                    &BackupError::config(
                        "nom de la base absent du plan (base: obligatoire dans jobs.yaml)",
                    ),
                );
                continue;
            }
            let Some(nid) = self.notifier(ns, &ws, j, &notifiers).await else {
                continue;
            };
            let Some((bid, existed)) = self.base(ns, &ws, j, &nid, &bases).await else {
                continue;
            };
            let sid = storage_ids.get(&j.storage).cloned().unwrap_or_default();
            if sid.is_empty() {
                self.fail(
                    "planning",
                    &j.key,
                    &ns.key,
                    &BackupError::config("stockage indisponible"),
                );
            } else {
                self.schedule(ns, j, &bid, &sid, existed).await;
            }
        }
        for b in &bases {
            if !wanted.contains(&b.name) {
                self.add(Self::el("base", &b.name, &ns.key, act::ORPHAN, "présente dans l'espace Databasus, absente de jobs.yaml (jamais supprimée par le deployer)"));
            }
        }
    }
}
