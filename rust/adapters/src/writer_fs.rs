//! Pose la configuration dynamique de Traefik dans un dossier hôte : validation stricte, sauvegarde préalable, écriture atomique,
//! historique de X changements. Utilisé par le binaire `traefik-writer` (service Coolify éphémère).

use chrono::{DateTime, SecondsFormat, Utc};
use deployer_domain::traefik::{
    valid_name, validate, Batch, WriterResult, MANIFEST_NAME, TEMP_EXTENSION,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

pub struct FsWriter {
    /// Dossier surveillé par Traefik.
    pub target: PathBuf,
    /// Dossier des sauvegardes, HORS de `target`.
    pub history: PathBuf,
    /// Entrées conservées (1 à 50).
    pub history_max: usize,
    pub now: Box<dyn Fn() -> DateTime<Utc> + Send + Sync>,
}

#[derive(Serialize, Deserialize, Default)]
struct Manifest {
    #[serde(rename = "fichiers", default)]
    files: BTreeMap<String, String>,
}

#[derive(Serialize, Deserialize)]
struct Meta {
    commit: String,
    date: String,
    operation: String,
    #[serde(rename = "premiere")]
    first: bool,
    /// Manifeste avant le changement (vide à la première synchronisation).
    #[serde(rename = "gere", default)]
    managed: BTreeMap<String, String>,
}

fn re_entry() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^\d{8}T\d{6}Z-[a-z0-9_.-]{1,40}$").unwrap())
}

fn sha(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

fn io(what: &str, e: std::io::Error) -> String {
    format!("{what} : {e}")
}

fn list_files(dir: &Path) -> Result<BTreeMap<String, Vec<u8>>, std::io::Error> {
    let mut out = BTreeMap::new();
    for e in fs::read_dir(dir)? {
        let e = e?;
        let name = e.file_name().to_string_lossy().to_string();
        if !e.file_type()?.is_file() || name == MANIFEST_NAME || name.ends_with(TEMP_EXTENSION) {
            continue;
        }
        out.insert(name, fs::read(e.path())?);
    }
    Ok(out)
}

fn read_manifest(dir: &Path) -> Result<Option<Manifest>, String> {
    match fs::read(dir.join(MANIFEST_NAME)) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| format!("manifeste illisible : {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

fn write_atomic(dir: &Path, name: &str, content: &[u8]) -> Result<(), String> {
    let suffix: String = (0..6)
        .map(|_| format!("{:02x}", rand::random::<u8>()))
        .collect();
    let tmp = dir.join(format!(".{name}.{suffix}{TEMP_EXTENSION}"));
    let res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        f.write_all(content)?;
        f.sync_all()?;
        drop(f);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))?;
        }
        fs::rename(&tmp, dir.join(name))?;
        fs::File::open(dir)?.sync_all()
    })();
    res.map_err(|e| {
        let _ = fs::remove_file(&tmp);
        e.to_string()
    })
}

fn clean_temporaries(dir: &Path) {
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let n = e.file_name().to_string_lossy().to_string();
            if n.ends_with(TEMP_EXTENSION) && n.starts_with('.') {
                let _ = fs::remove_file(e.path());
            }
        }
    }
}

fn commit_suffix(commit: &str) -> String {
    let s: String = commit
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '-' | '.' | '_'))
        .take(12)
        .collect();
    if s.is_empty() {
        "inconnu".into()
    } else {
        s
    }
}

fn batch_fingerprint(files: &BTreeMap<String, Vec<u8>>) -> String {
    let mut h = Sha256::new();
    for (n, c) in files {
        h.update(format!("{n}\0{}\n", sha(c)).as_bytes());
    }
    h.finalize().iter().map(|x| format!("{x:02x}")).collect()
}

impl FsWriter {
    pub fn new(
        target: impl Into<PathBuf>,
        history: impl Into<PathBuf>,
        history_max: usize,
    ) -> Self {
        Self {
            target: target.into(),
            history: history.into(),
            history_max,
            now: Box::new(Utc::now),
        }
    }

    fn check(&self) -> Result<(), String> {
        if self.target.as_os_str().is_empty() || self.history.as_os_str().is_empty() {
            return Err("dossiers non configurés".into());
        }
        let abs = |p: &Path| std::path::absolute(p).map_err(|_| "chemins invalides".to_string());
        let (target, history) = (abs(&self.target)?, abs(&self.history)?);
        if history == target || history.starts_with(&target) {
            return Err("l'historique ne doit pas être dans le dossier surveillé".into());
        }
        if !(1..=50).contains(&self.history_max) {
            return Err(format!("historique : {} hors de 1..50", self.history_max));
        }
        Ok(())
    }

    /// Copie l'état courant dans l'historique avant toute modification. `first` : tout le dossier (fichiers manuels compris) ;
    /// sinon seulement les fichiers gérés.
    fn backup(
        &self,
        existing: &BTreeMap<String, Vec<u8>>,
        man: Option<&Manifest>,
        commit: &str,
        operation: &str,
    ) -> Result<String, String> {
        fs::create_dir_all(&self.history).map_err(|e| io("historique", e))?;
        let now = (self.now)();
        let id = format!("{}-{}", now.format("%Y%m%dT%H%M%SZ"), commit_suffix(commit));
        let tmp = self.history.join(format!(".{id}{TEMP_EXTENSION}"));
        let fin = self.history.join(&id);
        if fin.exists() {
            return Err(format!("entrée d'historique déjà existante : {id}"));
        }
        let res = (|| -> Result<(), String> {
            fs::create_dir_all(tmp.join("fichiers")).map_err(|e| e.to_string())?;
            let meta = Meta {
                commit: commit.into(),
                date: now.to_rfc3339_opts(SecondsFormat::Secs, true),
                operation: operation.into(),
                first: man.is_none(),
                managed: man.map(|m| m.files.clone()).unwrap_or_default(),
            };
            for (name, b) in existing {
                if man.is_some_and(|m| !m.files.contains_key(name)) {
                    continue;
                }
                fs::write(tmp.join("fichiers").join(name), b).map_err(|e| e.to_string())?;
            }
            fs::write(
                tmp.join("meta.json"),
                serde_json::to_vec_pretty(&meta).map_err(|e| e.to_string())?,
            )
            .map_err(|e| e.to_string())?;
            fs::rename(&tmp, &fin).map_err(|e| e.to_string())
        })();
        if let Err(e) = res {
            let _ = fs::remove_dir_all(&tmp);
            return Err(e);
        }
        Ok(id)
    }

    /// Identifiants de l'historique, du plus récent au plus ancien.
    pub fn list(&self) -> Result<Vec<String>, String> {
        let rd = match fs::read_dir(&self.history) {
            Ok(r) => r,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
            Err(e) => return Err(e.to_string()),
        };
        let mut ids: Vec<String> = rd
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
            .map(|e| e.file_name().to_string_lossy().to_string())
            .filter(|n| re_entry().is_match(n))
            .collect();
        ids.sort_by(|a, b| b.cmp(a));
        Ok(ids)
    }

    fn rotate(&self) -> Result<(), String> {
        for id in self.list()?.iter().skip(self.history_max) {
            fs::remove_dir_all(self.history.join(id)).map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// Sauvegarde puis écrit le lot, supprime les fichiers gérés disparus, met à jour le manifeste.
    pub fn apply(&self, batch: &Batch) -> (WriterResult, Result<(), String>) {
        let mut res = WriterResult::default();
        let r = self.apply_inner(batch, &mut res);
        (res, r)
    }

    fn apply_inner(&self, l: &Batch, res: &mut WriterResult) -> Result<(), String> {
        self.check()?;
        fs::create_dir_all(&self.target).map_err(|e| e.to_string())?;
        clean_temporaries(&self.target);
        let existing = list_files(&self.target).map_err(|e| e.to_string())?;
        let names: BTreeSet<String> = existing.keys().cloned().collect();
        validate(l, &names)?;
        let man = read_manifest(&self.target)?;
        if let Some(m) = &man {
            for name in l.files.keys() {
                if existing.contains_key(name) && !m.files.contains_key(name) {
                    return Err(format!(
                        "{name} existe déjà et n'est pas géré (fichier manuel) : refusé"
                    ));
                }
            }
        }
        res.first = man.is_none();
        res.sha256 = batch_fingerprint(&l.files);
        res.backup = self
            .backup(&existing, man.as_ref(), &l.commit, "appliquer")
            .map_err(|e| format!("sauvegarde impossible, rien n'a été écrit : {e}"))?;
        // Certificats d'abord : une configuration qui les référence ne doit jamais précéder leur présence.
        let mut order: Vec<&String> = l.files.keys().collect();
        order.sort_by(|a, b| (!a.ends_with(".crt"), a).cmp(&(!b.ends_with(".crt"), b)));
        let mut next = Manifest::default();
        for name in order {
            let b = &l.files[name];
            next.files.insert(name.clone(), sha(b));
            if existing
                .get(name)
                .is_some_and(|cur| sha(cur) == next.files[name])
            {
                res.unchanged.push(name.clone());
                continue;
            }
            write_atomic(&self.target, name, b).map_err(|e| format!("écriture de {name} : {e}"))?;
            res.written.push(name.clone());
        }
        if let Some(m) = &man {
            for name in m.files.keys().filter(|n| !l.files.contains_key(*n)) {
                match fs::remove_file(self.target.join(name)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(format!("suppression de {name} : {e}")),
                }
                res.deleted.push(name.clone());
            }
        }
        let mb = serde_json::to_vec_pretty(&next).map_err(|e| e.to_string())?;
        write_atomic(&self.target, MANIFEST_NAME, &mb).map_err(|e| format!("manifeste : {e}"))?;
        self.rotate()
            .map_err(|e| format!("rotation de l'historique : {e}"))?;
        res.ok = true;
        Ok(())
    }

    /// Remet le dossier dans l'état d'une entrée d'historique (l'état actuel est lui-même sauvegardé d'abord).
    pub fn restore(&self, id: &str) -> (WriterResult, Result<(), String>) {
        let mut res = WriterResult::default();
        let r = self.restore_inner(id, &mut res);
        (res, r)
    }

    fn restore_inner(&self, id: &str, res: &mut WriterResult) -> Result<(), String> {
        self.check()?;
        if !re_entry().is_match(id) {
            return Err(format!("identifiant d'historique invalide : {id:?}"));
        }
        let base = self.history.join(id);
        let mb =
            fs::read(base.join("meta.json")).map_err(|e| format!("entrée introuvable : {e}"))?;
        let meta: Meta = serde_json::from_slice(&mb).map_err(|e| e.to_string())?;
        let files = match list_files(&base.join("fichiers")) {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => BTreeMap::new(),
            Err(e) => return Err(e.to_string()),
        };
        for (name, b) in &files {
            if !valid_name(name) {
                return Err(format!("entrée corrompue : {name:?}"));
            }
            if meta
                .managed
                .get(name)
                .is_some_and(|h| !h.is_empty() && *h != sha(b))
            {
                return Err(format!("entrée corrompue : empreinte de {name}"));
            }
        }
        clean_temporaries(&self.target);
        let existing = list_files(&self.target).map_err(|e| e.to_string())?;
        let man = read_manifest(&self.target)?;
        res.backup = self
            .backup(
                &existing,
                man.as_ref(),
                &format!("restauration-{id}"),
                "restaurer",
            )
            .map_err(|e| format!("sauvegarde impossible, rien n'a été restauré : {e}"))?;
        for (name, b) in &files {
            if existing.get(name).is_some_and(|cur| sha(cur) == sha(b)) {
                res.unchanged.push(name.clone());
                continue;
            }
            write_atomic(&self.target, name, b)?;
            res.written.push(name.clone());
        }
        if let Some(m) = &man {
            for name in m.files.keys().filter(|n| !files.contains_key(*n)) {
                match fs::remove_file(self.target.join(name)) {
                    Ok(()) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => return Err(e.to_string()),
                }
                res.deleted.push(name.clone());
            }
        }
        if meta.managed.is_empty() {
            // retour à l'état « jamais synchronisé »
            match fs::remove_file(self.target.join(MANIFEST_NAME)) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(e.to_string()),
            }
        } else {
            write_atomic(
                &self.target,
                MANIFEST_NAME,
                &serde_json::to_vec_pretty(&Manifest {
                    files: meta.managed.clone(),
                })
                .map_err(|e| e.to_string())?,
            )?;
        }
        self.rotate()?;
        res.ok = true;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::sync::Arc;

    fn writer() -> (FsWriter, tempfile::TempDir) {
        let root = tempfile::tempdir().unwrap();
        let target = root.path().join("dynamic");
        fs::create_dir_all(&target).unwrap();
        let n = Arc::new(AtomicU32::new(0));
        let mut w = FsWriter::new(target, root.path().join("dynamic-historique"), 3);
        w.now = Box::new(move || {
            Utc.with_ymd_and_hms(2026, 12, 22, 10, 0, n.fetch_add(1, Ordering::SeqCst) + 1)
                .unwrap()
        });
        (w, root)
    }

    fn read(p: impl AsRef<Path>) -> String {
        fs::read_to_string(p).unwrap()
    }

    #[test]
    fn first_sync_backs_up_everything_and_adopts_same_named_files() {
        let (w, _r) = writer();
        fs::write(w.target.join("manuel.yaml"), "http: {}\n").unwrap();
        fs::write(w.target.join("a.yml"), "http: {a: 1}\n").unwrap();
        let (res, e) = w.apply(&Batch::new("abc123", &[("a.yml", "http: {a: 2}\n")]));
        e.unwrap();
        assert!(
            res.first && !res.backup.is_empty() && res.written.len() == 1,
            "{res:?}"
        );
        assert_eq!(read(w.target.join("a.yml")), "http: {a: 2}\n");
        assert_eq!(
            read(w.target.join("manuel.yaml")),
            "http: {}\n",
            "fichier manuel touché"
        );
        let saved = w.history.join(&res.backup).join("fichiers");
        assert_eq!(read(saved.join("manuel.yaml")), "http: {}\n");
        assert_eq!(read(saved.join("a.yml")), "http: {a: 1}\n");
    }

    #[test]
    fn a_manual_file_with_a_repository_name_is_refused_after_the_first_sync() {
        let (w, _r) = writer();
        w.apply(&Batch::new("c1", &[("a.yml", "http: {}\n")]))
            .1
            .unwrap();
        fs::write(w.target.join("b.yml"), "http: {manuel: 1}\n").unwrap();
        let e = w
            .apply(&Batch::new(
                "c2",
                &[("a.yml", "http: {}\n"), ("b.yml", "http: {depot: 1}\n")],
            ))
            .1
            .unwrap_err();
        assert!(e.contains("n'est pas géré"), "{e}");
        assert_eq!(read(w.target.join("b.yml")), "http: {manuel: 1}\n");
    }

    #[test]
    fn only_managed_files_are_deleted_and_unchanged_ones_are_not_rewritten() {
        let (w, _r) = writer();
        w.apply(&Batch::new(
            "c1",
            &[("a.yml", "http: {}\n"), ("b.yml", "http: {b: 1}\n")],
        ))
        .1
        .unwrap();
        fs::write(w.target.join("manuel.yaml"), "http: {}\n").unwrap();
        let (res, e) = w.apply(&Batch::new("c2", &[("a.yml", "http: {}\n")]));
        e.unwrap();
        assert_eq!(
            (res.deleted.clone(), res.unchanged.len(), res.written.len()),
            (vec!["b.yml".to_string()], 1, 0),
            "{res:?}"
        );
        assert!(!w.target.join("b.yml").exists());
        assert!(w.target.join("manuel.yaml").exists());
    }

    #[test]
    fn history_rotates_and_is_listed_newest_first() {
        let (w, _r) = writer();
        for i in 0..6 {
            w.apply(&Batch::new(
                &format!("c{}", (b'a' + i) as char),
                &[("a.yml", &format!("http: {{v: {i}}}\n"))],
            ))
            .1
            .unwrap();
        }
        let ids = w.list().unwrap();
        assert_eq!(ids.len(), 3, "{ids:?}");
        assert!(ids[0] > ids[1] && ids[1] > ids[2]);
    }

    #[test]
    fn the_history_cannot_live_inside_the_watched_folder() {
        let (mut w, _r) = writer();
        w.history = w.target.join("historique");
        assert!(w
            .apply(&Batch::new("c", &[("a.yml", "http: {}\n")]))
            .1
            .is_err());
        w.history = w.target.clone();
        assert!(w
            .apply(&Batch::new("c", &[("a.yml", "http: {}\n")]))
            .1
            .is_err());
    }

    #[test]
    fn restore_goes_back_one_step_then_to_the_never_synced_state() {
        let (w, _r) = writer();
        fs::write(w.target.join("ancien.yaml"), "http: {ancien: 1}\n").unwrap();
        let (r1, _) = w.apply(&Batch::new("c1", &[("a.yml", "http: {v: 1}\n")]));
        w.apply(&Batch::new(
            "c2",
            &[("a.yml", "http: {v: 2}\n"), ("b.yml", "http: {b: 1}\n")],
        ))
        .1
        .unwrap();
        let before_c2 = w.list().unwrap()[0].clone();
        let (res, e) = w.restore(&before_c2);
        e.unwrap();
        assert!(res.ok);
        assert_eq!(read(w.target.join("a.yml")), "http: {v: 1}\n");
        assert!(!w.target.join("b.yml").exists());
        w.restore(&r1.backup).1.unwrap();
        assert_eq!(read(w.target.join("ancien.yaml")), "http: {ancien: 1}\n");
        assert!(!w.target.join("a.yml").exists());
        assert!(
            !w.target.join(MANIFEST_NAME).exists(),
            "état jamais synchronisé"
        );
        assert!(w.restore("../../etc").1.is_err());
    }

    #[test]
    fn leftover_temporaries_are_removed_and_a_failed_validation_touches_nothing() {
        let (w, _r) = writer();
        fs::write(w.target.join(".x.yml.abc.tmp"), "reste").unwrap();
        w.apply(&Batch::new("c", &[("a.yml", "http: {}\n")]))
            .1
            .unwrap();
        assert!(fs::read_dir(&w.target)
            .unwrap()
            .flatten()
            .all(|e| !e.file_name().to_string_lossy().ends_with(".tmp")));
        let (w2, _r2) = writer();
        assert!(w2.apply(&Batch::new("c", &[("a.yml", "a: [b")])).1.is_err());
        assert!(
            w2.list().unwrap().is_empty(),
            "sauvegarde créée malgré l'échec"
        );
        assert_eq!(fs::read_dir(&w2.target).unwrap().count(), 0);
    }

    #[test]
    fn a_corrupted_history_entry_is_refused() {
        let (w, _r) = writer();
        w.apply(&Batch::new("c1", &[("a.yml", "http: {v: 1}\n")]))
            .1
            .unwrap();
        w.apply(&Batch::new("c2", &[("a.yml", "http: {v: 2}\n")]))
            .1
            .unwrap();
        let id = w.list().unwrap()[0].clone();
        fs::write(
            w.history.join(&id).join("fichiers/a.yml"),
            "http: {pirate: 1}\n",
        )
        .unwrap();
        assert!(w.restore(&id).1.unwrap_err().contains("empreinte"));
    }
}
