//! Une synchronisation de crons à la fois par ressource, en tâche de fond ; les dernières opérations restent consultables, avec les
//! URL de ping réservées au dépôt qui les a lancées.

use super::sync::{synchronize, CronsReport, SyncOptions};
use crate::backups::{BackupError, HealthchecksFactory};
use crate::operations::{OperationStore, INTERRUPTED, KIND_CRONS};
use chrono::{DateTime, Utc};
use deployer_domain::backups::env::healthchecks_api_key_var;
use deployer_domain::crons::Plan;
use deployer_domain::deploy::{BackupsConfig, CronsConfig, ResourcesConfig};
use rand::RngCore;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const STATE_RUNNING: &str = "en_cours";
pub const STATE_SUCCEEDED: &str = "reussi";
pub const STATE_FAILED: &str = "echec";
const KEPT_OPERATIONS: usize = 20;

/// Corps de `POST /v1/crons/syncs`.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct CronsRequest {
    #[serde(default)]
    pub commit: String,
    /// Absent = simulation.
    #[serde(default)]
    pub dry_run: Option<bool>,
    /// Absent = vrai : le fichier poussé est la source de vérité.
    #[serde(default, rename = "supprimer_orphelins")]
    pub delete_orphans: Option<bool>,
    #[serde(default)]
    pub plan: Option<Plan>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CronsOperation {
    pub id: String,
    #[serde(rename = "etat")]
    pub state: String,
    pub dry_run: bool,
    #[serde(rename = "ressource")]
    pub resource: String,
    pub commit: String,
    #[serde(rename = "debut")]
    pub started: DateTime<Utc>,
    #[serde(rename = "fin", default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<DateTime<Utc>>,
    #[serde(rename = "erreur", default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(rename = "rapport", default, skip_serializing_if = "Option::is_none")]
    pub report: Option<CronsReport>,
    /// Dépôt propriétaire de la demande : jamais rendu par l'API (voir `Stored` pour la persistance).
    #[serde(skip)]
    repository: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CronsLaunch {
    /// Demande refusée (400).
    BadRequest(String),
    /// Une synchronisation est déjà en cours pour cet alias (409) : son identifiant.
    Busy(String),
}

type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

#[derive(Default)]
struct Ops {
    list: VecDeque<CronsOperation>,
    active: BTreeMap<String, String>,
}

pub struct CronsManager {
    resources: ResourcesConfig,
    backups: BackupsConfig,
    env: EnvFn,
    hc: Arc<dyn HealthchecksFactory>,
    ops: Arc<Mutex<Ops>>,
    store: Option<Arc<dyn OperationStore>>,
}

/// Forme persistée : le dépôt propriétaire est gardé à part de l'opération rendue par l'API.
#[derive(Serialize, Deserialize)]
struct Stored {
    repository: String,
    op: CronsOperation,
}

fn persist(store: Option<&Arc<dyn OperationStore>>, op: &CronsOperation) {
    let st = Stored {
        repository: op.repository.clone(),
        op: op.clone(),
    };
    if let (Some(s), Ok(j)) = (store, serde_json::to_string(&st)) {
        s.save(KIND_CRONS, &op.id, op.started, &j);
    }
}

impl CronsManager {
    /// Persiste les opérations et recharge l'historique : une opération restée `en_cours` est marquée en échec.
    pub fn with_store(mut self, store: Arc<dyn OperationStore>) -> Self {
        {
            let mut g = self.ops.lock().unwrap();
            let mut loaded: Vec<CronsOperation> = store
                .load(KIND_CRONS, KEPT_OPERATIONS)
                .iter()
                .filter_map(|j| serde_json::from_str::<Stored>(j).ok())
                .map(|s| CronsOperation {
                    repository: s.repository,
                    ..s.op
                })
                .collect();
            loaded.reverse();
            for op in &mut loaded {
                if op.state == STATE_RUNNING && !store.is_foreign(KIND_CRONS, &op.id) {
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

    /// Opérations connues sans URL de ping, de la plus récente à la plus ancienne.
    pub fn list(&self) -> Vec<CronsOperation> {
        self.ops
            .lock()
            .unwrap()
            .list
            .iter()
            .rev()
            .map(|o| o.clone().without_urls())
            .collect()
    }

    pub fn new(
        resources: ResourcesConfig,
        env: EnvFn,
        hc: Arc<dyn HealthchecksFactory>,
    ) -> Option<Self> {
        let backups = resources.backups.clone()?;
        Some(Self {
            resources,
            backups,
            env,
            hc,
            ops: Arc::default(),
            store: None,
        })
    }

    /// Valide la demande (le plan est revalidé en entier) puis démarre la synchronisation en arrière-plan. L'appelant a déjà été
    /// autorisé sur l'alias du plan (`authorize_crons`) et fournit son dépôt.
    pub fn launch(
        &self,
        repository: &str,
        req: CronsRequest,
    ) -> Result<CronsOperation, CronsLaunch> {
        let bad = |m: String| CronsLaunch::BadRequest(m);
        let Some(plan) = req.plan else {
            return Err(bad("plan absent".into()));
        };
        let Some(cfg): Option<&CronsConfig> = self
            .resources
            .resources
            .get(&plan.resource)
            .and_then(|r| r.crons.as_ref())
        else {
            return Err(bad("ressource sans crons sur cette gateway".into()));
        };
        plan.check(cfg.maximum as usize).map_err(bad)?;
        let key_var = healthchecks_api_key_var(&cfg.namespace);
        let key = (self.env)(&key_var).unwrap_or_default();
        if key.is_empty() {
            return Err(bad(format!(
                "variable d'environnement absente sur la gateway : {key_var}"
            )));
        }
        let dry = req.dry_run.unwrap_or(true);
        let delete = req.delete_orphans.unwrap_or(true);
        let alias = plan.resource.clone();
        let mut ops = self.ops.lock().unwrap();
        if let Some(a) = ops.active.get(&alias) {
            return Err(CronsLaunch::Busy(a.clone()));
        }
        let mut b = [0u8; 8];
        rand::thread_rng().fill_bytes(&mut b);
        let id: String = b.iter().map(|x| format!("{x:02x}")).collect();
        let op = CronsOperation {
            id: id.clone(),
            state: STATE_RUNNING.into(),
            dry_run: dry,
            resource: alias.clone(),
            commit: req.commit.clone(),
            started: Utc::now(),
            finished: None,
            error: String::new(),
            report: None,
            repository: repository.to_string(),
        };
        persist(self.store.as_ref(), &op);
        ops.list.push_back(op.clone());
        while ops.list.len() > KEPT_OPERATIONS {
            ops.list.pop_front();
        }
        ops.active.insert(alias.clone(), id.clone());
        drop(ops);
        tracing::info!(id = %id, ressource = %alias, dry_run = dry, supprimer_orphelins = delete, commit = %req.commit,
            crons = plan.crons.len(), plan_sha256 = %plan.sha256, "📥 synchronisation des crons acceptée");
        let client = self.hc.client(&key);
        let (ops, maximum, store) = (self.ops.clone(), cfg.maximum as usize, self.store.clone());
        let minutes = u64::from(self.backups.delay_minutes.max(1));
        let ping_base = self
            .backups
            .healthchecks_ping_url
            .trim_end_matches('/')
            .to_string();
        tokio::spawn(async move {
            let opts = SyncOptions {
                dry_run: dry,
                delete_orphans: delete,
                ping_base,
                maximum,
                op: id.clone(),
            };
            let mut report = CronsReport::default();
            let res = tokio::time::timeout(
                Duration::from_secs(minutes * 60),
                synchronize(&*client, &plan, &opts, &mut report),
            )
            .await
            .unwrap_or(Err(BackupError::Timeout));
            let mut g = ops.lock().unwrap();
            if let Some(op) = g.list.iter_mut().find(|o| o.id == id) {
                op.finished = Some(Utc::now());
                op.report = Some(report.clone());
                op.state = STATE_SUCCEEDED.into();
                if let Err(e) = &res {
                    op.state = STATE_FAILED.into();
                    op.error = e.reduced(&id);
                }
                persist(store.as_ref(), op);
            }
            g.active.remove(&plan.resource);
            if let Err(e) = &res {
                tracing::error!(op = %id, ressource = %plan.resource, erreur = %e, "❌ synchronisation des crons");
            }
            // le bilan ne compte que des états : jamais d'URL
            tracing::info!(id = %id, ressource = %plan.resource, dry_run = dry, bilan = %report.counts(), "🏁 synchronisation des crons terminée");
        });
        Ok(op.without_urls())
    }

    /// L'opération avec les URL de ping, uniquement pour le dépôt qui l'a lancée (sinon : inconnue).
    pub fn get(&self, id: &str, repository: &str) -> Option<CronsOperation> {
        let g = self.ops.lock().unwrap();
        g.list
            .iter()
            .find(|o| o.id == id && o.repository.eq_ignore_ascii_case(repository))
            .cloned()
    }

    /// Identifiant de la synchronisation en cours pour cet alias, vide sinon.
    pub fn active(&self, alias: &str) -> String {
        self.ops
            .lock()
            .unwrap()
            .active
            .get(alias)
            .cloned()
            .unwrap_or_default()
    }

    pub fn resources(&self) -> &ResourcesConfig {
        &self.resources
    }
}

impl CronsOperation {
    fn without_urls(mut self) -> Self {
        self.report = self.report.map(|r| r.without_urls());
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backups::fakes::FakeHealthchecks;
    use crate::operations::MemOperationStore;
    use deployer_domain::crons::{validate, CronsFile, Options};

    const YAML: &str = "
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  batch:
    serveur: project
    uuid: \"dddddddddddddddddddddddd\"
    depots: [o/batch]
    environnements: [production]
    variable: { nom: IMAGE_TAG, valeur: '^[0-9.]+$' }
    crons: { namespace: media }
sauvegardes:
  depots: [o/infra]
  refs: [refs/heads/main]
  environnements: [x]
  workflows: [\".github/workflows/s.yml@refs/heads/main\"]
  namespaces: [media]
  databasus_url: https://d.test
  healthchecks_url: https://h.test
  healthchecks_ping_url: https://p.test/ping
";

    fn manager(store: Arc<MemOperationStore>) -> CronsManager {
        let hc = FakeHealthchecks::new(&["K"]);
        let env: EnvFn = Arc::new(|k| (k == "HC_API_KEY_MEDIA").then(|| "K".to_string()));
        CronsManager::new(ResourcesConfig::parse(YAML).unwrap(), env, Arc::new(hc))
            .unwrap()
            .with_store(store)
    }

    #[tokio::test]
    async fn operations_survive_a_restart_and_an_interrupted_one_fails() {
        let store = Arc::new(MemOperationStore::default());
        let m = manager(store.clone());
        let plan = validate(
            &CronsFile::parse(
                "version: 1\nressource: batch\ncrons:\n  ab:\n    nom: X\n    periode: 1h\n",
            )
            .unwrap(),
            &Options::default(),
        )
        .plan
        .unwrap();
        let op = m
            .launch(
                "o/batch",
                CronsRequest {
                    plan: Some(plan),
                    ..Default::default()
                },
            )
            .unwrap();
        for _ in 0..200 {
            if m.get(&op.id, "o/batch")
                .is_some_and(|o| o.state != STATE_RUNNING)
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        let m2 = manager(store.clone());
        let got = m2.get(&op.id, "o/batch").expect("rechargée");
        assert_eq!(got.state, STATE_SUCCEEDED);
        assert!(
            m2.get(&op.id, "autre/depot").is_none(),
            "le dépôt propriétaire est conservé"
        );
        // une opération restée en cours est marquée en échec au redémarrage
        let mut running = got.clone();
        running.id = "zz".into();
        running.state = STATE_RUNNING.into();
        persist(Some(&(store.clone() as Arc<dyn OperationStore>)), &running);
        let m3 = manager(store);
        let o = m3.get("zz", "o/batch").unwrap();
        assert_eq!(
            (o.state.as_str(), o.error.as_str()),
            (STATE_FAILED, INTERRUPTED)
        );
        assert_eq!(m3.list().len(), 2);
    }
}
