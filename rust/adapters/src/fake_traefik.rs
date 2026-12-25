//! Faux Coolify pour la synchronisation Traefik : exécute réellement le writer (`FsWriter`) sur des dossiers temporaires, un par
//! serveur, comme le ferait le service éphémère. Sert aux tests d'intégration de la gateway.

use crate::FsWriter;
use async_trait::async_trait;
use deployer_application::deploy::CoolifyError;
use deployer_application::traefik::{CreateService, ProxyState, ServiceInfo, TraefikCoolify};
use deployer_domain::traefik::{Batch, WriterResult};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Mutex;

/// Image que le faux proxy ne sait pas démarrer.
pub const BROKEN_IMAGE: &str = "traefik:v3.9";

#[derive(Default)]
struct State {
    services: HashMap<String, (String, String)>,
    n: usize,
    deleted: Vec<String>,
    created: usize,
    proxy_cfg: HashMap<String, String>,
    status: HashMap<String, String>,
    writes: Vec<(String, String)>,
    restarts: Vec<String>,
}

pub struct FakeTraefikCoolify {
    root: PathBuf,
    history_max: usize,
    st: Mutex<State>,
    /// Tant qu'il est présent, la création attend sa libération (opération « en cours »).
    gate: Mutex<bool>,
    pub fail_create: Mutex<bool>,
    pub no_logs: Mutex<bool>,
    /// Refuse l'écriture qui remet une configuration saine après une première écriture (restauration impossible).
    pub fail_restore_write: Mutex<bool>,
}

impl FakeTraefikCoolify {
    pub fn new(root: impl Into<PathBuf>, history_max: usize) -> Self {
        Self {
            root: root.into(),
            history_max,
            st: Mutex::default(),
            gate: Mutex::default(),
            fail_create: Mutex::default(),
            no_logs: Mutex::default(),
            fail_restore_write: Mutex::default(),
        }
    }

    pub fn block_creations(&self) {
        *self.gate.lock().unwrap() = true;
    }

    pub fn unblock(&self) {
        *self.gate.lock().unwrap() = false;
    }

    pub fn dirs(&self, server: &str) -> (PathBuf, PathBuf) {
        (
            self.root.join(server).join("dynamic"),
            self.root.join(server).join("dynamic-historique"),
        )
    }

    pub fn services(&self) -> Vec<(String, String)> {
        self.st
            .lock()
            .unwrap()
            .services
            .iter()
            .map(|(u, (n, _))| (u.clone(), n.clone()))
            .collect()
    }

    pub fn add_service(&self, uuid: &str, name: &str) {
        self.st
            .lock()
            .unwrap()
            .services
            .insert(uuid.into(), (name.into(), String::new()));
    }

    pub fn deleted(&self) -> Vec<String> {
        self.st.lock().unwrap().deleted.clone()
    }

    pub fn created(&self) -> usize {
        self.st.lock().unwrap().created
    }

    pub fn set_proxy(&self, server: &str, configuration: &str, status: &str) {
        let mut s = self.st.lock().unwrap();
        s.proxy_cfg.insert(server.into(), configuration.into());
        s.status.insert(server.into(), status.into());
    }

    pub fn proxy_configuration(&self, server: &str) -> String {
        self.st
            .lock()
            .unwrap()
            .proxy_cfg
            .get(server)
            .cloned()
            .unwrap_or_default()
    }

    pub fn proxy_writes(&self) -> Vec<(String, String)> {
        self.st.lock().unwrap().writes.clone()
    }

    pub fn proxy_restarts(&self) -> Vec<String> {
        self.st.lock().unwrap().restarts.clone()
    }

    /// Exécute la commande du compose comme le ferait l'image `traefik-writer`.
    fn run(&self, server: &str, compose: &str) -> String {
        let v: serde_yaml::Value = serde_yaml::from_str(compose).unwrap_or_default();
        let svc = &v["services"]["traefik-writer"];
        let cmd: Vec<String> = svc["command"]
            .as_sequence()
            .map(|l| {
                l.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let (target, history) = self.dirs(server);
        let w = FsWriter::new(target, history, self.history_max);
        let (res, err): (WriterResult, Option<String>) = match cmd.first().map(String::as_str) {
            Some("appliquer") => {
                let b64 = svc["environment"]["FICHIERS_B64"]
                    .as_str()
                    .unwrap_or_default();
                use base64::Engine;
                let batch: Option<Batch> = base64::engine::general_purpose::STANDARD
                    .decode(b64)
                    .ok()
                    .and_then(|b| serde_json::from_slice(&b).ok());
                match batch {
                    Some(b) => {
                        let (r, e) = w.apply(&b);
                        (r, e.err())
                    }
                    None => (WriterResult::default(), Some("lot illisible".into())),
                }
            }
            Some("restaurer") => {
                let (r, e) = w.restore(cmd.get(1).map(String::as_str).unwrap_or(""));
                (r, e.err())
            }
            _ => (WriterResult::default(), Some("commande inconnue".into())),
        };
        let mut res = res;
        if let Some(e) = err {
            res.ok = false;
            res.error = e;
        }
        format!(
            "2026-12-22T10:00:00Z {}\n",
            serde_json::to_string(&res).unwrap()
        )
    }
}

#[async_trait]
impl TraefikCoolify for FakeTraefikCoolify {
    async fn create_service(&self, s: CreateService) -> Result<String, CoolifyError> {
        while *self.gate.lock().unwrap() {
            tokio::time::sleep(std::time::Duration::from_millis(1)).await;
        }
        if *self.fail_create.lock().unwrap() {
            return Err(CoolifyError::Unavailable("création refusée".into()));
        }
        let logs = if *self.no_logs.lock().unwrap() {
            String::new()
        } else {
            self.run(&s.server_uuid, &s.compose)
        };
        let mut st = self.st.lock().unwrap();
        st.n += 1;
        st.created += 1;
        let uuid = format!("svc{}", st.n);
        st.services.insert(uuid.clone(), (s.name, logs));
        Ok(uuid)
    }

    async fn service_logs(
        &self,
        uuid: &str,
        _sub: &str,
        _lines: u32,
    ) -> Result<String, CoolifyError> {
        Ok(self
            .st
            .lock()
            .unwrap()
            .services
            .get(uuid)
            .map(|(_, l)| l.clone())
            .unwrap_or_default())
    }

    async fn delete_service(&self, uuid: &str) -> Result<(), CoolifyError> {
        let mut st = self.st.lock().unwrap();
        st.services.remove(uuid);
        st.deleted.push(uuid.into());
        Ok(())
    }

    async fn list_services(&self) -> Result<Vec<ServiceInfo>, CoolifyError> {
        Ok(self
            .st
            .lock()
            .unwrap()
            .services
            .iter()
            .map(|(u, (n, _))| ServiceInfo {
                uuid: u.clone(),
                name: n.clone(),
                status: "running".into(),
            })
            .collect())
    }

    async fn read_proxy(&self, server: &str) -> Result<ProxyState, CoolifyError> {
        let st = self.st.lock().unwrap();
        Ok(ProxyState {
            kind: "TRAEFIK".into(),
            status: st
                .status
                .get(server)
                .cloned()
                .unwrap_or_else(|| "running".into()),
            configuration: st.proxy_cfg.get(server).cloned().unwrap_or_default(),
        })
    }

    async fn write_proxy_configuration(
        &self,
        server: &str,
        compose: &str,
    ) -> Result<(), CoolifyError> {
        let mut st = self.st.lock().unwrap();
        let previous = st.writes.iter().filter(|(s, _)| s == server).count();
        if *self.fail_restore_write.lock().unwrap()
            && !compose.contains(BROKEN_IMAGE)
            && previous > 0
        {
            return Err(CoolifyError::Unavailable("PUT refusé".into()));
        }
        st.writes.push((server.into(), compose.into()));
        st.proxy_cfg.insert(server.into(), compose.into());
        Ok(())
    }

    /// L'image « cassée » ne démarre pas : le proxy reste à « exited ».
    async fn restart_proxy(&self, server: &str) -> Result<(), CoolifyError> {
        let mut st = self.st.lock().unwrap();
        let broken = st
            .proxy_cfg
            .get(server)
            .is_some_and(|c| c.contains(BROKEN_IMAGE));
        st.status.insert(
            server.into(),
            if broken { "exited" } else { "running" }.into(),
        );
        st.restarts.push(server.into());
        Ok(())
    }
}
