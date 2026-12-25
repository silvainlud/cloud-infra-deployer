//! Faux en mémoire des ports de sauvegarde (réutilisables par les tests des adaptateurs et de l'interface web).

use super::healthchecks::{Channel, Check, HealthchecksFactory, HealthchecksPort, Spec};
use super::BackupError;
use async_trait::async_trait;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

/// Check tel que Healthchecks le renverrait après avoir appliqué `spec`.
pub fn check_of(spec: &Spec, uuid: &str) -> Check {
    Check {
        uuid: uuid.into(),
        name: spec.name.clone(),
        slug: spec.slug.clone(),
        tags: spec.tags.clone(),
        desc: spec.desc.clone(),
        schedule: if spec.timeout_secs > 0 {
            String::new()
        } else {
            spec.schedule.clone()
        },
        tz: if spec.timeout_secs > 0 {
            String::new()
        } else {
            spec.tz.clone()
        },
        timeout: spec.timeout_secs,
        grace: spec.grace_secs,
        methods: spec.methods.clone(),
        filter_http_body: spec.filter_http_body,
        success_kw: spec.success_kw.clone(),
        failure_kw: spec.failure_kw.clone(),
        filter_default_fail: spec.filter_default_fail,
        status: "new".into(),
        last_ping: String::new(),
        channels: spec.channels.clone(),
    }
}

#[derive(Default)]
struct Project {
    checks: Vec<Check>,
    channels: Vec<Channel>,
}

#[derive(Default)]
struct HcState {
    /// Clé d'API → projet.
    projects: BTreeMap<String, Project>,
    next: u32,
    /// Journal des écritures : « upsert slug », « delete uuid »…
    writes: Vec<String>,
    /// Si présent, tout appel échoue avec cette erreur.
    fail: Option<BackupError>,
}

/// Faux serveur Healthchecks : un projet par clé d'API.
#[derive(Clone, Default)]
pub struct FakeHealthchecks {
    state: Arc<Mutex<HcState>>,
}

impl FakeHealthchecks {
    pub fn new(keys: &[&str]) -> Self {
        let f = Self::default();
        for k in keys {
            f.state
                .lock()
                .unwrap()
                .projects
                .entry((*k).into())
                .or_default();
        }
        f
    }
    pub fn add_channel(&self, key: &str, id: &str, name: &str, kind: &str) {
        self.state
            .lock()
            .unwrap()
            .projects
            .entry(key.into())
            .or_default()
            .channels
            .push(Channel {
                id: id.into(),
                name: name.into(),
                kind: kind.into(),
            });
    }
    /// Insère directement un check (état préexistant d'un test).
    pub fn seed(&self, key: &str, check: Check) {
        self.state
            .lock()
            .unwrap()
            .projects
            .entry(key.into())
            .or_default()
            .checks
            .push(check);
    }
    /// Fixe l'état et le dernier ping d'un check existant (tests de lecture d'état).
    pub fn set_status(&self, key: &str, slug: &str, status: &str, last_ping: &str) {
        let mut s = self.state.lock().unwrap();
        if let Some(c) = s
            .projects
            .get_mut(key)
            .and_then(|p| p.checks.iter_mut().find(|c| c.slug == slug))
        {
            c.status = status.into();
            c.last_ping = last_ping.into();
        }
    }
    pub fn checks(&self, key: &str) -> Vec<Check> {
        self.state
            .lock()
            .unwrap()
            .projects
            .get(key)
            .map(|p| p.checks.clone())
            .unwrap_or_default()
    }
    pub fn writes(&self) -> Vec<String> {
        self.state.lock().unwrap().writes.clone()
    }
    pub fn fail_with(&self, e: Option<BackupError>) {
        self.state.lock().unwrap().fail = e;
    }
}

struct HcClient {
    key: String,
    f: FakeHealthchecks,
}

impl HcClient {
    fn with<T>(
        &self,
        w: impl FnOnce(&mut HcState, &str) -> Result<T, BackupError>,
    ) -> Result<T, BackupError> {
        let mut s = self.f.state.lock().unwrap();
        if let Some(e) = s.fail.clone() {
            return Err(e);
        }
        if !s.projects.contains_key(&self.key) {
            return Err(BackupError::Healthchecks {
                code: 401,
                message: "clé d'API inconnue".into(),
            });
        }
        w(&mut s, &self.key)
    }
}

fn project<'a>(s: &'a mut HcState, k: &str) -> &'a mut Project {
    s.projects.get_mut(k).expect("projet vérifié")
}

#[async_trait]
impl HealthchecksPort for HcClient {
    async fn list(&self) -> Result<Vec<Check>, BackupError> {
        self.with(|s, k| Ok(project(s, k).checks.clone()))
    }
    async fn channels(&self) -> Result<Vec<Channel>, BackupError> {
        self.with(|s, k| Ok(project(s, k).channels.clone()))
    }
    async fn read(&self, slug: &str) -> Result<Option<Check>, BackupError> {
        self.with(|s, k| {
            Ok(project(s, k)
                .checks
                .iter()
                .find(|c| c.slug == slug)
                .cloned())
        })
    }
    async fn upsert(&self, spec: &Spec) -> Result<(Check, bool), BackupError> {
        self.with(|s, k| {
            if spec.grace_secs < 60 {
                return Err(BackupError::Healthchecks {
                    code: 400,
                    message: "grace trop court".into(),
                });
            }
            s.writes.push(format!("upsert {}", spec.slug));
            s.next += 1;
            let uuid = format!("00000000-0000-0000-0000-{:012}", s.next);
            let p = project(s, k);
            if let Some(c) = p.checks.iter_mut().find(|c| c.slug == spec.slug) {
                let mut n = check_of(spec, &c.uuid);
                if !spec.channels_set {
                    n.channels = c.channels.clone();
                }
                *c = n.clone();
                return Ok((n, false));
            }
            let n = check_of(spec, &uuid);
            p.checks.push(n.clone());
            Ok((n, true))
        })
    }
    async fn read_uuid(&self, uuid: &str) -> Result<Option<Check>, BackupError> {
        self.with(|s, k| {
            Ok(project(s, k)
                .checks
                .iter()
                .find(|c| c.uuid == uuid)
                .cloned())
        })
    }
    async fn update(&self, uuid: &str, spec: &Spec) -> Result<Check, BackupError> {
        self.with(|s, k| {
            s.writes.push(format!("update {uuid}"));
            let p = project(s, k);
            let Some(c) = p.checks.iter_mut().find(|c| c.uuid == uuid) else {
                return Err(BackupError::Healthchecks {
                    code: 404,
                    message: "not found".into(),
                });
            };
            let mut n = check_of(spec, uuid);
            if !spec.channels_set {
                n.channels = c.channels.clone();
            }
            *c = n.clone();
            Ok(n)
        })
    }
    async fn pause(&self, uuid: &str) -> Result<(), BackupError> {
        self.with(|s, k| {
            s.writes.push(format!("pause {uuid}"));
            if let Some(c) = project(s, k).checks.iter_mut().find(|c| c.uuid == uuid) {
                c.status = "paused".into();
            }
            Ok(())
        })
    }
    async fn delete(&self, uuid: &str) -> Result<(), BackupError> {
        self.with(|s, k| {
            s.writes.push(format!("delete {uuid}"));
            let p = project(s, k);
            let before = p.checks.len();
            p.checks.retain(|c| c.uuid != uuid);
            if p.checks.len() == before {
                return Err(BackupError::Healthchecks {
                    code: 404,
                    message: "not found".into(),
                });
            }
            Ok(())
        })
    }
}

impl HealthchecksFactory for FakeHealthchecks {
    fn client(&self, api_key: &str) -> Arc<dyn HealthchecksPort> {
        Arc::new(HcClient {
            key: api_key.into(),
            f: self.clone(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backups::healthchecks::{TAG_MANAGED, WORD_FAILURE, WORD_SUCCESS};

    fn spec() -> Spec {
        Spec {
            name: "Sauvegarde keycloak".into(),
            slug: "db-keycloak".into(),
            tags: TAG_MANAGED.into(),
            schedule: "0 2 * * *".into(),
            tz: "UTC".into(),
            grace_secs: 7200,
            methods: "POST".into(),
            filter_http_body: true,
            success_kw: WORD_SUCCESS.into(),
            failure_kw: WORD_FAILURE.into(),
            ..Default::default()
        }
    }

    #[tokio::test]
    async fn upsert_creates_updates_and_stays_idempotent() {
        let f = FakeHealthchecks::new(&["k"]);
        let c = f.client("k");
        let (ck, created) = c.upsert(&spec()).await.unwrap();
        assert!(created && !ck.uuid.is_empty());
        let (ck2, created) = c.upsert(&spec()).await.unwrap();
        assert!(!created && ck2.uuid == ck.uuid);
        assert_eq!(f.checks("k").len(), 1);
        assert!(c.read("absent").await.unwrap().is_none());
        let mut s = spec();
        s.grace_secs = 10;
        assert!(c
            .upsert(&s)
            .await
            .unwrap_err()
            .to_string()
            .contains("grace"));
    }

    #[tokio::test]
    async fn a_wrong_key_is_a_401_without_the_key_in_the_message() {
        let f = FakeHealthchecks::new(&["bonne"]);
        let err = f
            .client("mauvaise-cle-secrete")
            .list()
            .await
            .unwrap_err()
            .to_string();
        assert!(err.contains("401") && !err.contains("mauvaise-cle-secrete"));
    }

    #[tokio::test]
    async fn delete_removes_and_unknown_uuid_is_404() {
        let f = FakeHealthchecks::new(&["k"]);
        let c = f.client("k");
        let (ck, _) = c.upsert(&spec()).await.unwrap();
        assert!(ck.is_managed());
        c.delete(&ck.uuid).await.unwrap();
        assert!(c.read_uuid(&ck.uuid).await.unwrap().is_none());
        assert!(c.delete(&ck.uuid).await.is_err());
    }
}

// ---- Databasus ----

use super::databasus::{
    BackupConfig, Database, DatabasusPort, DbSettings, LimitedAccount, LimitedCheck, Notifier,
    S3Storage, Storage, Webhook, Workspace,
};

#[derive(Default)]
struct DbsState {
    email: String,
    password: String,
    connected: bool,
    version: String,
    next: u32,
    workspaces: Vec<Workspace>,
    storages: Vec<(String, Storage, S3Storage)>,
    notifiers: Vec<(String, Notifier)>,
    /// (espace, base, mot de passe stocké)
    databases: Vec<(Database, String)>,
    configs: BTreeMap<String, BackupConfig>,
    writes: Vec<String>,
    fail: Option<BackupError>,
}

/// Faux Databasus : mêmes règles que l'API (secrets jamais relus, mot de passe conservé si omis à la mise à jour).
#[derive(Clone, Default)]
pub struct FakeDatabasus {
    state: Arc<Mutex<DbsState>>,
}

impl FakeDatabasus {
    pub fn new(email: &str, password: &str) -> Self {
        let f = Self::default();
        {
            let mut s = f.state.lock().unwrap();
            s.email = email.into();
            s.password = password.into();
            s.version = super::databasus::TARGET_VERSION.into();
        }
        f
    }
    pub fn set_version(&self, v: &str) {
        self.state.lock().unwrap().version = v.into();
    }
    /// Fixe la dernière sauvegarde d'une base existante (tests de lecture d'état).
    pub fn set_last_backup(&self, name: &str, time: Option<&str>, error: Option<&str>) {
        let mut s = self.state.lock().unwrap();
        for (d, _) in s.databases.iter_mut().filter(|(d, _)| d.name == name) {
            d.last_backup_time = time.map(|t| serde_json::json!(t));
            d.last_backup_error_message = error.map(String::from);
        }
    }
    pub fn writes(&self) -> Vec<String> {
        self.state.lock().unwrap().writes.clone()
    }
    pub fn fail_with(&self, e: Option<BackupError>) {
        self.state.lock().unwrap().fail = e;
    }
    pub fn databases_of(&self, workspace_name: &str) -> Vec<Database> {
        let s = self.state.lock().unwrap();
        let Some(ws) = s.workspaces.iter().find(|w| w.name == workspace_name) else {
            return vec![];
        };
        s.databases
            .iter()
            .filter(|(d, _)| d.workspace_id == ws.id)
            .map(|(d, _)| d.clone())
            .collect()
    }
    /// Mot de passe stocké pour une base (assertions de tests uniquement).
    pub fn stored_password(&self, database_name: &str) -> Option<String> {
        self.state
            .lock()
            .unwrap()
            .databases
            .iter()
            .find(|(d, _)| d.name == database_name)
            .map(|(_, p)| p.clone())
    }
    /// Clés S3 stockées pour un stockage (assertions de tests uniquement).
    pub fn stored_s3_keys(&self, storage_name: &str) -> Option<(String, String)> {
        self.state
            .lock()
            .unwrap()
            .storages
            .iter()
            .find(|(_, s, _)| s.name == storage_name)
            .map(|(_, _, k)| (k.s3_access_key.clone(), k.s3_secret_key.clone()))
    }
    pub fn notifiers_of(&self, workspace_name: &str) -> Vec<Notifier> {
        let s = self.state.lock().unwrap();
        let Some(ws) = s.workspaces.iter().find(|w| w.name == workspace_name) else {
            return vec![];
        };
        s.notifiers
            .iter()
            .filter(|(w, _)| *w == ws.id)
            .map(|(_, n)| n.clone())
            .collect()
    }
    pub fn storages_of(&self, workspace_name: &str) -> Vec<Storage> {
        let s = self.state.lock().unwrap();
        let Some(ws) = s.workspaces.iter().find(|w| w.name == workspace_name) else {
            return vec![];
        };
        s.storages
            .iter()
            .filter(|(w, _, _)| *w == ws.id)
            .map(|(_, st, _)| st.clone())
            .collect()
    }
    pub fn config_of(&self, database_name: &str) -> Option<BackupConfig> {
        let s = self.state.lock().unwrap();
        let id = s
            .databases
            .iter()
            .find(|(d, _)| d.name == database_name)?
            .0
            .id
            .clone();
        s.configs.get(&id).cloned()
    }
    /// Pré-remplit un espace (état préexistant d'un test).
    pub fn seed_workspace(&self, name: &str) -> String {
        let mut s = self.state.lock().unwrap();
        s.next += 1;
        let id = format!("ws-{}", s.next);
        s.workspaces.push(Workspace {
            id: id.clone(),
            name: name.into(),
        });
        id
    }
    pub fn seed_database(
        &self,
        workspace_id: &str,
        name: &str,
        settings: DbSettings,
        notifiers: Vec<String>,
    ) -> String {
        let mut s = self.state.lock().unwrap();
        s.next += 1;
        let id = format!("db-{}", s.next);
        let pw = settings.password.clone();
        let mut st = settings;
        st.password.clear();
        s.databases.push((
            Database {
                id: id.clone(),
                name: name.into(),
                workspace_id: workspace_id.into(),
                settings: st,
                notifier_ids: notifiers,
                last_backup_time: None,
                last_backup_error_message: None,
            },
            pw,
        ));
        id
    }
}

fn dbs_err(status: u16, code: &str, detail: &str) -> BackupError {
    BackupError::Databasus {
        status,
        code: code.into(),
        detail: detail.into(),
        fields: vec![],
    }
}

impl FakeDatabasus {
    fn with<T>(
        &self,
        w: impl FnOnce(&mut DbsState) -> Result<T, BackupError>,
    ) -> Result<T, BackupError> {
        let mut s = self.state.lock().unwrap();
        if let Some(e) = s.fail.clone() {
            return Err(e);
        }
        w(&mut s)
    }
    fn authed<T>(
        &self,
        w: impl FnOnce(&mut DbsState) -> Result<T, BackupError>,
    ) -> Result<T, BackupError> {
        self.with(|s| {
            if !s.connected {
                return Err(dbs_err(401, "UNAUTHORIZED", "session requise"));
            }
            w(s)
        })
    }
}

fn new_id(s: &mut DbsState, p: &str) -> String {
    s.next += 1;
    format!("{p}-{}", s.next)
}

#[async_trait]
impl DatabasusPort for FakeDatabasus {
    async fn connect(&self, email: &str, password: &str) -> Result<(), BackupError> {
        self.with(|s| {
            if s.email != email || s.password != password {
                return Err(dbs_err(
                    401,
                    "INVALID_CREDENTIALS",
                    "identifiants invalides",
                ));
            }
            s.connected = true;
            Ok(())
        })
    }
    async fn version(&self) -> Result<String, BackupError> {
        self.with(|s| Ok(s.version.clone()))
    }
    async fn list_workspaces(&self) -> Result<Vec<Workspace>, BackupError> {
        self.authed(|s| Ok(s.workspaces.clone()))
    }
    async fn create_workspace(&self, name: &str) -> Result<Workspace, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("workspace {name}"));
            let w = Workspace {
                id: new_id(s, "ws"),
                name: name.into(),
            };
            s.workspaces.push(w.clone());
            Ok(w)
        })
    }
    async fn list_storages(&self, ws: &str) -> Result<Vec<Storage>, BackupError> {
        self.authed(|s| {
            Ok(s.storages
                .iter()
                .filter(|(w, _, _)| w == ws)
                .map(|(_, st, _)| st.clone())
                .collect())
        })
    }
    async fn create_storage(
        &self,
        ws: &str,
        name: &str,
        cfg: &S3Storage,
    ) -> Result<Storage, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("storage {name}"));
            let mut shown = cfg.clone();
            shown.s3_access_key.clear();
            shown.s3_secret_key.clear();
            let st = Storage {
                id: new_id(s, "st"),
                name: name.into(),
                settings: shown,
            };
            s.storages.push((ws.into(), st.clone(), cfg.clone()));
            Ok(st)
        })
    }
    async fn update_storage(
        &self,
        id: &str,
        name: &str,
        cfg: &S3Storage,
    ) -> Result<Storage, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("storage-update {name}"));
            let Some(e) = s.storages.iter_mut().find(|(_, st, _)| st.id == id) else {
                return Err(dbs_err(404, "NOT_FOUND", "stockage inconnu"));
            };
            let mut shown = cfg.clone();
            shown.s3_access_key.clear();
            shown.s3_secret_key.clear();
            e.1 = Storage {
                id: id.into(),
                name: name.into(),
                settings: shown,
            };
            e.2 = cfg.clone();
            Ok(e.1.clone())
        })
    }
    async fn list_notifiers(&self, ws: &str) -> Result<Vec<Notifier>, BackupError> {
        self.authed(|s| {
            Ok(s.notifiers
                .iter()
                .filter(|(w, _)| w == ws)
                .map(|(_, n)| n.clone())
                .collect())
        })
    }
    async fn create_notifier(
        &self,
        ws: &str,
        name: &str,
        w: &Webhook,
    ) -> Result<Notifier, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("notifier {name}"));
            let n = Notifier {
                id: new_id(s, "nt"),
                name: name.into(),
                settings: w.clone(),
            };
            s.notifiers.push((ws.into(), n.clone()));
            Ok(n)
        })
    }
    async fn update_notifier(
        &self,
        id: &str,
        name: &str,
        w: &Webhook,
    ) -> Result<Notifier, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("notifier-update {name}"));
            let Some(e) = s.notifiers.iter_mut().find(|(_, n)| n.id == id) else {
                return Err(dbs_err(404, "NOT_FOUND", "notifier inconnu"));
            };
            e.1 = Notifier {
                id: id.into(),
                name: name.into(),
                settings: w.clone(),
            };
            Ok(e.1.clone())
        })
    }
    async fn list_databases(&self, ws: &str) -> Result<Vec<Database>, BackupError> {
        self.authed(|s| {
            Ok(s.databases
                .iter()
                .filter(|(d, _)| d.workspace_id == ws)
                .map(|(d, _)| d.clone())
                .collect())
        })
    }
    async fn check_limited_account(
        &self,
        _ws: &str,
        st: &DbSettings,
    ) -> Result<LimitedCheck, BackupError> {
        self.authed(|_| {
            Ok(LimitedCheck {
                is_advisable: !st.username.starts_with("limited-"),
                privileges: vec![],
            })
        })
    }
    async fn create_limited_account(
        &self,
        _ws: &str,
        _st: &DbSettings,
    ) -> Result<LimitedAccount, BackupError> {
        self.authed(|s| {
            s.writes.push("limited-account".into());
            let n = new_id(s, "limited");
            Ok(LimitedAccount {
                username: n.clone(),
                password: format!("pw-{n}"),
            })
        })
    }
    async fn create_database(
        &self,
        ws: &str,
        name: &str,
        st: &DbSettings,
        notifiers: &[String],
    ) -> Result<Database, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("database {name}"));
            let mut shown = st.clone();
            let pw = std::mem::take(&mut shown.password);
            let d = Database {
                id: new_id(s, "db"),
                name: name.into(),
                workspace_id: ws.into(),
                settings: shown,
                notifier_ids: notifiers.to_vec(),
                last_backup_time: None,
                last_backup_error_message: None,
            };
            s.databases.push((d.clone(), pw));
            Ok(d)
        })
    }
    async fn update_database(
        &self,
        id: &str,
        name: &str,
        st: &DbSettings,
        notifiers: &[String],
    ) -> Result<Database, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("database-update {name}"));
            let Some(e) = s.databases.iter_mut().find(|(d, _)| d.id == id) else {
                return Err(dbs_err(404, "NOT_FOUND", "base inconnue"));
            };
            let mut shown = st.clone();
            if !shown.password.is_empty() {
                e.1 = std::mem::take(&mut shown.password);
            }
            e.0.name = name.into();
            e.0.settings = shown;
            e.0.notifier_ids = notifiers.to_vec();
            Ok(e.0.clone())
        })
    }
    async fn read_backup_config(&self, db: &str) -> Result<BackupConfig, BackupError> {
        self.authed(|s| Ok(s.configs.get(db).cloned().unwrap_or_default()))
    }
    async fn save_backup_config(
        &self,
        db: &str,
        cfg: &BackupConfig,
    ) -> Result<BackupConfig, BackupError> {
        self.authed(|s| {
            s.writes.push(format!("config {db}"));
            let mut c = cfg.clone();
            c.database_id.clear();
            s.configs.insert(db.into(), c.clone());
            Ok(c)
        })
    }
}

#[cfg(test)]
mod databasus_tests {
    use super::*;

    #[tokio::test]
    async fn the_session_is_required_and_secrets_are_never_read_back() {
        let f = FakeDatabasus::new("a@b", "mdp");
        assert!(f.list_workspaces().await.is_err());
        assert!(f.connect("a@b", "mauvais").await.is_err());
        f.connect("a@b", "mdp").await.unwrap();
        let ws = f.create_workspace("Infra").await.unwrap();
        let s3 = S3Storage {
            kind: "S3".into(),
            s3_bucket: "b".into(),
            s3_access_key: "AK".into(),
            s3_secret_key: "SK".into(),
            ..Default::default()
        };
        let st = f.create_storage(&ws.id, "s3", &s3).await.unwrap();
        assert!(st.settings.s3_access_key.is_empty());
        assert_eq!(f.stored_s3_keys("s3"), Some(("AK".into(), "SK".into())));
        let db = DbSettings {
            kind: "POSTGRES_LOGICAL".into(),
            username: "u".into(),
            password: "secret".into(),
            ..Default::default()
        };
        let d = f.create_database(&ws.id, "kc", &db, &[]).await.unwrap();
        assert!(d.settings.password.is_empty());
        let upd = DbSettings {
            password: String::new(),
            host: "h2".into(),
            ..db.clone()
        };
        f.update_database(&d.id, "kc", &upd, &[]).await.unwrap();
        assert_eq!(
            f.stored_password("kc").as_deref(),
            Some("secret"),
            "mot de passe conservé"
        );
    }

    #[tokio::test]
    async fn limited_accounts_are_recognised() {
        let f = FakeDatabasus::new("a", "b");
        f.connect("a", "b").await.unwrap();
        let admin = DbSettings {
            username: "postgres".into(),
            ..Default::default()
        };
        assert!(
            f.check_limited_account("w", &admin)
                .await
                .unwrap()
                .is_advisable
        );
        let acc = f.create_limited_account("w", &admin).await.unwrap();
        let limited = DbSettings {
            username: acc.username,
            ..Default::default()
        };
        assert!(
            !f.check_limited_account("w", &limited)
                .await
                .unwrap()
                .is_advisable
        );
    }
}
pub use super::fake_zerobyte::FakeZerobyte;
