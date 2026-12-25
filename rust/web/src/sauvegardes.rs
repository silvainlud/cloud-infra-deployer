//! Interface web des sauvegardes : lecture de l'état (`jobs.yaml` + Healthchecks) et lancement de la synchronisation par le
//! `BackupManager` de la gateway (simulation par défaut, un seul lancement à la fois, opérations persistées).
//! Aucun secret ni jeton n'est renvoyé : seules des URL publiques (site Healthchecks) et des noms de variables manquantes.

use crate::cli_backups::analyze_jobs;
use chrono::Utc;
use deployer_adapters::{HttpDatabasus, HttpHealthchecksFactory, HttpZerobyte};
use deployer_application::backups::zerobyte::ZerobytePort;
use deployer_application::backups::{
    BackupManager, DatabasusPort, EnvFn, HealthchecksFactory, LaunchError, Operation, SyncRequest,
};
use deployer_domain::backups::jobs::api_hc_var;
use deployer_domain::backups::{Plan, Retention};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Durée de vie du cache de la vue : l'état Healthchecks n'a pas besoin d'être plus frais, et la page se rafraîchit toutes les minutes.
const CACHE_TTL: Duration = Duration::from_secs(20);
const TOOL_TIMEOUT: Duration = Duration::from_secs(5);
/// Chemin de `jobs.yaml` dans le dépôt cloud-infra, surchargeable par `BACKUPS_JOBS_FILE`.
pub const DEFAULT_JOBS_FILE: &str = "src/data2/backups/jobs.yaml";

pub struct BackupsApi {
    manager: Arc<BackupManager>,
    infra_dir: PathBuf,
    jobs_file: PathBuf,
    env: EnvFn,
    cache: Mutex<Option<(Instant, Value)>>,
}

fn retention_text(r: &Retention) -> String {
    let parts: Vec<String> = [
        (r.hourly, "h"),
        (r.daily, "j"),
        (r.weekly, "sem."),
        (r.monthly, "mois"),
        (r.yearly, "an"),
    ]
    .iter()
    .filter(|(n, _)| *n > 0)
    .map(|(n, u)| format!("{n} {u}"))
    .collect();
    if parts.is_empty() {
        "défaut".into()
    } else {
        parts.join(" · ")
    }
}

/// `<serveur>/<stack>[/…]#service` → `<serveur>/<stack>` : l'identifiant de la stack dans le diagramme.
fn stack_of(source: &str) -> Option<String> {
    let path = source.split('#').next()?;
    let mut it = path.split('/');
    let (a, b) = (it.next()?, it.next()?);
    (!a.is_empty() && !b.is_empty()).then(|| format!("{a}/{b}"))
}

/// Statut Healthchecks → état de l'interface (`grace` = en retard, `started` compte comme actif).
fn hc_state(status: &str) -> &'static str {
    match status {
        "up" | "started" => "up",
        "grace" => "late",
        "down" => "down",
        "new" => "new",
        "paused" => "paused",
        _ => "unknown",
    }
}

fn reach(r: Option<bool>) -> &'static str {
    match r {
        Some(true) => "ok",
        Some(false) => "injoignable",
        None => "non_configure",
    }
}

impl BackupsApi {
    pub fn new(manager: Arc<BackupManager>, infra_dir: PathBuf, env: EnvFn) -> Self {
        let jobs_file = match env("BACKUPS_JOBS_FILE") {
            Some(f) if !f.is_empty() => infra_dir.join(f),
            _ => infra_dir.join(DEFAULT_JOBS_FILE),
        };
        Self {
            manager,
            infra_dir,
            jobs_file,
            env,
            cache: Mutex::new(None),
        }
    }

    /// Plan résolu d'après `jobs.yaml` ; `Err` = message sans secret.
    async fn plan(&self) -> Result<Plan, String> {
        let (file, depot, env) = (
            self.jobs_file.to_string_lossy().to_string(),
            self.infra_dir.to_string_lossy().to_string(),
            self.env.clone(),
        );
        let r = tokio::task::spawn_blocking(move || {
            let e: &dyn Fn(&str) -> Option<String> = &*env;
            analyze_jobs(&file, &depot, false, e)
                .map(|(_, a, _, _)| (a.ok(), a.errors().len(), a.plan))
        })
        .await
        .map_err(|e| e.to_string())??;
        if !r.0 {
            return Err(format!(
                "jobs.yaml invalide : {} erreur(s) de validation",
                r.1
            ));
        }
        Ok(r.2)
    }

    /// Vue de la page : jobs, état Healthchecks, joignabilité des outils, synchronisation. Jamais d'erreur : un outil injoignable
    /// donne un état inconnu.
    pub async fn view(&self) -> Value {
        if let Some((at, v)) = &*self.cache.lock().unwrap() {
            if at.elapsed() < CACHE_TTL {
                return Self::with_sync(v.clone(), &self.manager);
            }
        }
        let v = self.build().await;
        *self.cache.lock().unwrap() = Some((Instant::now(), v.clone()));
        Self::with_sync(v, &self.manager)
    }

    fn with_sync(mut v: Value, m: &BackupManager) -> Value {
        let ops = m.list();
        let active = m.active();
        v["sync"] = json!({
            "running": !active.is_empty(),
            "current_id": if active.is_empty() { Value::Null } else { json!(active) },
            "last": ops.first(),
            "history": ops.iter().take(10).collect::<Vec<_>>(),
        });
        v
    }

    async fn build(&self) -> Value {
        let cfg = self.manager.config();
        let plan = match self.plan().await {
            Ok(p) => p,
            Err(e) => {
                return json!({
                    "generated_at": Utc::now().to_rfc3339(),
                    "namespaces": [], "jobs": [], "jobs_error": e,
                    "tools": {"databasus": "non_configure", "zerobyte": "non_configure", "healthchecks": "non_configure"},
                })
            }
        };
        // Healthchecks : un client par namespace (une clé d'API par projet) ; un échec rend inconnus les checks de ce namespace.
        let factory = HttpHealthchecksFactory {
            base: cfg.healthchecks_url.clone(),
        };
        let mut checks: BTreeMap<String, deployer_application::backups::Check> = BTreeMap::new();
        let (mut hc_ok, mut hc_tried) = (false, false);
        for ns in &plan.namespaces {
            let key = (self.env)(&api_hc_var(&ns.key)).unwrap_or_default();
            if key.is_empty() || cfg.healthchecks_url.is_empty() {
                continue;
            }
            hc_tried = true;
            let client = factory.client(&key);
            match tokio::time::timeout(TOOL_TIMEOUT, client.list()).await {
                Ok(Ok(list)) => {
                    hc_ok = true;
                    for c in list {
                        checks.insert(format!("{}/{}", ns.key, c.slug), c);
                    }
                }
                _ => {
                    tracing::warn!(namespace = %ns.key, "Healthchecks injoignable pour la vue des sauvegardes")
                }
            }
        }
        let zb_key = (self.env)("ZEROBYTE_API_KEY").unwrap_or_default();
        let databasus = if cfg.databasus_url.is_empty() {
            None
        } else {
            let c = HttpDatabasus::new(&cfg.databasus_url);
            Some(matches!(
                tokio::time::timeout(TOOL_TIMEOUT, c.version()).await,
                Ok(Ok(_))
            ))
        };
        let zerobyte = if cfg.zerobyte_url.is_empty() || zb_key.is_empty() {
            None
        } else {
            let c = HttpZerobyte::new(&cfg.zerobyte_url, &zb_key);
            Some(matches!(
                tokio::time::timeout(TOOL_TIMEOUT, c.volumes()).await,
                Ok(Ok(_))
            ))
        };
        let site = cfg.healthchecks_site_url.trim_end_matches('/').to_string();
        let hc_of = |ns: &str, slug: &str, grace: u32, period: Option<u32>| {
            let c = checks.get(&format!("{ns}/{slug}"));
            json!({
                "slug": slug,
                "state": c.map_or("unknown", |c| hc_state(&c.status)),
                "last_ping": c.and_then(|c| (!c.last_ping.is_empty()).then(|| c.last_ping.clone())),
                "period_s": period,
                "grace_s": c.map_or(grace, |c| c.grace),
                "url": c.filter(|_| !site.is_empty()).map(|c| format!("{site}/checks/{}/details/", c.uuid)),
            })
        };
        let last_run = |ns: &str, slug: &str| {
            let c = checks.get(&format!("{ns}/{slug}"));
            // Dernier ping Healthchecks : les ports Databasus/Zerobyte n'exposent pas la dernière exécution.
            json!({
                "at": c.and_then(|c| (!c.last_ping.is_empty()).then(|| c.last_ping.clone())),
                "state": match c.map(|c| hc_state(&c.status)) { Some("up") => "ok", _ => "unknown" },
                "detail": "dernier ping Healthchecks",
            })
        };
        let mut jobs = vec![];
        for j in &plan.jobs {
            let cron = if j.local_cron.is_empty() {
                &j.cron
            } else {
                &j.local_cron
            };
            jobs.push(json!({
                "id": format!("database/{}", j.key), "nom": if j.name.is_empty() { &j.key } else { &j.name },
                "namespace": j.namespace, "tool": "databasus", "kind": "base", "db_type": j.kind,
                "sources": [j.source], "stack": stack_of(&j.source), "cron": cron, "tz": j.timezone,
                "retention": retention_text(&j.retention), "active": true,
                "last_run": last_run(&j.namespace, &j.slug),
                "healthcheck": hc_of(&j.namespace, &j.slug, j.grace_secs, None),
            }));
        }
        for f in &plan.files {
            let srcs: Vec<&String> = f.sources.iter().map(|s| &s.declared).collect();
            jobs.push(json!({
                "id": format!("files/{}", f.key), "nom": if f.name.is_empty() { &f.key } else { &f.name },
                "namespace": f.namespace, "tool": "zerobyte", "kind": "fichiers",
                "sources": srcs, "stack": srcs.first().and_then(|s| stack_of(s)), "cron": f.cron, "tz": f.timezone,
                "retention": retention_text(&f.retention), "active": true,
                "last_run": last_run(&f.namespace, &f.slug),
                "healthcheck": hc_of(&f.namespace, &f.slug, f.grace_secs, None),
            }));
        }
        json!({
            "generated_at": Utc::now().to_rfc3339(),
            "namespaces": plan.namespaces.iter().map(|n| json!({"id": n.key, "nom": if n.name.is_empty() { &n.key } else { &n.name }})).collect::<Vec<_>>(),
            "tools": {
                "databasus": reach(databasus),
                "zerobyte": reach(zerobyte),
                "healthchecks": reach(if hc_tried { Some(hc_ok) } else { None }),
            },
            "jobs": jobs,
        })
    }

    /// Lance une synchronisation (simulation par défaut côté appelant) ; `actor` est tracé dans l'opération.
    pub async fn launch(&self, dry_run: bool, actor: &str) -> Result<Operation, LaunchError> {
        let plan = self.plan().await.map_err(LaunchError::BadRequest)?;
        *self.cache.lock().unwrap() = None;
        self.manager.launch(SyncRequest {
            commit: format!("web:{actor}"),
            dry_run: Some(dry_run),
            delete_orphans: false,
            plan: Some(plan),
        })
    }

    pub fn get(&self, id: &str) -> Option<Operation> {
        self.manager.get(id)
    }
}
