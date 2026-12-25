//! Faux Zerobyte en mémoire (contrat de la v0.47.1) : noms uniques par organisation (409), politique de rétention vide → `null`,
//! `PATCH` d'un planning avec dépôt et cron obligatoires, secrets masqués en lecture, origine du webhook limitée aux origines autorisées,
//! corps de volume strict, chemin relatif d'une racine de confiance normalisé.

use super::zerobyte::*;
use super::BackupError;
use async_trait::async_trait;
use serde_json::Value;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Default)]
pub struct ZbState {
    pub key_ok: bool,
    pub origins: Vec<String>,
    pub machines: Vec<Machine>,
    /// `GET /volumes/source-machines` répond 503 « Remote agents are disabled on this instance. ».
    pub machines_disabled: bool,
    pub repositories: Vec<Repository>,
    pub volumes: Vec<Volume>,
    pub destinations: Vec<Destination>,
    pub schedules: Vec<Schedule>,
    pub assignments: BTreeMap<i64, Vec<Assignment>>,
    /// Le bucket contient déjà un dépôt restic : l'initialisation échoue ; un dépôt existant n'est accepté qu'avec `restic_password`.
    pub restic_in_bucket: bool,
    pub restic_password: String,
    /// La prochaine création de dépôt enregistre la ligne puis échoue (état ambigu).
    pub fail_500_after_create: bool,
    /// Appels « MÉTHODE objet » dans l'ordre.
    pub calls: Vec<String>,
    /// Corps des créations de dépôts (jamais exposés en lecture).
    pub secrets_received: Vec<CreateRepository>,
    pub fail: Option<BackupError>,
    n: i64,
}

#[derive(Clone, Default)]
pub struct FakeZerobyte {
    st: Arc<Mutex<ZbState>>,
}

fn api(status: u16, m: &str) -> BackupError {
    BackupError::Zerobyte(format!("HTTP {status} : {m}"))
}

impl FakeZerobyte {
    pub fn new(origins: &[&str]) -> Self {
        let f = Self::default();
        {
            let mut s = f.st.lock().unwrap();
            s.key_ok = true;
            s.origins = origins.iter().map(|o| o.to_string()).collect();
        }
        f
    }
    pub fn with<R>(&self, f: impl FnOnce(&mut ZbState) -> R) -> R {
        f(&mut self.st.lock().unwrap())
    }
    pub fn counts(&self) -> (usize, usize, usize, usize) {
        let s = self.st.lock().unwrap();
        (
            s.repositories.len(),
            s.volumes.len(),
            s.destinations.len(),
            s.schedules.len(),
        )
    }
    pub fn calls(&self) -> Vec<String> {
        self.st.lock().unwrap().calls.clone()
    }
    /// Appels qui écrivent (tout sauf les lectures).
    pub fn writes(&self) -> Vec<String> {
        self.calls()
            .into_iter()
            .filter(|c| !c.starts_with("GET "))
            .collect()
    }
    pub fn add_machine(&self, id: &str, name: &str, status: &str, roots: &[(&str, &str)]) {
        self.with(|s| {
            s.machines.push(Machine {
                id: id.into(),
                name: name.into(),
                status: status.into(),
                trusted_roots: roots
                    .iter()
                    .map(|(i, l)| TrustedRoot {
                        id: (*i).into(),
                        label: (*l).into(),
                        can_backup: true,
                    })
                    .collect(),
            })
        });
    }
    /// Destination créée « à la main » (non gérée) ; renvoie son id.
    pub fn add_legacy_destination(&self, name: &str) -> i64 {
        self.with(|s| {
            s.n += 1;
            let id = s.n;
            s.destinations.push(Destination {
                id,
                name: name.into(),
                enabled: true,
                kind: "generic".into(),
                config: DestinationConfig {
                    kind: "generic".into(),
                    url: "https://hooks.example.test/x".into(),
                    method: "POST".into(),
                    ..Default::default()
                },
            });
            id
        })
    }
    /// Planning créé « à la main » (rétention riche, 3 essais, 20 min) rattaché aux destinations données ; renvoie (shortId, id).
    pub fn add_legacy_schedule(
        &self,
        name: &str,
        volume: &str,
        repository: &str,
        enabled: bool,
        destinations: &[i64],
    ) -> (String, i64) {
        self.with(|s| {
            s.n += 1;
            let id = s.n;
            s.n += 1;
            let short = format!("b{:06}", s.n);
            let notifications = destinations
                .iter()
                .filter_map(|d| s.destinations.iter().find(|x| x.id == *d))
                .map(|d| Attached {
                    destination_id: d.id,
                    name: d.name.clone(),
                })
                .collect();
            s.schedules.push(Schedule {
                id,
                short_id: short.clone(),
                name: name.into(),
                volume_id: 1,
                repository_id: repository.into(),
                enabled,
                cron_expression: "0 3 * * *".into(),
                retention_policy: Some(
                    serde_json::json!({"keepLast": 3, "keepDaily": 7, "keepWithinDuration": "30d"}),
                ),
                exclude_patterns: vec!["*.tmp".into()],
                include_paths: vec!["/x".into()],
                max_retries: 3,
                retry_delay: 20,
                last_backup_at: None,
                last_backup_status: None,
                last_backup_error: None,
                volume: Some(NameRef {
                    short_id: String::new(),
                    name: volume.into(),
                }),
                repository: Some(NameRef {
                    short_id: repository.into(),
                    name: String::new(),
                }),
                notifications,
            });
            s.assignments.insert(
                id,
                destinations
                    .iter()
                    .map(|d| Assignment {
                        destination_id: *d,
                        notify_on_success: true,
                        notify_on_warning: true,
                        notify_on_failure: true,
                        ..Default::default()
                    })
                    .collect(),
            );
            (short, id)
        })
    }
}

fn name_taken<T>(
    list: &[T],
    name: &str,
    except: Option<i64>,
    get: impl Fn(&T) -> (&str, i64),
) -> bool {
    list.iter().any(|e| {
        let (n, id) = get(e);
        n == name && Some(id) != except
    })
}

fn origin_allowed(origins: &[String], url: &str) -> bool {
    let Some((scheme, rest)) = url.split_once("://") else {
        return false;
    };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    !scheme.is_empty()
        && !host.is_empty()
        && origins.iter().any(|o| *o == format!("{scheme}://{host}"))
}

fn retention_value(r: &Option<Retention>) -> Option<Value> {
    let r = (*r)?;
    let v = serde_json::to_value(r).ok()?;
    // politique vide → null : aucun oubli (piège de l'API)
    if v.as_object().is_none_or(|o| o.is_empty()) {
        None
    } else {
        Some(v)
    }
}

fn cron_ok(c: &str) -> bool {
    c.split_whitespace().count() == 5
}

#[async_trait]
impl ZerobytePort for FakeZerobyte {
    async fn repositories(&self) -> Result<Vec<Repository>, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("GET repositories".into());
        if let Some(e) = &s.fail {
            return Err(e.clone());
        }
        if !s.key_ok {
            return Err(api(401, "Invalid or missing API key"));
        }
        Ok(s.repositories.clone())
    }

    async fn create_repository(&self, r: CreateRepository) -> Result<Repository, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("POST repositories".into());
        let c = &r.config;
        if r.name.is_empty() || c.backend != "s3" {
            return Err(api(400, "Validation failed"));
        }
        for (k, v) in [
            ("endpoint", &c.endpoint),
            ("bucket", &c.bucket),
            ("accessKeyId", &c.access_key_id),
            ("secretAccessKey", &c.secret_access_key),
        ] {
            if v.is_empty() {
                return Err(api(400, &format!("Validation failed : config.{k}")));
            }
        }
        if name_taken(&s.repositories, &r.name, None, |e| (&e.name, 0)) {
            return Err(api(409, "Repository with this name already exists"));
        }
        if s.restic_in_bucket && !c.is_existing {
            return Err(api(500, &format!("Failed to initialize repository: {{\"message_type\":\"exit_error\",\"code\":1,\"message\":\"Fatal: Fatal: create key in repository at s3:{}/{} failed: repository master key and config already initialized\"}}", c.endpoint, c.bucket)));
        }
        if c.is_existing && !s.restic_password.is_empty() && c.custom_password != s.restic_password
        {
            return Err(api(
                500,
                "Failed to initialize repository: Fatal: wrong password or no key found",
            ));
        }
        s.secrets_received.push(r.clone());
        s.n += 1;
        let short = format!("r{:06}", s.n);
        let mut config = r.config.clone();
        config.access_key_id = SECRET_MASK.into();
        config.secret_access_key = SECRET_MASK.into();
        config.custom_password = String::new();
        let d = Repository {
            id: format!("uuid-{short}"),
            short_id: short,
            name: r.name.clone(),
            kind: "s3".into(),
            config,
            compression_mode: if r.compression_mode.is_empty() {
                "auto".into()
            } else {
                r.compression_mode.clone()
            },
        };
        s.repositories.push(d.clone());
        if s.fail_500_after_create {
            s.fail_500_after_create = false;
            return Err(api(500, "Failed to initialize repository: timeout"));
        }
        Ok(d)
    }

    async fn set_repository_compression(
        &self,
        short_id: &str,
        mode: &str,
    ) -> Result<(), BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push(format!("PATCH repositories/{short_id}"));
        match s.repositories.iter_mut().find(|d| d.short_id == short_id) {
            Some(d) => {
                d.compression_mode = mode.into();
                Ok(())
            }
            None => Err(api(404, "Repository not found")),
        }
    }

    async fn volumes(&self) -> Result<Vec<Volume>, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("GET volumes".into());
        Ok(s.volumes.clone())
    }

    async fn machines(&self) -> Result<Vec<Machine>, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("GET volumes/source-machines".into());
        if s.machines_disabled {
            return Err(api(503, "Remote agents are disabled on this instance."));
        }
        Ok(s.machines.clone())
    }

    async fn create_volume(&self, v: CreateVolume) -> Result<Volume, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("POST volumes".into());
        if v.name.is_empty() {
            return Err(api(400, "Validation failed"));
        }
        if name_taken(&s.volumes, &v.name, None, |e| (&e.name, e.id)) {
            return Err(api(409, "Volume already exists"));
        }
        s.n += 1;
        let id = s.n;
        s.n += 1;
        let mut vol = Volume {
            id,
            short_id: format!("v{:06}", s.n),
            name: v.name.clone(),
            source_kind: v.source_kind.clone(),
            ..Default::default()
        };
        match v.source_kind.as_str() {
            "managed" => {
                let c = v.config.clone().unwrap_or_default();
                if c.backend != "directory" || c.path.is_empty() {
                    return Err(api(400, "Validation failed : config"));
                }
                if !v.agent_id.is_empty()
                    || !v.trusted_root_id.is_empty()
                    || !v.relative_path.is_empty()
                {
                    return Err(api(400, "Validation failed : champ inconnu"));
                }
                vol.config = c;
            }
            "filesystem" => {
                if v.config.is_some() {
                    return Err(api(400, "Validation failed : champ inconnu config"));
                }
                let rel = &v.relative_path;
                let msg = if rel.contains('\0') {
                    "Trusted source path contains a null byte"
                } else if rel.contains('\\') {
                    "Trusted source path contains an invalid separator"
                } else if rel.starts_with('/') {
                    "Trusted source path must be relative"
                } else if rel.split('/').any(|x| x == "..") {
                    "Trusted source path cannot traverse outside its root"
                } else {
                    ""
                };
                if !msg.is_empty() {
                    return Err(api(400, &format!("{{\"error\":[{{\"code\":\"custom\",\"message\":\"{msg}\",\"path\":[\"relativePath\"]}}]}}")));
                }
                let rel = rel
                    .split('/')
                    .filter(|x| !x.is_empty() && *x != ".")
                    .collect::<Vec<_>>()
                    .join("/");
                let Some(m) = s.machines.iter().find(|m| m.id == v.agent_id).cloned() else {
                    return Err(api(400, "Unknown agent or trusted root"));
                };
                if v.trusted_root_id.is_empty() {
                    return Err(api(400, "Unknown agent or trusted root"));
                }
                // location = libellé de la racine (sinon son id), path = location[/relativePath]
                let location = m
                    .trusted_roots
                    .iter()
                    .find(|r| r.id == v.trusted_root_id)
                    .map(|r| {
                        if r.label.is_empty() {
                            r.id.clone()
                        } else {
                            r.label.clone()
                        }
                    })
                    .unwrap_or_else(|| v.trusted_root_id.clone());
                let path = if rel.is_empty() {
                    location.clone()
                } else {
                    format!("{location}/{rel}")
                };
                vol.source_location = Some(VolumeLocation {
                    machine: m.name,
                    location,
                    path,
                });
            }
            _ => return Err(api(400, "Validation failed : sourceKind")),
        }
        s.volumes.push(vol.clone());
        Ok(vol)
    }

    async fn delete_volume(&self, short_id: &str) -> Result<(), BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push(format!("DELETE volumes/{short_id}"));
        let Some(i) = s.volumes.iter().position(|v| v.short_id == short_id) else {
            return Err(api(404, "Volume not found"));
        };
        let id = s.volumes[i].id;
        if s.schedules.iter().any(|p| p.volume_id == id) {
            return Err(api(409, "Volume is used by a backup schedule"));
        }
        s.volumes.remove(i);
        Ok(())
    }

    async fn destinations(&self) -> Result<Vec<Destination>, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("GET notifications/destinations".into());
        Ok(s.destinations.clone())
    }

    async fn create_destination(
        &self,
        name: &str,
        c: DestinationConfig,
    ) -> Result<Destination, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("POST notifications/destinations".into());
        check_destination(&s.origins, name, &c, false)?;
        if name_taken(&s.destinations, name, None, |e| (&e.name, e.id)) {
            return Err(api(
                409,
                "Notification destination with this name already exists",
            ));
        }
        s.n += 1;
        let d = Destination {
            id: s.n,
            name: name.into(),
            enabled: true,
            kind: "generic".into(),
            config: c,
        };
        s.destinations.push(d.clone());
        Ok(d)
    }

    async fn update_destination(
        &self,
        id: i64,
        name: &str,
        c: DestinationConfig,
    ) -> Result<Destination, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls
            .push(format!("PATCH notifications/destinations/{id}"));
        check_destination(&s.origins, name, &c, true)?;
        if !name.is_empty() && name_taken(&s.destinations, name, Some(id), |e| (&e.name, e.id)) {
            return Err(api(
                409,
                "Notification destination with this name already exists",
            ));
        }
        let Some(d) = s.destinations.iter_mut().find(|d| d.id == id) else {
            return Err(api(404, "Notification destination not found"));
        };
        if !name.is_empty() {
            d.name = name.into();
        }
        d.config = c;
        d.enabled = true;
        Ok(d.clone())
    }

    async fn delete_destination(&self, id: i64) -> Result<(), BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls
            .push(format!("DELETE notifications/destinations/{id}"));
        let Some(i) = s.destinations.iter().position(|d| d.id == id) else {
            return Err(api(404, "Notification destination not found"));
        };
        s.destinations.remove(i);
        for a in s.assignments.values_mut() {
            a.retain(|x| x.destination_id != id);
        }
        Ok(())
    }

    async fn schedules(&self) -> Result<Vec<Schedule>, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("GET backups".into());
        let out = s
            .schedules
            .iter()
            .map(|p| {
                let mut q = p.clone();
                q.notifications = s
                    .assignments
                    .get(&p.id)
                    .into_iter()
                    .flatten()
                    .filter_map(|a| s.destinations.iter().find(|d| d.id == a.destination_id))
                    .map(|d| Attached {
                        destination_id: d.id,
                        name: d.name.clone(),
                    })
                    .collect();
                q
            })
            .collect();
        Ok(out)
    }

    async fn create_schedule(&self, b: ScheduleBody) -> Result<Schedule, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push("POST backups".into());
        if b.name.is_empty()
            || b.name.len() > 128
            || !cron_ok(&b.cron_expression)
            || b.repository_id.is_empty()
            || b.volume_id.is_none()
        {
            return Err(api(400, "Validation failed"));
        }
        let vid = b.volume_id.clone().unwrap_or_default();
        let (Some(vol), Some(rep)) = (
            s.volumes
                .iter()
                .find(|v| v.short_id == vid || v.id.to_string() == vid)
                .cloned(),
            s.repositories
                .iter()
                .find(|d| d.short_id == b.repository_id)
                .cloned(),
        ) else {
            return Err(api(404, "Volume or repository not found"));
        };
        if name_taken(&s.schedules, &b.name, None, |e| (&e.name, e.id)) {
            return Err(api(409, "Backup schedule with this name already exists"));
        }
        s.n += 1;
        let id = s.n;
        s.n += 1;
        let p = Schedule {
            id,
            short_id: format!("b{:06}", s.n),
            name: b.name.clone(),
            volume_id: vol.id,
            repository_id: b.repository_id.clone(),
            enabled: b.enabled,
            cron_expression: b.cron_expression.clone(),
            retention_policy: retention_value(&b.retention_policy),
            exclude_patterns: b.exclude_patterns.clone(),
            include_paths: b.include_paths.clone(),
            max_retries: 2,
            retry_delay: 15,
            last_backup_at: None,
            last_backup_status: None,
            last_backup_error: None,
            volume: Some(NameRef {
                short_id: vol.short_id,
                name: vol.name,
            }),
            repository: Some(NameRef {
                short_id: rep.short_id,
                name: rep.name,
            }),
            notifications: vec![],
        };
        s.schedules.push(p.clone());
        Ok(p)
    }

    async fn update_schedule(
        &self,
        short_id: &str,
        b: ScheduleBody,
    ) -> Result<Schedule, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push(format!("PATCH backups/{short_id}"));
        let Some(idx) = s.schedules.iter().position(|p| p.short_id == short_id) else {
            return Err(api(404, "Backup schedule not found"));
        };
        if !cron_ok(&b.cron_expression) || b.repository_id.is_empty() {
            return Err(api(
                400,
                "Validation failed : repositoryId et cronExpression sont obligatoires",
            ));
        }
        let id = s.schedules[idx].id;
        if !b.name.is_empty() && name_taken(&s.schedules, &b.name, Some(id), |e| (&e.name, e.id)) {
            return Err(api(409, "Backup schedule with this name already exists"));
        }
        let p = &mut s.schedules[idx];
        if !b.name.is_empty() {
            p.name = b.name.clone();
        }
        p.cron_expression = b.cron_expression.clone();
        p.repository_id = b.repository_id.clone();
        p.retention_policy = retention_value(&b.retention_policy);
        p.exclude_patterns = b.exclude_patterns.clone();
        p.include_paths = b.include_paths.clone();
        p.enabled = b.enabled;
        Ok(p.clone())
    }

    async fn delete_schedule(&self, short_id: &str) -> Result<(), BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push(format!("DELETE backups/{short_id}"));
        let Some(i) = s.schedules.iter().position(|p| p.short_id == short_id) else {
            return Err(api(404, "Backup schedule not found"));
        };
        let id = s.schedules.remove(i).id;
        s.assignments.remove(&id);
        Ok(())
    }

    async fn enable_schedule(&self, short_id: &str, enabled: bool) -> Result<(), BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push(format!("PATCH backups/{short_id}/enabled"));
        match s.schedules.iter_mut().find(|p| p.short_id == short_id) {
            Some(p) => {
                p.enabled = enabled;
                Ok(())
            }
            None => Err(api(404, "Backup schedule not found")),
        }
    }

    async fn rename_schedule(&self, p: &Schedule, name: &str) -> Result<(), BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls.push(format!("PATCH backups/{}", p.short_id));
        let Some(idx) = s.schedules.iter().position(|q| q.short_id == p.short_id) else {
            return Err(api(404, "Backup schedule not found"));
        };
        if name_taken(&s.schedules, name, Some(p.id), |e| (&e.name, e.id)) {
            return Err(api(409, "Backup schedule with this name already exists"));
        }
        let q = &mut s.schedules[idx];
        q.name = name.into();
        q.enabled = p.enabled;
        q.cron_expression = p.cron_expression.clone();
        q.repository_id = p.repository_id.clone();
        q.max_retries = p.max_retries;
        q.retry_delay = p.retry_delay.max(1);
        if let Some(r) = &p.retention_policy {
            q.retention_policy = Some(r.clone());
        }
        Ok(())
    }

    async fn assignments(&self, short_id: &str) -> Result<Vec<Assignment>, BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls
            .push(format!("GET backups/{short_id}/notifications"));
        let Some(p) = s.schedules.iter().find(|p| p.short_id == short_id) else {
            return Err(api(404, "Backup schedule not found"));
        };
        Ok(s.assignments.get(&p.id).cloned().unwrap_or_default())
    }

    async fn set_assignments(&self, short_id: &str, a: Vec<Assignment>) -> Result<(), BackupError> {
        let mut s = self.st.lock().unwrap();
        s.calls
            .push(format!("PUT backups/{short_id}/notifications"));
        let Some(id) = s
            .schedules
            .iter()
            .find(|p| p.short_id == short_id)
            .map(|p| p.id)
        else {
            return Err(api(404, "Backup schedule not found"));
        };
        if a.iter()
            .any(|x| !s.destinations.iter().any(|d| d.id == x.destination_id))
        {
            return Err(api(404, "Notification destination not found"));
        }
        s.assignments.insert(id, a);
        Ok(())
    }
}

fn check_destination(
    origins: &[String],
    name: &str,
    c: &DestinationConfig,
    partial: bool,
) -> Result<(), BackupError> {
    if !partial && name.is_empty() {
        return Err(api(400, "Validation failed"));
    }
    if c.kind != "generic" || (c.method != "GET" && c.method != "POST") {
        return Err(api(400, "Validation failed : config"));
    }
    if !origin_allowed(origins, &c.url) {
        return Err(api(
            400,
            "Webhook origin is not allowed (WEBHOOK_ALLOWED_ORIGINS)",
        ));
    }
    Ok(())
}
