//! Faux en mémoire des ports du proxy, pour les tests (ici et dans la crate web).

use super::ports::*;
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use deployer_domain::deploy::Claims;
use std::collections::HashMap;
use std::sync::Mutex;

/// Horloge réglable.
pub struct ManualClock(pub Mutex<DateTime<Utc>>);

impl ManualClock {
    pub fn new(t: DateTime<Utc>) -> Self {
        Self(Mutex::new(t))
    }
    pub fn advance(&self, d: Duration) {
        let mut t = self.0.lock().unwrap();
        *t += d;
    }
}

impl crate::Clock for ManualClock {
    fn now(&self) -> DateTime<Utc> {
        *self.0.lock().unwrap()
    }
}

/// Vérificateur de jetons : `jeton → revendications`.
#[derive(Default)]
pub struct StaticVerifier {
    pub tokens: Mutex<HashMap<String, Claims>>,
    pub keys_down: Mutex<bool>,
}

impl StaticVerifier {
    pub fn with(self, token: &str, claims: Claims) -> Self {
        self.tokens.lock().unwrap().insert(token.into(), claims);
        self
    }
}

#[async_trait]
impl TokenVerifier for StaticVerifier {
    async fn verify(&self, token: &str) -> Result<Claims, TokenError> {
        if *self.keys_down.lock().unwrap() {
            return Err(TokenError::KeysUnavailable("réseau".into()));
        }
        self.tokens
            .lock()
            .unwrap()
            .get(token)
            .cloned()
            .ok_or_else(|| TokenError::Invalid("signature incorrecte".into()))
    }
}

/// Coolify simulé : variables par uuid, déploiements pilotables.
#[derive(Default)]
pub struct FakeCoolify {
    pub envs: Mutex<HashMap<(String, String), String>>,
    /// Statut renvoyé pour les déploiements (`queued`, `in_progress`, `finished`, `failed`…).
    pub deployment_status: Mutex<String>,
    pub health: Mutex<String>,
    pub fail_deploy: Mutex<Option<CoolifyError>>,
    pub fail_status: Mutex<Option<CoolifyError>>,
    pub calls: Mutex<Vec<String>>,
}

impl FakeCoolify {
    pub fn new() -> Self {
        let f = Self::default();
        *f.deployment_status.lock().unwrap() = "queued".into();
        f
    }
    pub fn set_env_value(&self, uuid: &str, name: &str, value: &str) {
        self.envs
            .lock()
            .unwrap()
            .insert((uuid.into(), name.into()), value.into());
    }
    pub fn env(&self, uuid: &str, name: &str) -> Option<String> {
        self.envs
            .lock()
            .unwrap()
            .get(&(uuid.into(), name.into()))
            .cloned()
    }
    pub fn set_status(&self, status: &str, health: &str) {
        *self.deployment_status.lock().unwrap() = status.into();
        *self.health.lock().unwrap() = health.into();
    }
    pub fn calls(&self) -> Vec<String> {
        self.calls.lock().unwrap().clone()
    }
}

#[async_trait]
impl CoolifyDeployer for FakeCoolify {
    async fn get_env(&self, uuid: &str, name: &str) -> Result<Option<String>, CoolifyError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("get_env {uuid} {name}"));
        Ok(self.env(uuid, name))
    }
    async fn set_env(
        &self,
        uuid: &str,
        name: &str,
        value: &str,
        exists: bool,
    ) -> Result<(), CoolifyError> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("set_env {uuid} {name}={value} exists={exists}"));
        self.set_env_value(uuid, name, value);
        Ok(())
    }
    async fn deploy(&self, uuid: &str) -> Result<String, CoolifyError> {
        self.calls.lock().unwrap().push(format!("deploy {uuid}"));
        if let Some(e) = self.fail_deploy.lock().unwrap().clone() {
            return Err(e);
        }
        let n = self
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|c| c.starts_with("deploy "))
            .count();
        Ok(format!("deploy-{n}"))
    }
    async fn deployment(&self, _deploy_uuid: &str) -> Result<CoolifyDeployment, CoolifyError> {
        if let Some(e) = self.fail_status.lock().unwrap().clone() {
            return Err(e);
        }
        Ok(CoolifyDeployment {
            status: self.deployment_status.lock().unwrap().clone(),
            commit: "abc1234".into(),
        })
    }
    async fn health(&self, _uuid: &str) -> Result<String, CoolifyError> {
        Ok(self.health.lock().unwrap().clone())
    }
}

#[derive(Default)]
pub struct MemStateStore(pub Mutex<Option<String>>);

impl DeployStateStore for MemStateStore {
    fn load(&self) -> Result<Option<String>, String> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn save(&self, json: &str) {
        *self.0.lock().unwrap() = Some(json.to_string());
    }
}

#[derive(Default)]
pub struct MemJournal {
    pub audits: Mutex<Vec<AuditEntry>>,
    pub incidents: Mutex<Vec<String>>,
}

impl MemJournal {
    /// Tout ce qui a été journalisé, en un seul texte (pour vérifier l'absence de secret).
    pub fn dump(&self) -> String {
        format!(
            "{:?}{:?}",
            self.audits.lock().unwrap(),
            self.incidents.lock().unwrap()
        )
    }
    pub fn decisions(&self) -> Vec<(&'static str, u16)> {
        self.audits
            .lock()
            .unwrap()
            .iter()
            .map(|a| (a.decision, a.code))
            .collect()
    }
}

impl Journal for MemJournal {
    fn audit(&self, entry: &AuditEntry) {
        self.audits.lock().unwrap().push(entry.clone());
    }
    fn incident(&self, message: &str, fields: &[(&str, String)]) {
        self.incidents
            .lock()
            .unwrap()
            .push(format!("{message} {fields:?}"));
    }
}

/// Historique des runs en mémoire.
#[derive(Default)]
pub struct MemRuns(pub Mutex<Vec<deployer_domain::Run>>);

#[async_trait]
impl crate::RunStore for MemRuns {
    async fn save(&self, run: &deployer_domain::Run) -> Result<(), crate::AppError> {
        let mut v = self.0.lock().unwrap();
        v.retain(|r| r.id != run.id);
        v.push(run.clone());
        Ok(())
    }
    async fn get(&self, id: &str) -> Result<Option<deployer_domain::Run>, crate::AppError> {
        Ok(self.0.lock().unwrap().iter().find(|r| r.id == id).cloned())
    }
    async fn list(&self, limit: usize) -> Result<Vec<deployer_domain::Run>, crate::AppError> {
        let mut v = self.0.lock().unwrap().clone();
        v.sort_by_key(|r| std::cmp::Reverse(r.started_at));
        v.truncate(limit);
        Ok(v)
    }
}
