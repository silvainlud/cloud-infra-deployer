//! Zerobyte (jobs `files`) : port, types de l'API (contrat relevé sur la v0.47.1) et phase de synchronisation : dépôts restic (S3),
//! volumes, destinations de notification « generic » (ping Healthchecks), plannings et rattachements.
//!
//! Les objets créés par le deployer se reconnaissent à leur nom : volumes et destinations commencent par `cloud-infra/` ; un planning est
//! géré s'il porte une destination `cloud-infra/…` ou un volume `cloud-infra/…`. Seuls ces objets peuvent être supprimés (option
//! `delete_orphans`) ; les dépôts ne le sont jamais (les snapshots y vivent).

use super::sync::{action as act, Element, Synchro};
use super::BackupError;
use async_trait::async_trait;
use deployer_domain::backups::env as envv;
use deployer_domain::backups::{
    FilesPlan, Retention as PlanRetention, StoragePlan, MANAGED_PREFIX,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

/// Version de Zerobyte dont le contrat est relevé.
pub const TARGET_VERSION: &str = "0.47.1";
/// Valeur renvoyée à la place d'un secret dans les réponses de Zerobyte.
pub const SECRET_MASK: &str = "__ZEROBYTE_STORED_SECRET__";

/// Zerobyte renvoie parfois `null` pour une liste vide.
fn null_as_empty<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

fn is_zero(n: &i32) -> bool {
    *n == 0
}
fn is_false(b: &bool) -> bool {
    !*b
}

// ---- dépôts ----

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RepoConfig {
    pub backend: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub endpoint: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub bucket: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub region: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub access_key_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub secret_access_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub custom_password: String,
    #[serde(rename = "isExistingRepository", skip_serializing_if = "is_false")]
    pub is_existing: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Repository {
    pub id: String,
    pub short_id: String,
    pub name: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub config: RepoConfig,
    pub compression_mode: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateRepository {
    pub name: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub compression_mode: String,
    pub config: RepoConfig,
}

// ---- volumes ----

/// `null` explicite = valeur par défaut (`#[serde(default)]` ne couvre que l'absence du champ).
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + serde::Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumeConfig {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub backend: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct VolumeLocation {
    pub machine: String,
    pub location: String,
    pub path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Volume {
    pub id: i64,
    pub short_id: String,
    pub name: String,
    /// `managed` | `filesystem`.
    pub source_kind: String,
    /// `null` pour un volume `filesystem` (source de confiance d'un agent) : la configuration est alors vide.
    #[serde(deserialize_with = "null_default")]
    pub config: VolumeConfig,
    pub source_location: Option<VolumeLocation>,
}

/// Corps de `POST /volumes` (union discriminée sur `sourceKind`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateVolume {
    pub source_kind: String,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub config: Option<VolumeConfig>,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub agent_id: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub trusted_root_id: String,
    /// Relatif à la racine de confiance, jamais `/` ; vide = la racine.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub relative_path: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct TrustedRoot {
    pub id: String,
    pub label: String,
    pub can_backup: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Machine {
    pub id: String,
    pub name: String,
    pub status: String,
    #[serde(deserialize_with = "null_as_empty")]
    pub trusted_roots: Vec<TrustedRoot>,
}

// ---- destinations ----

/// Destination « generic » (webhook) : seul type géré par le deployer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DestinationConfig {
    #[serde(rename = "type")]
    pub kind: String,
    pub url: String,
    pub method: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub content_type: String,
    #[serde(rename = "useJson", skip_serializing_if = "is_false")]
    pub use_json: bool,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub title_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub message_key: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Destination {
    pub id: i64,
    pub name: String,
    pub enabled: bool,
    #[serde(rename = "type")]
    pub kind: String,
    pub config: DestinationConfig,
}

// ---- plannings ----

/// Seuls les niveaux > 0 sont envoyés (une politique vide deviendrait « jamais d'oubli »).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Retention {
    #[serde(skip_serializing_if = "is_zero")]
    pub keep_last: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub keep_hourly: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub keep_daily: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub keep_weekly: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub keep_monthly: i32,
    #[serde(skip_serializing_if = "is_zero")]
    pub keep_yearly: i32,
}

impl Retention {
    pub fn of_plan(r: &PlanRetention) -> Self {
        Self {
            keep_last: 0,
            keep_hourly: r.hourly,
            keep_daily: r.daily,
            keep_weekly: r.weekly,
            keep_monthly: r.monthly,
            keep_yearly: r.yearly,
        }
    }
    /// Libellé court : `7j/4s`.
    pub fn label(&self) -> String {
        [
            ("h", self.keep_hourly),
            ("j", self.keep_daily),
            ("s", self.keep_weekly),
            ("m", self.keep_monthly),
            ("a", self.keep_yearly),
        ]
        .iter()
        .filter(|(_, n)| *n > 0)
        .map(|(l, n)| format!("{n}{l}"))
        .collect::<Vec<_>>()
        .join("/")
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NameRef {
    pub short_id: String,
    pub name: String,
}

/// Destination rattachée à un planning (dans la liste des plannings).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Attached {
    pub destination_id: i64,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Schedule {
    pub id: i64,
    pub short_id: String,
    pub name: String,
    pub volume_id: i64,
    pub repository_id: String,
    pub enabled: bool,
    pub cron_expression: String,
    /// Politique telle que lue : conserve `keepLast`, `keepWithinDuration`… pour un renommage sans perte.
    pub retention_policy: Option<Value>,
    #[serde(deserialize_with = "null_as_empty")]
    pub exclude_patterns: Vec<String>,
    #[serde(deserialize_with = "null_as_empty")]
    pub include_paths: Vec<String>,
    pub max_retries: i32,
    /// Délai entre essais, en minutes.
    pub retry_delay: i32,
    /// Dernière exécution (horodatage ou époque), son statut et son erreur : lecture seule, `None` si l'API ne les donne pas.
    #[serde(skip_serializing)]
    pub last_backup_at: Option<Value>,
    #[serde(skip_serializing)]
    pub last_backup_status: Option<String>,
    #[serde(skip_serializing)]
    pub last_backup_error: Option<String>,
    pub volume: Option<NameRef>,
    pub repository: Option<NameRef>,
    #[serde(deserialize_with = "null_as_empty")]
    pub notifications: Vec<Attached>,
}

impl Schedule {
    pub fn retention(&self) -> Retention {
        self.retention_policy
            .as_ref()
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default()
    }
}

/// Corps de `POST /backups` et `PATCH /backups/:shortId` (le volume n'est pas modifiable ; dépôt et cron obligatoires).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleBody {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub volume_id: Option<String>,
    pub repository_id: String,
    pub enabled: bool,
    pub cron_expression: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retention_policy: Option<Retention>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub exclude_patterns: Vec<String>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub include_paths: Vec<String>,
}

/// Rattachement d'une destination à un planning.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Assignment {
    pub destination_id: i64,
    pub notify_on_start: bool,
    pub notify_on_success: bool,
    pub notify_on_warning: bool,
    pub notify_on_failure: bool,
}

#[async_trait]
pub trait ZerobytePort: Send + Sync {
    async fn repositories(&self) -> Result<Vec<Repository>, BackupError>;
    async fn create_repository(&self, r: CreateRepository) -> Result<Repository, BackupError>;
    /// Ne modifie QUE le mode de compression (ni configuration, ni secrets, ni nom).
    async fn set_repository_compression(
        &self,
        short_id: &str,
        mode: &str,
    ) -> Result<(), BackupError>;
    async fn volumes(&self) -> Result<Vec<Volume>, BackupError>;
    async fn machines(&self) -> Result<Vec<Machine>, BackupError>;
    async fn create_volume(&self, v: CreateVolume) -> Result<Volume, BackupError>;
    async fn delete_volume(&self, short_id: &str) -> Result<(), BackupError>;
    async fn destinations(&self) -> Result<Vec<Destination>, BackupError>;
    async fn create_destination(
        &self,
        name: &str,
        c: DestinationConfig,
    ) -> Result<Destination, BackupError>;
    async fn update_destination(
        &self,
        id: i64,
        name: &str,
        c: DestinationConfig,
    ) -> Result<Destination, BackupError>;
    async fn delete_destination(&self, id: i64) -> Result<(), BackupError>;
    async fn schedules(&self) -> Result<Vec<Schedule>, BackupError>;
    async fn create_schedule(&self, b: ScheduleBody) -> Result<Schedule, BackupError>;
    async fn update_schedule(
        &self,
        short_id: &str,
        b: ScheduleBody,
    ) -> Result<Schedule, BackupError>;
    async fn delete_schedule(&self, short_id: &str) -> Result<(), BackupError>;
    /// Active ou désactive un planning (aucun autre champ n'est touché).
    async fn enable_schedule(&self, short_id: &str, enabled: bool) -> Result<(), BackupError>;
    /// Renomme un planning : l'API n'a pas de route dédiée, le client renvoie donc les valeurs lues (rétention brute comprise).
    async fn rename_schedule(&self, p: &Schedule, name: &str) -> Result<(), BackupError>;
    async fn assignments(&self, short_id: &str) -> Result<Vec<Assignment>, BackupError>;
    /// REMPLACE la liste complète des rattachements du planning.
    async fn set_assignments(&self, short_id: &str, a: Vec<Assignment>) -> Result<(), BackupError>;
}

// ---- synchronisation ----

const TO_CREATE: &str = "(à créer)";
const OLD_PREFIX: &str = "[OLD] ";
const NAME_MAX: usize = 128;
const KIND_OLD: &str = "ancien";
const KIND_OLD_DEST: &str = "ancien-destination";

fn destination_name(f: &FilesPlan, suffix: &str) -> String {
    format!("{MANAGED_PREFIX}ping-{}/{suffix}", f.slug)
}

fn same_lists(a: &[String], b: &[String]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort();
    b.sort();
    a == b
}

fn is_managed(p: &Schedule) -> bool {
    p.notifications
        .iter()
        .any(|n| n.name.starts_with(MANAGED_PREFIX))
        || p.volume
            .as_ref()
            .is_some_and(|v| v.name.starts_with(MANAGED_PREFIX))
}

fn utf16_len(s: &str) -> usize {
    s.encode_utf16().count()
}

/// `[OLD] <nom>`, tronqué à la longueur maximale de Zerobyte ; le booléen indique si le nom a été raccourci.
pub fn old_name(name: &str) -> (String, bool) {
    if name.starts_with(OLD_PREFIX) {
        return (name.into(), false);
    }
    let target = format!("{OLD_PREFIX}{name}");
    if utf16_len(&target) <= NAME_MAX {
        return (target, false);
    }
    let mut r: Vec<char> = name.chars().collect();
    while !r.is_empty()
        && utf16_len(&format!("{OLD_PREFIX}{}", r.iter().collect::<String>())) > NAME_MAX
    {
        r.pop();
    }
    let s: String = r.iter().collect();
    (format!("{OLD_PREFIX}{}", s.trim_end_matches(' ')), true)
}

/// Plannings non gérés (anciens) et destinations qui n'ont plus d'autre usage (id → nom).
pub fn list_old(schedules: &[Schedule]) -> (Vec<Schedule>, BTreeMap<i64, String>) {
    let mut old: Vec<Schedule> = schedules
        .iter()
        .filter(|p| !is_managed(p))
        .cloned()
        .collect();
    old.sort_by(|a, b| a.name.cmp(&b.name));
    let legacy: BTreeSet<i64> = old.iter().map(|p| p.id).collect();
    let mut usage: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
    for p in schedules {
        for n in &p.notifications {
            usage.entry(n.destination_id).or_default().push(p.id);
        }
    }
    let mut removable = BTreeMap::new();
    for p in &old {
        for n in &p.notifications {
            if n.name.starts_with(MANAGED_PREFIX) {
                continue;
            }
            if usage[&n.destination_id]
                .iter()
                .all(|id| legacy.contains(id))
            {
                removable.insert(n.destination_id, n.name.clone());
            }
        }
    }
    (old, removable)
}

#[derive(Clone, Copy, Default)]
struct VolRef {
    id: i64,
}

/// État propre à une passe Zerobyte.
#[derive(Default)]
struct State {
    agent_unavailable: BTreeMap<String, String>,
    old_done: BTreeSet<i64>,
    old_failed: BTreeSet<i64>,
    old_taken: BTreeSet<String>,
    old_init: bool,
}

fn wrap(prefix: &str, e: BackupError) -> BackupError {
    if e.classify().is_some() {
        e.annotate(prefix.trim_end_matches([' ', ':']).to_string())
    } else {
        BackupError::config(format!("{prefix}{e}"))
    }
}

fn already_initialized(e: &BackupError) -> bool {
    let m = e.to_string().to_lowercase();
    matches!(e, BackupError::Zerobyte(_))
        && (m.contains("already initialized") || m.contains("config already exists"))
}

fn trim_slash(s: &str) -> &str {
    s.trim_end_matches('/')
}

pub(super) async fn sync_files(s: &mut Synchro<'_>) {
    let Some(zc) = s.d.zerobyte.clone() else {
        return;
    };
    let mut st = State::default();
    let repos = match zc.repositories().await {
        Ok(r) => r,
        Err(e) => return s.fail("depot", "(liste)", "", &e),
    };
    let mut files: Vec<FilesPlan> = s.p.files.clone();
    files.sort_by(|a, b| a.key.cmp(&b.key));
    if !s.create_schedules {
        // Première étape : seul le dépôt restic est lu et éventuellement créé. Rien d'autre n'est lu ni écrit côté Zerobyte.
        zb_repositories(s, &*zc, &files, &repos).await;
        first_step(s, &files);
        tracing::info!(op = %s.o.op, "📁 Zerobyte terminé (plannings non créés : {}=false)", envv::ZEROBYTE_CREATE_SCHEDULES);
        return;
    }
    let volumes = match zc.volumes().await {
        Ok(v) => v,
        Err(e) => return s.fail("volume", "(liste)", "", &e),
    };
    let dests = match zc.destinations().await {
        Ok(v) => v,
        Err(e) => return s.fail("destination", "(liste)", "", &e),
    };
    let mut schedules = match zc.schedules().await {
        Ok(v) => v,
        Err(e) => return s.fail("tache", "(liste)", "", &e),
    };
    // Migration du nommage « <namespace>/<nom> » → « <nom> » : renommage sur place des plannings gérés.
    if !migrate_names(s, &*zc, &files, &mut schedules).await {
        return;
    }
    // Collision : un planning non géré porte déjà le nom d'un job. Jamais adopté ni écrasé.
    let mut collisions: Vec<String> = vec![];
    for f in &files {
        for p in &schedules {
            if p.name == f.schedule && !is_managed(p) {
                collisions.push(f.schedule.clone());
            }
        }
    }
    if !collisions.is_empty() && !s.remove_old {
        for name in collisions {
            let e = BackupError::config(format!("un planning existant non géré porte déjà le nom {name:?} : renommez-le dans Zerobyte, ou activez {}=true pour le passer en [OLD] (rien n'a été écrit dans Zerobyte)", envv::ZEROBYTE_REMOVE_OLD));
            s.fail("tache", &name, "", &e);
        }
        return;
    }
    let repo_ids = zb_repositories(s, &*zc, &files, &repos).await;
    let vol_ids = zb_volumes(s, &*zc, &mut st, &volumes).await;
    let dest_ids = zb_destinations(s, &*zc, &files, &dests).await;
    let mut for_creation = schedules.clone();
    if s.remove_old && !collisions.is_empty() {
        let names: BTreeSet<String> = collisions.iter().cloned().collect();
        zb_old(s, &*zc, &mut st, &schedules, &names, true).await;
        for_creation = schedules
            .iter()
            .filter(|p| !(names.contains(&p.name) && !is_managed(p)))
            .cloned()
            .collect();
    }
    let wanted = zb_schedules(
        s,
        &*zc,
        &st,
        &files,
        &for_creation,
        &dests,
        &repo_ids,
        &vol_ids,
        &dest_ids,
    )
    .await;
    zb_orphans(s, &*zc, &schedules, &volumes, &dests, &wanted).await;
    if s.remove_old {
        // Les anciens ne sont coupés qu'une fois les nouveaux en place.
        zb_old(s, &*zc, &mut st, &schedules, &wanted, false).await;
    }
    tracing::info!(op = %s.o.op, "📁 Zerobyte terminé");
}

/// Rapport de ce qui serait créé avec `ZEROBYTE_CREER_PLANNINGS=true` (rien n'est lu ni écrit).
fn first_step(s: &mut Synchro<'_>, files: &[FilesPlan]) {
    let var = envv::ZEROBYTE_CREATE_SCHEDULES;
    s.r.warnings.push(format!("plannings non créés ({var}=false) : seuls le dépôt restic et les checks Healthchecks sont synchronisés ; passer la variable à true pour créer les volumes, plannings et destinations de ping"));
    for v in &s.p.volumes {
        s.r.warnings.push(format!(
            "plannings non créés ({var}=false) : créerait le volume {}",
            v.name
        ));
    }
    for f in files {
        let ping = match s.uuids.get(&f.slug) {
            Some(u) if !u.is_empty() => format!("{}/{u}", s.p.healthchecks_ping_url),
            _ => "(uuid du check à créer)".into(),
        };
        let suffix = if f.start_ping {
            "/start, /fail"
        } else {
            "/fail"
        };
        s.r.warnings.push(format!("plannings non créés ({var}=false) : créerait le planning {} (cron {}, volume {}) ; pings {ping} + {suffix}", f.schedule, f.cron, f.volume));
    }
}

// ---- dépôts ----

fn find_repo<'a>(
    existing: &'a [Repository],
    key: &str,
    plan: &StoragePlan,
) -> Option<&'a Repository> {
    existing
        .iter()
        .find(|r| r.name == key)
        .or_else(|| {
            existing.iter().find(|r| {
                r.name.trim().eq_ignore_ascii_case(key)
                    || r.name.trim().to_lowercase() == key.to_lowercase()
            })
        })
        .or_else(|| {
            existing.iter().find(|r| {
                r.kind == "s3"
                    && trim_slash(&r.config.endpoint) == trim_slash(&plan.endpoint)
                    && r.config.bucket == plan.bucket_files
            })
        })
}

fn databasus_bucket_owner(s: &Synchro<'_>, endpoint: &str, bucket: &str) -> String {
    s.p.storages
        .iter()
        .find(|st| {
            !st.bucket.is_empty()
                && st.bucket == bucket
                && trim_slash(&st.endpoint) == trim_slash(endpoint)
        })
        .map(|st| st.key.clone())
        .unwrap_or_default()
}

async fn zb_repositories(
    s: &mut Synchro<'_>,
    zc: &dyn ZerobytePort,
    files: &[FilesPlan],
    existing: &[Repository],
) -> BTreeMap<String, String> {
    let mut ids = BTreeMap::new();
    let mut seen = BTreeSet::new();
    for f in files {
        let key = f.storage.clone();
        if !seen.insert(key.clone()) {
            continue;
        }
        let Some(plan) = s.p.storages.iter().find(|x| x.key == key).cloned() else {
            s.fail(
                "depot",
                &key,
                &f.namespace,
                &BackupError::config("stockage absent du plan"),
            );
            continue;
        };
        if plan.bucket_files.is_empty() {
            let e = BackupError::config(format!("stockage {key:?} : buckets.files non défini : aucun dépôt Zerobyte n'est créé tant que le bucket de Zerobyte n'est pas défini"));
            s.fail("depot", &key, &f.namespace, &e);
            continue;
        }
        // Garde-fou : jamais le bucket d'un dépôt Databasus déclaré (Zerobyte n'a pas de préfixe S3).
        let conflict = databasus_bucket_owner(s, &plan.endpoint, &plan.bucket_files);
        if !conflict.is_empty() {
            let e = BackupError::config(format!("le bucket {} est celui de Databasus (stockage {conflict:?}) : Databasus et Zerobyte doivent avoir chacun leur bucket ; aucun dépôt Zerobyte n'est initialisé dedans", plan.bucket_files));
            s.fail("depot", &key, &f.namespace, &e);
            continue;
        }
        let ex = find_repo(existing, &key, &plan).cloned();
        if let Some(ex) = ex.as_ref().filter(|e| e.name != key) {
            // Dépôt trouvé par un autre nom (casse, espaces) ou, en secours, par son bucket : utilisé tel quel, jamais modifié.
            if ex.name.trim().to_lowercase() == key.to_lowercase() {
                s.r.warnings.push(format!("dépôt Zerobyte {key:?} : trouvé sous le nom {:?} (casse ou espaces) : utilisé tel quel, jamais modifié ; renommez-le {key:?} dans Zerobyte pour que le deployer le gère", ex.name));
            } else {
                s.r.warnings.push(format!("dépôt Zerobyte {key:?} : le dépôt existant {:?} pointe déjà vers ce bucket ({}) : utilisé tel quel, jamais modifié ; renommez-le {key:?} dans Zerobyte pour que le deployer le gère (compression comprise)", ex.name, plan.bucket_files));
            }
            ids.insert(key.clone(), ex.short_id.clone());
            s.add(el(
                "depot",
                &key,
                "",
                act::UNCHANGED,
                format!("dépôt existant « {} » réutilisé", ex.name),
            ));
            continue;
        }
        let Some(ex) = ex else {
            let mut id = TO_CREATE.to_string();
            let mut creation = format!(
                "dépôt restic S3 {} (mot de passe : {})",
                plan.bucket_files,
                envv::restic_password_var(&key)
            );
            if !s.o.dry_run {
                match create_repository(s, zc, &key, &plan).await {
                    Ok((d, warning, adopted)) => {
                        if let Some(w) = warning {
                            s.r.warnings.push(w);
                        }
                        if adopted {
                            creation = format!(
                                "dépôt restic existant adopté ({}=true)",
                                envv::ZEROBYTE_ADOPT_REPOSITORY
                            );
                        }
                        id = d.short_id;
                    }
                    Err(e) => {
                        s.fail("depot", &key, &f.namespace, &e);
                        continue;
                    }
                }
            }
            ids.insert(key.clone(), id);
            let a = s.simulate(true);
            s.add(el("depot", &key, "", a, creation));
            continue;
        };
        ids.insert(key.clone(), ex.short_id.clone());
        let mut d: Vec<&str> = vec![];
        let type_detail = format!("type {}", ex.kind);
        if ex.kind != "s3" {
            d.push(&type_detail);
        }
        if trim_slash(&ex.config.endpoint) != trim_slash(&plan.endpoint) {
            d.push("endpoint");
        }
        if ex.config.bucket != plan.bucket_files {
            d.push("bucket");
        }
        if !plan.region.is_empty() && ex.config.region != plan.region {
            d.push("région");
        }
        let mut e = el("depot", &key, "", act::UNCHANGED, "");
        if !d.is_empty() {
            // Un dépôt n'est jamais modifié (config, secrets) : le mot de passe restic et les snapshots y sont liés.
            e.detail = format!(
                "diverge de jobs.yaml ({}) : non modifié, à corriger dans Zerobyte",
                d.join(", ")
            );
            s.r.warnings
                .push(format!("dépôt Zerobyte {key:?} : {}", e.detail));
        }
        // Seule exception : le mode de compression (seuls les prochains snapshots sont compressés autrement).
        let wanted = plan.compression.clone();
        if !wanted.is_empty() && !ex.compression_mode.is_empty() && ex.compression_mode != wanted {
            if !s.o.dry_run {
                if let Err(err) = zc.set_repository_compression(&ex.short_id, &wanted).await {
                    s.fail("depot", &key, &f.namespace, &err);
                    continue;
                }
            }
            e.action = s.simulate(false).into();
            if !e.detail.is_empty() {
                e.detail.push_str(" ; ");
            }
            e.detail
                .push_str(&format!("compression {} → {wanted}", ex.compression_mode));
        }
        s.add(e);
    }
    ids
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

/// Crée le dépôt. Si le bucket contient déjà un dépôt restic : échec explicite, ou adoption (même mot de passe) quand
/// `ZEROBYTE_ADOPTER_DEPOT_EXISTANT=true`. Après une erreur de création, la liste est relue : Zerobyte peut avoir enregistré l'entrée.
async fn create_repository(
    s: &Synchro<'_>,
    zc: &dyn ZerobytePort,
    key: &str,
    plan: &StoragePlan,
) -> Result<(Repository, Option<String>, bool), BackupError> {
    let env = |k: String| (s.o.env)(&k).unwrap_or_default();
    let new = |existing: bool| CreateRepository {
        name: key.into(),
        compression_mode: plan.compression.clone(),
        config: RepoConfig {
            backend: "s3".into(),
            endpoint: plan.endpoint.clone(),
            bucket: plan.bucket_files.clone(),
            region: plan.region.clone(),
            access_key_id: env(envv::s3_access_var(key)),
            secret_access_key: env(envv::s3_secret_var(key)),
            custom_password: env(envv::restic_password_var(key)),
            is_existing: existing,
        },
    };
    let err = match zc.create_repository(new(false)).await {
        Ok(d) => return Ok((d, None, false)),
        Err(e) => e,
    };
    let pw = envv::restic_password_var(key);
    if already_initialized(&err) {
        if !s.adopt_repository {
            return Err(BackupError::config(format!("le bucket {} contient déjà un dépôt restic (config et clés à la racine) : Zerobyte ne peut pas l'initialiser une seconde fois. Trois issues : (1) vider le contenu restic du bucket (fichier config, dossiers keys, data, index, snapshots, locks) puis relancer — le deployer ne supprime jamais rien dans le bucket ; (2) adopter le dépôt existant : {}=true, avec {pw} égal au MÊME mot de passe que celui qui l'a initialisé (un autre mot de passe fait échouer l'adoption) ; (3) donner un bucket propre à Zerobyte (il n'a pas de préfixe S3). Aucune entrée n'a été créée dans Zerobyte", plan.bucket_files, envv::ZEROBYTE_ADOPT_REPOSITORY)));
        }
        return match zc.create_repository(new(true)).await {
            Ok(d) => Ok((d, Some(format!("dépôt Zerobyte {key:?} : un dépôt restic existait déjà dans le bucket {} : adopté tel quel (isExistingRepository, {}=true) ; repasser la variable à false ensuite", plan.bucket_files, envv::ZEROBYTE_ADOPT_REPOSITORY)), true)),
            Err(e) => Err(wrap(&format!("adoption du dépôt restic existant du bucket {} impossible (mot de passe {pw} différent de celui du dépôt, ou clés S3 sans droit de lecture ?) : ", plan.bucket_files), e)),
        };
    }
    if let Ok(list) = zc.repositories().await {
        if let Some(r) = list.into_iter().find(|r| r.name == key) {
            let w = format!("dépôt Zerobyte {key:?} : la création a renvoyé une erreur ({}) mais l'entrée existe maintenant : utilisée telle quelle, à vérifier dans Zerobyte", err.reduced(&s.o.op));
            return Ok((r, Some(w), false));
        }
    }
    Err(err)
}

// ---- volumes ----

async fn zb_volumes(
    s: &mut Synchro<'_>,
    zc: &dyn ZerobytePort,
    st: &mut State,
    existing: &[Volume],
) -> BTreeMap<String, (String, VolRef)> {
    let mut ids: BTreeMap<String, (String, VolRef)> = BTreeMap::new();
    let mut machines: Vec<Machine> = vec![];
    let mut machines_read = false;
    let mut machines_err: Option<BackupError> = None;
    let mut vols = s.p.volumes.clone();
    vols.sort_by(|a, b| a.name.cmp(&b.name));
    for v in vols {
        let ex = existing.iter().rev().find(|e| e.name == v.name).cloned();
        let mut machine = Machine::default();
        let mut root = TrustedRoot::default();
        if !v.machine.is_empty() {
            if !machines_read {
                match zc.machines().await {
                    Ok(m) => machines = m,
                    Err(e) => machines_err = Some(e),
                }
                machines_read = true;
            }
            if let Some(err) = &machines_err {
                let cause = format!("liste des machines Zerobyte indisponible ({}) : activez ENABLE_REMOTE_AGENTS=true sur Zerobyte (data2) puis redéployez, puis enrôlez la machine {:?} (Zerobyte → Settings → Machines, code à usage unique valable 15 minutes)", err.reduced(&s.o.op), v.machine);
                if s.o.dry_run {
                    ids.insert(v.name.clone(), (TO_CREATE.into(), VolRef::default()));
                }
                agent_unavailable(s, st, &v.name, &cause);
                continue;
            }
            let mut found = false;
            for m in machines.iter().filter(|m| m.name == v.machine) {
                machine = m.clone();
                for r in &m.trusted_roots {
                    if r.label == v.root_id {
                        root = r.clone();
                        found = true;
                    }
                }
            }
            if (machine.id.is_empty() || !found) && ex.is_none() {
                let mut cause = format!("machine {:?} introuvable dans Zerobyte (agent non enrôlé : Settings → machines, puis ZEROBYTE_AGENT_ROOTS côté agent)", v.machine);
                if !machine.id.is_empty() {
                    let avail: Vec<&str> = machine
                        .trusted_roots
                        .iter()
                        .map(|r| r.label.as_str())
                        .collect();
                    cause = format!(
                        "racine {:?} absente de la machine {:?} (racines : {})",
                        v.root_id,
                        v.machine,
                        avail.join(", ")
                    );
                }
                if s.o.dry_run {
                    // Agent pas encore enrôlé : simulation possible, application impossible.
                    ids.insert(v.name.clone(), (TO_CREATE.into(), VolRef::default()));
                    s.add(el(
                        "volume",
                        &v.name,
                        "",
                        act::SIM_CREATED,
                        format!(
                            "à créer sur la machine {} ; prérequis manquant : {cause}",
                            v.machine
                        ),
                    ));
                    continue;
                }
                if machine.id.is_empty() {
                    cause.push_str(&format!(
                        " : enrôlez la machine {:?} (code à usage unique valable 15 minutes)",
                        v.machine
                    ));
                }
                agent_unavailable(s, st, &v.name, &cause);
                continue;
            }
            if !machine.id.is_empty() && machine.status == "offline" && ex.is_none() {
                let cause = format!(
                    "machine {:?} hors ligne (état {}) : démarrez l'agent puis relancez",
                    v.machine, machine.status
                );
                agent_unavailable(s, st, &v.name, &cause);
                continue;
            }
        }
        if let Some(ex) = ex {
            ids.insert(v.name.clone(), (ex.short_id.clone(), VolRef { id: ex.id }));
            let ok = if v.machine.is_empty() {
                ex.source_kind == "managed" && ex.config.path == v.root
            } else {
                ex.source_location.as_ref().is_some_and(|l| {
                    l.machine == v.machine
                        && (root.label.is_empty()
                            || l.location == root.label
                            || l.location == root.id)
                        && (l.path.is_empty()
                            || l.path.trim_matches('/') == l.location.trim_matches('/'))
                })
            };
            if !ok {
                s.fail("volume", &v.name, "", &BackupError::config("le volume existe mais pointe ailleurs que la racine attendue (non modifiable par l'API) : supprimez-le dans Zerobyte pour qu'il soit recréé"));
                continue;
            }
            s.add(el("volume", &v.name, "", act::UNCHANGED, ""));
            continue;
        }
        let (detail, body) = if v.machine.is_empty() {
            (
                format!("répertoire {}", v.root),
                CreateVolume {
                    source_kind: "managed".into(),
                    name: v.name.clone(),
                    config: Some(VolumeConfig {
                        backend: "directory".into(),
                        path: v.root.clone(),
                    }),
                    ..Default::default()
                },
            )
        } else {
            (
                format!("racine {} de la machine {}", root.label, v.machine),
                CreateVolume {
                    source_kind: "filesystem".into(),
                    name: v.name.clone(),
                    agent_id: machine.id.clone(),
                    trusted_root_id: root.id.clone(),
                    ..Default::default()
                },
            )
        };
        let mut r = (TO_CREATE.to_string(), VolRef::default());
        if !s.o.dry_run {
            match zc.create_volume(body).await {
                Ok(c) => {
                    r = (c.short_id, VolRef { id: c.id });
                }
                Err(e) => {
                    s.fail("volume", &v.name, "", &e);
                    continue;
                }
            }
        }
        ids.insert(v.name.clone(), r);
        let a = s.simulate(true);
        s.add(el("volume", &v.name, "", a, detail));
    }
    ids
}

/// La machine distante d'un volume n'est pas prête. Les jobs qui l'utilisent ne sont pas synchronisés (avertissement visible dans le
/// rapport, jamais un succès silencieux) ; les autres jobs continuent.
fn agent_unavailable(s: &mut Synchro<'_>, st: &mut State, volume: &str, cause: &str) {
    st.agent_unavailable.insert(volume.into(), cause.into());
    let jobs: Vec<&str> =
        s.p.files
            .iter()
            .filter(|f| f.volume == volume)
            .map(|f| f.schedule.as_str())
            .collect();
    s.r.warnings.push(format!(
        "non synchronisé : volume {volume}, job(s) {} : {cause}",
        jobs.join(", ")
    ));
}

// ---- destinations (pings Healthchecks) ----

async fn zb_destinations(
    s: &mut Synchro<'_>,
    zc: &dyn ZerobytePort,
    files: &[FilesPlan],
    existing: &[Destination],
) -> BTreeMap<String, i64> {
    let mut ids = BTreeMap::new();
    for f in files {
        let base = match s.uuids.get(&f.slug) {
            Some(u) if !u.is_empty() => format!("{}/{u}", s.p.healthchecks_ping_url),
            _ => String::new(),
        };
        let with = |suffix: &str| {
            if base.is_empty() {
                String::new()
            } else {
                format!("{base}{suffix}")
            }
        };
        let mut pings = vec![("ok", base.clone()), ("fail", with("/fail"))];
        if f.start_ping {
            pings.push(("start", with("/start")));
        }
        for (suffix, url) in pings {
            let name = destination_name(f, suffix);
            let cfg = DestinationConfig {
                kind: "generic".into(),
                url: url.clone(),
                method: "POST".into(),
                ..Default::default()
            };
            let ex = existing.iter().rev().find(|d| d.name == name);
            if url.is_empty() && !s.o.dry_run {
                s.fail("destination", &name, &f.namespace, &BackupError::config("uuid du check Healthchecks inconnu : le check n'a pas pu être créé ou lu (voir l'élément check)"));
                continue;
            }
            let Some(ex) = ex else {
                if !s.o.dry_run {
                    match zc.create_destination(&name, cfg).await {
                        Ok(c) => {
                            ids.insert(name.clone(), c.id);
                        }
                        Err(e) => {
                            s.fail("destination", &name, &f.namespace, &e);
                            continue;
                        }
                    }
                }
                let a = s.simulate(true);
                s.add(el(
                    "destination",
                    &name,
                    &f.namespace,
                    a,
                    format!("POST vers le check {}", f.slug),
                ));
                continue;
            };
            ids.insert(name.clone(), ex.id);
            let mut diff: Vec<&str> = vec![];
            if ex.kind != "generic" {
                diff.push("type");
            }
            if !url.is_empty() && ex.config.url != url {
                diff.push("url");
            }
            if ex.config.method != "POST" {
                diff.push("méthode");
            }
            if !ex.enabled {
                diff.push("activation");
            }
            if diff.is_empty() {
                s.add(el("destination", &name, &f.namespace, act::UNCHANGED, ""));
                continue;
            }
            if !s.o.dry_run {
                if let Err(e) = zc.update_destination(ex.id, &name, cfg).await {
                    s.fail("destination", &name, &f.namespace, &e);
                    continue;
                }
            }
            let a = s.simulate(false);
            s.add(el("destination", &name, &f.namespace, a, diff.join(", ")));
        }
    }
    ids
}

// ---- plannings ----

fn wanted_assignments(f: &FilesPlan, dest_ids: &BTreeMap<String, i64>) -> Vec<Assignment> {
    let id = |s: &str| dest_ids.get(&destination_name(f, s)).copied().unwrap_or(0);
    // Succès et avertissement, échec et, si voulu, début (événement start d'une destination : jamais un webhook pre).
    let mut a = vec![
        Assignment {
            destination_id: id("ok"),
            notify_on_success: true,
            notify_on_warning: true,
            ..Default::default()
        },
        Assignment {
            destination_id: id("fail"),
            notify_on_failure: true,
            ..Default::default()
        },
    ];
    if f.start_ping {
        a.push(Assignment {
            destination_id: id("start"),
            notify_on_start: true,
            ..Default::default()
        });
    }
    a
}

fn same_assignments(a: &[Assignment], b: &[Assignment]) -> bool {
    let (mut a, mut b) = (a.to_vec(), b.to_vec());
    a.sort_by_key(|x| x.destination_id);
    b.sort_by_key(|x| x.destination_id);
    a == b
}

#[allow(clippy::too_many_arguments)]
async fn zb_schedules(
    s: &mut Synchro<'_>,
    zc: &dyn ZerobytePort,
    st: &State,
    files: &[FilesPlan],
    existing: &[Schedule],
    dests: &[Destination],
    repo_ids: &BTreeMap<String, String>,
    vol_ids: &BTreeMap<String, (String, VolRef)>,
    dest_ids: &BTreeMap<String, i64>,
) -> BTreeSet<String> {
    let mut wanted = BTreeSet::new();
    let dest_names: BTreeMap<i64, &str> = dests.iter().map(|d| (d.id, d.name.as_str())).collect();
    for f in files {
        wanted.insert(f.schedule.clone());
        let dep = repo_ids.get(&f.storage).cloned().unwrap_or_default();
        let (vol_short, vol) = vol_ids.get(&f.volume).cloned().unwrap_or_default();
        if st.agent_unavailable.contains_key(&f.volume) {
            continue; // signalé « non synchronisé » avec sa cause par zb_volumes
        }
        if dep.is_empty() || vol_short.is_empty() {
            s.fail(
                "tache",
                &f.schedule,
                &f.namespace,
                &BackupError::config("dépôt ou volume indisponible (voir les éléments précédents)"),
            );
            continue;
        }
        let ret = Retention::of_plan(&f.retention);
        let body = ScheduleBody {
            name: f.schedule.clone(),
            volume_id: Some(vol_short.clone()),
            repository_id: dep.clone(),
            enabled: true,
            cron_expression: f.cron.clone(),
            retention_policy: Some(ret),
            exclude_patterns: f.exclude.clone(),
            include_paths: f.include_paths.clone(),
        };
        let ex = existing
            .iter()
            .rev()
            .find(|p| p.name == f.schedule)
            .cloned();
        let aff = wanted_assignments(f, dest_ids);
        let Some(ex) = ex else {
            let detail = format!(
                "cron {} (fuseau du conteneur Zerobyte), {} chemin(s), rétention {}",
                f.cron,
                f.include_paths.len(),
                ret.label()
            );
            if !s.o.dry_run {
                let p = match zc.create_schedule(body).await {
                    Ok(p) => p,
                    Err(e) => {
                        s.fail("tache", &f.schedule, &f.namespace, &e);
                        continue;
                    }
                };
                if let Err(e) = zc.set_assignments(&p.short_id, aff).await {
                    s.fail(
                        "tache",
                        &f.schedule,
                        &f.namespace,
                        &wrap("planning créé, rattachement des pings : ", e),
                    );
                    continue;
                }
            }
            let a = s.simulate(true);
            s.add(el("tache", &f.schedule, &f.namespace, a, detail));
            continue;
        };
        let mut diff: Vec<&str> = vec![];
        if ex.cron_expression != f.cron {
            diff.push("cron");
        }
        let mut got = ex.retention();
        got.keep_last = 0;
        if got != ret {
            diff.push("rétention");
        }
        if !same_lists(&ex.include_paths, &f.include_paths) {
            diff.push("chemins");
        }
        if !same_lists(&ex.exclude_patterns, &f.exclude) {
            diff.push("exclusions");
        }
        if !ex.enabled {
            diff.push("activation");
        }
        if dep != TO_CREATE && ex.repository_id != dep {
            diff.push("dépôt");
        }
        if vol.id != 0 && ex.volume_id != vol.id {
            s.fail("tache", &f.schedule, &f.namespace, &BackupError::config("le planning existe sur un autre volume (non modifiable par l'API) : supprimez-le dans Zerobyte pour qu'il soit recréé"));
            continue;
        }
        // Rattachements : conserve ceux qui ne sont pas gérés par le deployer (la liste est remplacée en bloc).
        let current = match zc.assignments(&ex.short_id).await {
            Ok(c) => c,
            Err(e) => {
                s.fail("tache", &f.schedule, &f.namespace, &e);
                continue;
            }
        };
        let mut fin = aff.clone();
        for c in &current {
            if !dest_names
                .get(&c.destination_id)
                .is_some_and(|n| n.starts_with(MANAGED_PREFIX))
            {
                fin.push(c.clone());
            }
        }
        if !same_assignments(&current, &fin) || fin.iter().any(|a| a.destination_id == 0) {
            diff.push("pings");
        }
        if diff.is_empty() {
            s.add(el("tache", &f.schedule, &f.namespace, act::UNCHANGED, ""));
            continue;
        }
        if !s.o.dry_run {
            if diff.contains(&"cron") || diff.len() > 1 || diff[0] != "pings" {
                if let Err(e) = zc
                    .update_schedule(
                        &ex.short_id,
                        ScheduleBody {
                            volume_id: None,
                            ..body
                        },
                    )
                    .await
                {
                    s.fail("tache", &f.schedule, &f.namespace, &e);
                    continue;
                }
            }
            if diff.contains(&"pings") {
                if let Err(e) = zc.set_assignments(&ex.short_id, fin).await {
                    s.fail("tache", &f.schedule, &f.namespace, &e);
                    continue;
                }
            }
        }
        let a = s.simulate(false);
        s.add(el("tache", &f.schedule, &f.namespace, a, diff.join(", ")));
    }
    wanted
}

// ---- orphelins ----

async fn zb_orphans(
    s: &mut Synchro<'_>,
    zc: &dyn ZerobytePort,
    schedules: &[Schedule],
    volumes: &[Volume],
    dests: &[Destination],
    wanted: &BTreeSet<String>,
) {
    let delete = s.o.delete_orphans && !s.o.dry_run;
    let mut wanted_dest = BTreeSet::new();
    for f in &s.p.files {
        wanted_dest.insert(destination_name(f, "ok"));
        wanted_dest.insert(destination_name(f, "fail"));
        if f.start_ping {
            wanted_dest.insert(destination_name(f, "start"));
        }
    }
    let wanted_vol: BTreeSet<String> = s.p.volumes.iter().map(|v| v.name.clone()).collect();
    for p in schedules {
        if wanted.contains(&p.name) || !is_managed(p) {
            continue; // voulu, ou créé à la main : jamais touché
        }
        let r = if delete {
            Some(zc.delete_schedule(&p.short_id).await)
        } else {
            None
        };
        orphan(s, "tache", &p.name, r);
    }
    for d in dests {
        if d.name.starts_with(MANAGED_PREFIX) && !wanted_dest.contains(&d.name) {
            let r = if delete {
                Some(zc.delete_destination(d.id).await)
            } else {
                None
            };
            orphan(s, "destination", &d.name, r);
        }
    }
    for v in volumes {
        if v.name.starts_with(MANAGED_PREFIX) && !wanted_vol.contains(&v.name) {
            let r = if delete {
                Some(zc.delete_volume(&v.short_id).await)
            } else {
                None
            };
            orphan(s, "volume", &v.name, r);
        }
    }
}

fn orphan(s: &mut Synchro<'_>, kind: &str, key: &str, deletion: Option<Result<(), BackupError>>) {
    let mut e = el(
        kind,
        key,
        "",
        act::ORPHAN,
        "créé par le deployer, absent de jobs.yaml",
    );
    match deletion {
        Some(Err(err)) => return s.fail(kind, key, "", &err),
        Some(Ok(())) => e.action = act::DELETED.into(),
        None => {}
    }
    s.add(e);
}

// ---- migration du nommage « <namespace>/<nom> » → « <nom> » ----

/// Renomme sur place (rétention et historique conservés) les plannings GÉRÉS dont le nom est `<namespace>/<nom du job>`. Renvoie `false`
/// sans rien écrire en cas de collision. En simulation, la liste en mémoire est renommée aussi.
async fn migrate_names(
    s: &mut Synchro<'_>,
    zc: &dyn ZerobytePort,
    files: &[FilesPlan],
    schedules: &mut [Schedule],
) -> bool {
    let mut migrations: Vec<(usize, String, String, String)> = vec![];
    let mut collisions: Vec<String> = vec![];
    for f in files {
        let old = format!("{}/{}", f.namespace, f.schedule);
        for (i, p) in schedules.iter().enumerate().filter(|(_, p)| p.name == old) {
            if !is_managed(p) {
                continue;
            }
            if schedules.iter().any(|q| q.name == f.schedule) {
                collisions.push(format!("planning {old:?} (géré) et planning {:?} existent tous deux : rien n'est renommé ni écrasé ; supprimez ou renommez l'un des deux dans Zerobyte", f.schedule));
                continue;
            }
            migrations.push((i, old.clone(), f.schedule.clone(), f.namespace.clone()));
        }
    }
    if !collisions.is_empty() {
        for c in collisions {
            s.fail(
                "tache",
                "(migration du nommage)",
                "",
                &BackupError::config(format!("{c} (rien n'a été écrit dans Zerobyte)")),
            );
        }
        return false;
    }
    for (i, from, to, ns) in migrations {
        if !s.o.dry_run {
            if let Err(e) = zc.rename_schedule(&schedules[i], &to).await {
                s.fail(
                    "tache",
                    &from,
                    &ns,
                    &wrap(&format!("renommage en {to:?} : "), e),
                );
                continue;
            }
        }
        schedules[i].name = to.clone();
        let a = s.simulate(false);
        s.add(el(
            "tache",
            &to,
            &ns,
            a,
            format!("renommé de « {from} » en « {to} » (nommage sans namespace)"),
        ));
    }
    true
}

// ---- retrait des anciennes sauvegardes (ZEROBYTE_RETIRER_ANCIENS=true) ----

/// Un planning est « ancien » s'il n'a aucune destination `cloud-infra/…` et n'est pas sur un volume `cloud-infra/…`. Pour chacun :
/// notifications retirées, désactivation, destinations devenues inutiles supprimées, puis renommage avec `[OLD] `. Aucun planning, dépôt,
/// volume, snapshot ni miroir n'est supprimé. `collision` : seulement ceux dont le nom est celui d'un planning voulu, AVANT la création.
async fn zb_old(
    s: &mut Synchro<'_>,
    zc: &dyn ZerobytePort,
    st: &mut State,
    schedules: &[Schedule],
    wanted: &BTreeSet<String>,
    collision: bool,
) {
    let (all, removable) = list_old(schedules);
    if !st.old_init {
        st.old_init = true;
        st.old_taken = schedules.iter().map(|p| p.name.clone()).collect();
    }
    let mut olds: Vec<Schedule> = vec![];
    for p in &all {
        if !st.old_done.contains(&p.id) && (!collision || wanted.contains(&p.name)) {
            olds.push(p.clone());
            st.old_done.insert(p.id);
        }
    }
    if collision && olds.is_empty() {
        return;
    }
    if !olds.is_empty() {
        let mode = if s.o.dry_run {
            "simulation"
        } else {
            "appliqué"
        };
        s.r.warnings.push(format!("anciens plannings Zerobyte ({}=true, {mode}) : {} planning(s) non géré(s) par le deployer", envv::ZEROBYTE_REMOVE_OLD, olds.len()));
    }
    for p in &olds {
        let (target, truncated) = old_name(&p.name);
        let mut steps: Vec<String> = vec![];
        if !p.notifications.is_empty() {
            steps.push(format!(
                "{} notification(s) retirée(s)",
                p.notifications.len()
            ));
        }
        if p.enabled {
            steps.push("désactivé".into());
        }
        if target != p.name {
            steps.push(format!("renommé en « {target} »"));
            if truncated {
                steps.push(format!("nom tronqué à {NAME_MAX} caractères"));
                s.r.warnings.push(format!("ancien planning {:?} : le nom avec le préfixe [OLD] dépasse {NAME_MAX} caractères, tronqué", p.name));
            }
        }
        if steps.is_empty() {
            s.add(el(KIND_OLD, &p.name, "", act::UNCHANGED, ""));
            continue;
        }
        if target != p.name && st.old_taken.contains(&target) {
            st.old_failed.insert(p.id);
            s.fail(KIND_OLD, &p.name, "", &BackupError::config(format!("renommage impossible : un planning nommé {target:?} existe déjà (rien n'a été modifié pour ce planning)")));
            continue;
        }
        if !s.o.dry_run {
            if !p.notifications.is_empty() {
                if let Err(e) = zc.set_assignments(&p.short_id, vec![]).await {
                    st.old_failed.insert(p.id);
                    s.fail(
                        KIND_OLD,
                        &p.name,
                        "",
                        &wrap("retrait des notifications : ", e),
                    );
                    continue;
                }
            }
            if p.enabled {
                if let Err(e) = zc.enable_schedule(&p.short_id, false).await {
                    st.old_failed.insert(p.id);
                    s.fail(KIND_OLD, &p.name, "", &wrap("désactivation : ", e));
                    continue;
                }
            }
            if target != p.name {
                let mut q = p.clone();
                q.enabled = false;
                if let Err(e) = zc.rename_schedule(&q, &target).await {
                    st.old_failed.insert(p.id);
                    s.fail(KIND_OLD, &p.name, "", &wrap("renommage : ", e));
                    continue;
                }
                st.old_taken.insert(target.clone());
            }
        }
        let a = s.simulate(false);
        s.add(el(KIND_OLD, &p.name, "", a, steps.join(", ")));
    }
    if collision {
        return;
    }
    // Destinations : supprimées seulement si tous les plannings qui les utilisent sont des anciens déjà traités avec succès.
    let mut usage: BTreeMap<i64, Vec<&Schedule>> = BTreeMap::new();
    for p in schedules {
        for n in &p.notifications {
            usage.entry(n.destination_id).or_default().push(p);
        }
    }
    for (id, name) in &removable {
        if usage
            .get(id)
            .is_some_and(|l| l.iter().any(|p| st.old_failed.contains(&p.id)))
        {
            s.r.warnings.push(format!("destination de notification {name:?} conservée : le retrait de l'un de ses plannings a échoué"));
            continue;
        }
        let mut e = el(
            KIND_OLD_DEST,
            name,
            "",
            s.simulate(false),
            "destination de notification d'anciens plannings, plus utilisée : supprimée",
        );
        if !s.o.dry_run {
            if let Err(err) = zc.delete_destination(*id).await {
                s.fail(KIND_OLD_DEST, name, "", &err);
                continue;
            }
            e.action = act::DELETED.into();
        }
        s.add(e);
    }
    // Destinations d'anciens plannings gardées parce qu'un planning non ancien les utilise.
    let mut kept = BTreeSet::new();
    for p in &all {
        for n in &p.notifications {
            if removable.contains_key(&n.destination_id)
                || kept.contains(&n.destination_id)
                || n.name.starts_with(MANAGED_PREFIX)
            {
                continue;
            }
            kept.insert(n.destination_id);
            s.r.warnings.push(format!("destination de notification {:?} conservée : encore utilisée par un planning géré ou hors migration", n.name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_name_prefix_and_truncation() {
        assert_eq!(old_name("backup"), ("[OLD] backup".into(), false));
        assert_eq!(old_name("[OLD] backup"), ("[OLD] backup".into(), false));
        let (n, t) = old_name(&"x".repeat(200));
        assert!(t && utf16_len(&n) <= NAME_MAX && n.starts_with("[OLD] "));
        // les caractères hors plan multilingue comptent double (UTF-16)
        let (n, t) = old_name(&"😀".repeat(80));
        assert!(t && utf16_len(&n) <= NAME_MAX);
    }

    #[test]
    fn retention_label_and_body_skip_zero_levels() {
        let r = Retention {
            keep_daily: 7,
            keep_weekly: 4,
            ..Default::default()
        };
        assert_eq!(r.label(), "7j/4s");
        assert_eq!(
            serde_json::to_string(&r).unwrap(),
            r#"{"keepDaily":7,"keepWeekly":4}"#
        );
        assert_eq!(serde_json::to_string(&Retention::default()).unwrap(), "{}");
    }
}
