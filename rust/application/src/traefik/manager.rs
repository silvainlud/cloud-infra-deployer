//! Opérations Traefik en arrière-plan : un verrou global à bail (persisté), idempotence des demandes identiques, un service
//! éphémère par cible, supprimé quoi qu'il arrive.

use super::ports::{CreateService, TraefikCoolify};
use crate::backups::BackupError;
use crate::operations::{OperationStore, INTERRUPTED, KIND_TRAEFIK};
use chrono::{DateTime, Utc};
use deployer_domain::traefik::{
    b64_map, extract_result, validate, Batch, TraefikConfig, WriterResult, COMPOSE_SERVICE,
    SERVICE_PREFIX,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

pub const STATE_RUNNING: &str = "en_cours";
pub const STATE_SUCCEEDED: &str = "reussi";
pub const STATE_FAILED: &str = "echec";

/// Refus d'une demande.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TraefikError {
    /// Une autre opération détient le verrou global (409).
    #[error("une opération est déjà en cours : {0}")]
    Busy(String),
    /// Lot ou paramètre invalide (400).
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Internal(String),
}

/// Fichiers propres à une cible.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LotCible {
    #[serde(rename = "fichiers", default, with = "b64_map")]
    pub files: BTreeMap<String, Vec<u8>>,
}

/// Demande de synchronisation : un lot par cible, jamais le même ensemble imposé aux deux serveurs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SyncRequest {
    #[serde(default)]
    pub commit: String,
    #[serde(rename = "cibles", default)]
    pub targets: BTreeMap<String, LotCible>,
}

/// Un compose complet par cible, envoyé tel quel à Coolify après validation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyRequest {
    #[serde(default)]
    pub commit: String,
    #[serde(rename = "configurations", default)]
    pub configurations: BTreeMap<String, String>,
}

/// État du volet proxy pour une cible.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProxyOutcome {
    #[serde(rename = "etat")]
    pub state: String,
    #[serde(
        rename = "sauvegarde",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub backup: String,
    #[serde(rename = "detail", default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

impl ProxyOutcome {
    pub(super) fn new(state: &str) -> Self {
        Self {
            state: state.into(),
            backup: String::new(),
            detail: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetResult {
    #[serde(rename = "etat")]
    pub state: String,
    #[serde(rename = "resultat", default, skip_serializing_if = "Option::is_none")]
    pub result: Option<WriterResult>,
    #[serde(rename = "erreur", default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(rename = "service_supprime")]
    pub service_deleted: bool,
    #[serde(rename = "proxy", default, skip_serializing_if = "Option::is_none")]
    pub proxy: Option<ProxyOutcome>,
}

/// Visible par l'API (GET).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operation {
    pub id: String,
    /// `synchronisation`, `restauration` ou `proxy`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "etat")]
    pub state: String,
    #[serde(rename = "commit", default, skip_serializing_if = "String::is_empty")]
    pub commit: String,
    #[serde(rename = "debut")]
    pub started: DateTime<Utc>,
    #[serde(rename = "fin", default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<DateTime<Utc>>,
    #[serde(rename = "cibles")]
    pub targets: BTreeMap<String, TargetResult>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Lock {
    id: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(rename = "debut")]
    started: DateTime<Utc>,
    #[serde(rename = "bail")]
    lease_end: DateTime<Utc>,
}

#[derive(Default)]
pub(super) struct Inner {
    ops: HashMap<String, (Operation, String)>,
    active: Option<Lock>,
}

pub struct TraefikManager {
    pub(super) cfg: TraefikConfig,
    pub(super) coolify: Arc<dyn TraefikCoolify>,
    pub(super) now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>,
    /// Dossier d'état (`traefik.lock`, historique du proxy) ; `None` = mémoire seule.
    pub(super) state_dir: Option<PathBuf>,
    /// Période d'interrogation des logs et de l'état du proxy.
    pub interval: Duration,
    pub sync_lease: Duration,
    /// Surcharges pour les tests ; `None` = valeurs de traefik.yaml.
    pub target_timeout: Option<Duration>,
    pub proxy_timeout: Option<Duration>,
    pub proxy_stability: Option<Duration>,
    pub(super) inner: Arc<Mutex<Inner>>,
    store: Option<Arc<dyn OperationStore>>,
}

fn new_id() -> String {
    use rand::RngCore;
    let mut b = [0u8; 8];
    rand::thread_rng().fill_bytes(&mut b);
    format!(
        "syn_{}",
        b.iter().map(|x| format!("{x:02x}")).collect::<String>()
    )
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn fingerprint(d: &SyncRequest) -> String {
    let mut h = Sha256::new();
    h.update(format!("{}\n", d.commit).as_bytes());
    for (c, lot) in &d.targets {
        h.update(format!("cible:{c}\n").as_bytes());
        for (n, b) in &lot.files {
            h.update(format!("{n}\0{}\n", hex(&Sha256::digest(b))).as_bytes());
        }
    }
    hex(&h.finalize())
}

impl TraefikManager {
    pub fn new(
        cfg: TraefikConfig,
        coolify: Arc<dyn TraefikCoolify>,
        state_dir: Option<PathBuf>,
    ) -> Self {
        Self {
            cfg,
            coolify,
            now: Arc::new(Utc::now),
            state_dir,
            interval: Duration::from_secs(2),
            sync_lease: Duration::from_secs(5 * 60),
            target_timeout: None,
            proxy_timeout: None,
            proxy_stability: None,
            inner: Arc::default(),
            store: None,
        }
    }

    /// Persiste les opérations et recharge l'historique : une opération restée `en_cours` (arrêt brutal) est marquée en échec.
    pub fn with_store(mut self, store: Arc<dyn OperationStore>) -> Self {
        let now = (self.now)();
        {
            let mut g = self.inner.lock().unwrap();
            for json in store.load(KIND_TRAEFIK, 200) {
                let Ok(mut op) = serde_json::from_str::<Operation>(&json) else {
                    continue;
                };
                if op.state == STATE_RUNNING && !store.is_foreign(KIND_TRAEFIK, &op.id) {
                    op.state = STATE_FAILED.into();
                    op.finished = Some(now);
                    for t in op.targets.values_mut() {
                        if t.state == STATE_RUNNING {
                            t.state = STATE_FAILED.into();
                            t.error = INTERRUPTED.into();
                        }
                    }
                    if let Ok(j) = serde_json::to_string(&op) {
                        store.save(KIND_TRAEFIK, &op.id, op.started, &j);
                    }
                }
                g.ops.insert(op.id.clone(), (op, String::new()));
            }
        }
        self.store = Some(store);
        self
    }

    fn persist(&self, op: &Operation) {
        if let (Some(s), Ok(j)) = (&self.store, serde_json::to_string(op)) {
            s.save(KIND_TRAEFIK, &op.id, op.started, &j);
        }
    }

    /// Opérations connues, de la plus récente à la plus ancienne.
    pub fn list(&self) -> Vec<Operation> {
        let mut v: Vec<Operation> = self
            .inner
            .lock()
            .unwrap()
            .ops
            .values()
            .map(|(o, _)| o.clone())
            .collect();
        v.sort_by_key(|o| std::cmp::Reverse(o.started));
        v
    }

    pub fn with_clock(mut self, now: Arc<dyn Fn() -> DateTime<Utc> + Send + Sync>) -> Self {
        self.now = now;
        self
    }

    pub fn config(&self) -> &TraefikConfig {
        &self.cfg
    }

    fn lock_file(&self) -> Option<PathBuf> {
        self.state_dir.as_ref().map(|d| d.join("traefik.lock"))
    }

    /// Au démarrage : supprime les services éphémères orphelins puis libère le verrou resté sur disque.
    pub async fn recover(&self) -> Result<(), BackupError> {
        for s in self.coolify.list_services().await? {
            if s.name.starts_with(SERVICE_PREFIX) {
                tracing::warn!(uuid = %s.uuid, nom = %s.name, "service éphémère orphelin supprimé");
                self.coolify.delete_service(&s.uuid).await?;
            }
        }
        if let Some(f) = self.lock_file() {
            match std::fs::remove_file(&f) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(BackupError::config(format!("verrou : {e}"))),
            }
        }
        Ok(())
    }

    pub(super) fn take(&self, kind: &str, lease: Duration) -> Result<String, TraefikError> {
        let mut g = self.inner.lock().unwrap();
        let now = (self.now)();
        if let Some(a) = &g.active {
            if now < a.lease_end {
                return Err(TraefikError::Busy(a.id.clone()));
            }
        }
        let lock = Lock {
            id: new_id(),
            kind: kind.into(),
            started: now,
            lease_end: now + chrono::Duration::from_std(lease).unwrap_or_default(),
        };
        if let Some(f) = self.lock_file() {
            if let Some(dir) = f.parent() {
                std::fs::create_dir_all(dir).map_err(|e| TraefikError::Internal(e.to_string()))?;
            }
            let b = serde_json::to_vec(&lock).map_err(|e| TraefikError::Internal(e.to_string()))?;
            std::fs::write(&f, b).map_err(|e| TraefikError::Internal(e.to_string()))?;
        }
        let id = lock.id.clone();
        g.active = Some(lock);
        Ok(id)
    }

    pub(super) fn release(&self, id: &str) {
        let mut g = self.inner.lock().unwrap();
        if g.active.as_ref().is_some_and(|a| a.id == id) {
            g.active = None;
            if let Some(f) = self.lock_file() {
                let _ = std::fs::remove_file(f);
            }
        }
    }

    /// État du verrou (`GET /v1/traefik/etat`), sans donnée sensible.
    pub fn lock_state(&self) -> serde_json::Value {
        let g = self.inner.lock().unwrap();
        match &g.active {
            Some(a) if (self.now)() < a.lease_end => {
                serde_json::json!({"verrou": true, "operation": a.id, "type": a.kind, "depuis": a.started})
            }
            _ => serde_json::json!({"verrou": false}),
        }
    }

    pub fn get(&self, id: &str) -> Option<Operation> {
        self.inner
            .lock()
            .unwrap()
            .ops
            .get(id)
            .map(|(o, _)| o.clone())
    }

    pub(super) fn register(&self, op: Operation, key: String) {
        self.persist(&op);
        self.inner
            .lock()
            .unwrap()
            .ops
            .insert(op.id.clone(), (op, key));
    }

    pub(super) fn update<R>(&self, id: &str, f: impl FnOnce(&mut Operation) -> R) -> Option<R> {
        let (r, snapshot) = {
            let mut g = self.inner.lock().unwrap();
            let (o, _) = g.ops.get_mut(id)?;
            let r = f(o);
            (r, o.clone())
        };
        self.persist(&snapshot);
        Some(r)
    }

    pub(super) fn finish(&self, id: &str) {
        let now = (self.now)();
        self.update(id, |op| {
            op.state = if op.targets.values().all(|c| c.state == STATE_SUCCEEDED) {
                STATE_SUCCEEDED
            } else {
                STATE_FAILED
            }
            .into();
            op.finished = Some(now);
        });
    }

    /// Valide chaque lot, prend le verrou global et lance l'opération en arrière-plan. Renvoie `(opération, rejeu)` : une demande
    /// identique (même commit, mêmes lots) déjà connue renvoie l'opération existante.
    pub fn synchronize(
        self: &Arc<Self>,
        d: SyncRequest,
    ) -> Result<(Operation, bool), TraefikError> {
        let bad = |m: String| TraefikError::BadRequest(m);
        if d.targets.is_empty() {
            return Err(bad("aucune cible".into()));
        }
        let mut lots: BTreeMap<String, Batch> = BTreeMap::new();
        for (name, lot) in &d.targets {
            if !self.cfg.targets.contains_key(name) {
                return Err(bad(format!("cible inconnue : {name}")));
            }
            let l = &self.cfg.limits;
            if lot.files.len() > l.files {
                return Err(bad(format!("{name} : trop de fichiers")));
            }
            let mut total = 0;
            for (n, b) in &lot.files {
                if b.len() > l.bytes_per_file {
                    return Err(bad(format!("{name} : {n} : trop gros")));
                }
                total += b.len();
            }
            if total > l.bytes_total {
                return Err(bad(format!("{name} : lot trop gros")));
            }
            let batch = Batch {
                commit: d.commit.clone(),
                files: lot.files.clone(),
            };
            // le contenu des dossiers distants est inconnu ici : les références doivent être satisfaites par le lot lui-même
            // (le service éphémère revalide avec les fichiers déjà présents)
            validate(&batch, &BTreeSet::new()).map_err(|e| bad(format!("{name} : {e}")))?;
            lots.insert(name.clone(), batch);
        }
        let key = fingerprint(&d);
        {
            let g = self.inner.lock().unwrap();
            let now = (self.now)();
            for (o, k) in g.ops.values() {
                if *k == key
                    && (o.state == STATE_RUNNING || now - o.started < chrono::Duration::minutes(10))
                {
                    return Ok((o.clone(), true));
                }
            }
        }
        let id = self.take("synchronisation", self.sync_lease)?;
        let op = Operation {
            id: id.clone(),
            kind: "synchronisation".into(),
            state: STATE_RUNNING.into(),
            commit: d.commit.clone(),
            started: (self.now)(),
            finished: None,
            targets: d
                .targets
                .keys()
                .map(|c| (c.clone(), running_target()))
                .collect(),
        };
        self.register(op.clone(), key);
        let me = self.clone();
        tokio::spawn(async move {
            me.run_targets(&id, "appliquer", &[], lots).await;
            me.release(&id);
        });
        Ok((op, false))
    }

    /// Remet une entrée de l'historique sur une cible.
    pub fn restore(self: &Arc<Self>, target: &str, entry: &str) -> Result<Operation, TraefikError> {
        if !self.cfg.targets.contains_key(target) {
            return Err(TraefikError::BadRequest(format!(
                "cible inconnue : {target}"
            )));
        }
        let id = self.take("restauration", self.sync_lease)?;
        let op = Operation {
            id: id.clone(),
            kind: "restauration".into(),
            state: STATE_RUNNING.into(),
            commit: entry.into(),
            started: (self.now)(),
            finished: None,
            targets: [(target.to_string(), running_target())].into(),
        };
        self.register(op.clone(), String::new());
        let (me, target, entry) = (self.clone(), target.to_string(), entry.to_string());
        tokio::spawn(async move {
            let mut m = BTreeMap::new();
            m.insert(target, Batch::default());
            me.run_targets(&id, "restaurer", &[entry], m).await;
            me.release(&id);
        });
        Ok(op)
    }

    async fn run_targets(
        self: &Arc<Self>,
        op_id: &str,
        command: &'static str,
        args: &[String],
        lots: BTreeMap<String, Batch>,
    ) {
        let mut set = tokio::task::JoinSet::new();
        for (name, batch) in lots {
            let (me, op_id, args) = (self.clone(), op_id.to_string(), args.to_vec());
            set.spawn(async move {
                let timeout = me.target_timeout.unwrap_or(Duration::from_secs(me.cfg.limits.timeout_secs));
                let deadline = Instant::now() + timeout;
                let b = (command == "appliquer").then_some(&batch);
                let (res, deleted, err) = me.run_target(deadline, &op_id, &name, command, &args, b).await;
                let (state, error) = match &err {
                    None => (STATE_SUCCEEDED, String::new()),
                    Some(e) => {
                        tracing::error!(operation = %op_id, phase = %format!("synchronisation Traefik {command}"), ressource = %name,
                            erreur = %e, delai_secondes = timeout.as_secs(), delai_global_depasse = Instant::now() >= deadline,
                            "❌ synchronisation Traefik {command} : {name}");
                        (STATE_FAILED, e.reduced(&op_id))
                    }
                };
                tracing::info!(evt = "traefik", operation = %op_id, cible = %name, etat = state, erreur = %error, "audit");
                me.update(&op_id, |op| {
                    if let Some(t) = op.targets.get_mut(&name) {
                        t.service_deleted = deleted;
                        t.result = res;
                        t.state = state.into();
                        t.error = error;
                    }
                });
            });
        }
        while set.join_next().await.is_some() {}
        self.finish(op_id);
    }

    /// Crée le service, attend le résultat dans les logs, supprime TOUJOURS le service.
    async fn run_target(
        &self,
        deadline: Instant,
        op_id: &str,
        target: &str,
        command: &str,
        args: &[String],
        batch: Option<&Batch>,
    ) -> (Option<WriterResult>, bool, Option<BackupError>) {
        let compose = match self.cfg.compose(command, args, batch) {
            Ok(c) => c,
            Err(e) => return (None, false, Some(BackupError::config(e))),
        };
        let name = format!(
            "{SERVICE_PREFIX}{target}-{}",
            op_id.trim_start_matches("syn_")
        );
        let create = CreateService {
            name,
            project_uuid: self.cfg.project.clone(),
            environment: self.cfg.environment.clone(),
            server_uuid: self.cfg.targets[target].server.clone(),
            compose,
        };
        let uuid =
            match tokio::time::timeout_at(deadline, self.coolify.create_service(create)).await {
                Err(_) => return (None, false, Some(BackupError::Timeout)),
                Ok(Err(e)) => return (None, false, Some(e.into())),
                Ok(Ok(u)) => u,
            };
        let (res, err) = self.wait_result(deadline, &uuid).await;
        // la suppression a son propre délai : l'opération peut avoir expiré
        let del =
            tokio::time::timeout(Duration::from_secs(60), self.coolify.delete_service(&uuid)).await;
        match del {
            Ok(Ok(())) => (res, true, err),
            other => {
                let cause = match other {
                    Ok(Err(e)) => e.to_string(),
                    _ => "délai dépassé".into(),
                };
                tracing::error!(uuid = %uuid, erreur = %cause, "suppression du service éphémère impossible");
                let err = err.or_else(|| {
                    Some(
                        BackupError::config(
                            "résultat obtenu mais suppression du service impossible",
                        )
                        .annotate("service éphémère à supprimer à la main"),
                    )
                });
                (res, false, err)
            }
        }
    }

    async fn wait_result(
        &self,
        deadline: Instant,
        uuid: &str,
    ) -> (Option<WriterResult>, Option<BackupError>) {
        loop {
            let logs = tokio::time::timeout_at(
                deadline,
                self.coolify.service_logs(uuid, COMPOSE_SERVICE, 50),
            )
            .await;
            if let Ok(Ok(l)) = &logs {
                if let Some(r) = extract_result(l) {
                    return if r.ok {
                        (Some(r), None)
                    } else {
                        let e = BackupError::config(r.error.clone());
                        (Some(r), Some(e))
                    };
                }
            }
            if Instant::now() >= deadline {
                return (None, Some(BackupError::Timeout));
            }
            tokio::time::sleep_until((Instant::now() + self.interval).min(deadline)).await;
            if Instant::now() >= deadline {
                return (None, Some(BackupError::Timeout));
            }
        }
    }
}

fn running_target() -> TargetResult {
    TargetResult {
        state: STATE_RUNNING.into(),
        result: None,
        error: String::new(),
        service_deleted: false,
        proxy: None,
    }
}
