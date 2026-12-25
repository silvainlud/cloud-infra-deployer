//! État des déploiements sur disque (`<DEPLOY_STATE_DIR>/etat.json`), écrit atomiquement en 0600.

use deployer_application::deploy::DeployStateStore;
use std::io::Write;
use std::path::PathBuf;

pub struct FsDeployStateStore {
    path: PathBuf,
}

impl FsDeployStateStore {
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        Self {
            path: dir.into().join("etat.json"),
        }
    }
}

impl DeployStateStore for FsDeployStateStore {
    fn load(&self) -> Result<Option<String>, String> {
        match std::fs::read_to_string(&self.path) {
            Ok(t) => Ok(Some(t)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("lecture de l'état : {e}")),
        }
    }

    /// Une erreur d'écriture n'interrompt pas le service : elle est seulement signalée.
    fn save(&self, json: &str) {
        let tmp = self.path.with_file_name(".etat.tmp");
        let write = || -> std::io::Result<()> {
            #[cfg(unix)]
            let mut f = {
                use std::os::unix::fs::OpenOptionsExt;
                std::fs::OpenOptions::new()
                    .write(true)
                    .create(true)
                    .truncate(true)
                    .mode(0o600)
                    .open(&tmp)?
            };
            #[cfg(not(unix))]
            let mut f = std::fs::File::create(&tmp)?;
            f.write_all(json.as_bytes())?;
            f.sync_all()?;
            std::fs::rename(&tmp, &self.path)
        };
        if let Err(e) = write() {
            tracing::warn!(error = %e, "état des déploiements : écriture impossible");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_is_an_empty_state_and_saves_round_trip() {
        let d = tempfile::tempdir().unwrap();
        let s = FsDeployStateStore::new(d.path());
        assert_eq!(s.load().unwrap(), None);
        s.save("{\"records\":{}}");
        assert_eq!(s.load().unwrap().as_deref(), Some("{\"records\":{}}"));
        assert!(!d.path().join(".etat.tmp").exists());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(d.path().join("etat.json"))
                .unwrap()
                .permissions()
                .mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn an_unreadable_path_is_an_error_not_an_empty_state() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("etat.json")).unwrap();
        assert!(FsDeployStateStore::new(d.path()).load().is_err());
    }
}
