//! Mise à jour du compose du proxy Coolify : sauvegarde, écriture, redémarrage, contrôle de santé, retour arrière automatique.

use super::manager::{
    Operation, ProxyOutcome, ProxyRequest, TargetResult, TraefikError, TraefikManager,
    STATE_FAILED, STATE_RUNNING, STATE_SUCCEEDED,
};
use crate::backups::BackupError;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

pub const PROXY_APPLIED: &str = "applique";
pub const PROXY_UNCHANGED: &str = "inchange";
/// Échec, ancienne configuration restaurée et saine.
pub const PROXY_ROLLED_BACK: &str = "annule";
/// Échec, restauration impossible ou non saine : intervention manuelle.
pub const PROXY_CRITICAL: &str = "critique";
pub const PROXY_NOT_RUN: &str = "non_execute";

const LEASE: Duration = Duration::from_secs(15 * 60);

fn same_yaml(a: &str, b: &str) -> bool {
    match (
        serde_yaml::from_str::<serde_yaml::Value>(a),
        serde_yaml::from_str::<serde_yaml::Value>(b),
    ) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

fn suffix(commit: &str) -> String {
    let s: String = commit
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    if s.is_empty() {
        "inconnu".into()
    } else {
        s
    }
}

impl TraefikManager {
    /// Valide, prend le verrou global (le même que les fichiers) et lance l'opération.
    pub fn update_proxy(self: &Arc<Self>, d: ProxyRequest) -> Result<Operation, TraefikError> {
        let bad = |m: String| TraefikError::BadRequest(m);
        let Some(p) = &self.cfg.proxy else {
            return Err(bad("volet proxy désactivé".into()));
        };
        if d.configurations.is_empty() {
            return Err(bad("aucune configuration".into()));
        }
        for (n, c) in &d.configurations {
            p.validate_compose(n, c)
                .map_err(|e| bad(format!("{n} : {e}")))?;
        }
        let requested: Vec<String> = d.configurations.keys().cloned().collect();
        let order = p.ordered(&requested);
        let id = self.take("proxy", LEASE)?;
        let op = Operation {
            id: id.clone(),
            kind: "proxy".into(),
            state: STATE_RUNNING.into(),
            commit: d.commit.clone(),
            started: (self.now)(),
            finished: None,
            targets: order
                .iter()
                .map(|n| {
                    (
                        n.clone(),
                        TargetResult {
                            state: STATE_RUNNING.into(),
                            result: None,
                            error: String::new(),
                            service_deleted: false,
                            proxy: Some(ProxyOutcome::new(PROXY_NOT_RUN)),
                        },
                    )
                })
                .collect(),
        };
        self.register(op.clone(), String::new());
        let me = self.clone();
        tokio::spawn(async move {
            let mut stop = false;
            for name in &order {
                if stop {
                    me.update(&id, |o| {
                        if let Some(t) = o.targets.get_mut(name) {
                            t.state = STATE_FAILED.into();
                            t.error = "non exécuté : cible précédente en échec".into();
                        }
                    });
                    continue;
                }
                let (outcome, err) = me
                    .apply_proxy(name, &d.configurations[name], &d.commit)
                    .await;
                let error = match &err {
                    Some(e) => {
                        tracing::error!(operation = %id, phase = "mise à jour du proxy Traefik", ressource = %name, erreur = %e, "❌ mise à jour du proxy Traefik : {name}");
                        stop = true;
                        e.reduced(&id)
                    }
                    None => String::new(),
                };
                tracing::info!(evt = "traefik-proxy", operation = %id, cible = %name, etat = %outcome.state, erreur = %error, "audit");
                me.update(&id, |o| {
                    if let Some(t) = o.targets.get_mut(name) {
                        t.proxy = Some(outcome);
                        t.state = if err.is_some() {
                            STATE_FAILED
                        } else {
                            STATE_SUCCEEDED
                        }
                        .into();
                        t.error = error;
                    }
                });
            }
            me.finish(&id);
            me.release(&id);
        });
        Ok(op)
    }

    fn proxy_delays(&self) -> (Duration, Duration) {
        let p = self.cfg.proxy.as_ref().expect("volet proxy");
        (
            self.proxy_timeout
                .unwrap_or(Duration::from_secs(p.timeout_secs)),
            self.proxy_stability
                .unwrap_or(Duration::from_secs(p.stability_secs)),
        )
    }

    async fn apply_proxy(
        &self,
        target: &str,
        compose: &str,
        commit: &str,
    ) -> (ProxyOutcome, Option<BackupError>) {
        let mut res = ProxyOutcome::new(PROXY_NOT_RUN);
        let server = self.cfg.targets[target].server.clone();
        let cur = match self.coolify.read_proxy(&server).await {
            Ok(c) => c,
            Err(e) => return (res, Some(e.into())),
        };
        if cur.configuration.is_empty() {
            return (res, Some(BackupError::config("configuration actuelle illisible (droit read:sensitive requis) : rien n'a été modifié")));
        }
        if same_yaml(&cur.configuration, compose) {
            res.state = PROXY_UNCHANGED.into();
            res.detail = "configuration identique à l'actuelle".into();
            return (res, None);
        }
        // sauvegarde AVANT toute modification
        match self.save_proxy(target, commit, &cur.configuration) {
            Ok(f) => res.backup = f,
            Err(e) => {
                return (
                    res,
                    Some(BackupError::config(format!(
                        "sauvegarde impossible, rien n'a été modifié : {e}"
                    ))),
                )
            }
        }
        if let Err(e) = self
            .coolify
            .write_proxy_configuration(&server, compose)
            .await
        {
            return (res, Some(e.into()));
        }
        if let Err(e) = self.coolify.restart_proxy(&server).await {
            let err = self
                .roll_back(&mut res, &server, &cur.configuration, e.into())
                .await;
            return (res, Some(err));
        }
        if let Err(e) = self.wait_proxy(&server).await {
            let err = self
                .roll_back(&mut res, &server, &cur.configuration, e)
                .await;
            return (res, Some(err));
        }
        res.state = PROXY_APPLIED.into();
        (res, None)
    }

    async fn roll_back(
        &self,
        res: &mut ProxyOutcome,
        server: &str,
        old: &str,
        cause: BackupError,
    ) -> BackupError {
        let critical = |res: &mut ProxyOutcome, note: &str, cause: BackupError| {
            res.state = PROXY_CRITICAL.into();
            cause.annotate(note.to_string())
        };
        if let Err(e) = self.coolify.write_proxy_configuration(server, old).await {
            tracing::error!(erreur = %e, "restauration du proxy impossible (écriture)");
            return critical(res, "RESTAURATION IMPOSSIBLE (écriture)", cause);
        }
        if let Err(e) = self.coolify.restart_proxy(server).await {
            tracing::error!(erreur = %e, "restauration du proxy impossible (redémarrage)");
            return critical(res, "RESTAURATION IMPOSSIBLE (redémarrage)", cause);
        }
        if let Err(e) = self.wait_proxy(server).await {
            tracing::error!(erreur = %e, "l'ancienne configuration restaurée n'est pas saine");
            return critical(
                res,
                "l'ancienne configuration restaurée n'est pas saine",
                cause,
            );
        }
        res.state = PROXY_ROLLED_BACK.into();
        cause.annotate("ancienne configuration restaurée")
    }

    /// « running » doit être observé sans interruption pendant la durée de stabilité.
    async fn wait_proxy(&self, server: &str) -> Result<(), BackupError> {
        let (timeout, stability) = self.proxy_delays();
        let limit = Instant::now() + timeout;
        let mut since: Option<Instant> = None;
        loop {
            let status = match self.coolify.read_proxy(server).await {
                Ok(e) => {
                    if e.status == "running" {
                        let s = *since.get_or_insert_with(Instant::now);
                        if s.elapsed() >= stability {
                            return Ok(());
                        }
                    } else {
                        since = None;
                    }
                    e.status
                }
                Err(_) => {
                    since = None;
                    "illisible".to_string()
                }
            };
            if Instant::now() >= limit {
                tracing::error!(dernier_etat = %status, "le proxy n'est pas revenu à « running » stable dans le délai");
                return Err(BackupError::Timeout);
            }
            tokio::time::sleep(self.interval).await;
        }
    }

    fn save_proxy(
        &self,
        target: &str,
        commit: &str,
        configuration: &str,
    ) -> Result<String, String> {
        let Some(state) = &self.state_dir else {
            return Ok("(mémoire seule)".into());
        };
        let dir = state.join("proxy-historique").join(target);
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let name = format!(
            "{}-{}.compose.yaml",
            (self.now)().format("%Y%m%dT%H%M%SZ"),
            suffix(commit)
        );
        std::fs::write(dir.join(&name), configuration).map_err(|e| e.to_string())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ =
                std::fs::set_permissions(dir.join(&name), std::fs::Permissions::from_mode(0o600));
        }
        let mut names: Vec<String> = std::fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .flatten()
            .map(|e| e.file_name().to_string_lossy().to_string())
            .collect();
        names.sort_by(|a, b| b.cmp(a));
        for old in names.iter().skip(self.cfg.history) {
            let _ = std::fs::remove_file(dir.join(old));
        }
        Ok(name)
    }
}
