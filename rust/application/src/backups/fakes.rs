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
