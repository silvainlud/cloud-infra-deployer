use async_trait::async_trait;
use deployer_application::{AppError, RunStore};
use deployer_domain::Run;
use std::path::PathBuf;
use std::sync::Mutex;

/// Un fichier JSON par run (`<dossier>/<id>.json`). Écriture atomique (fichier temporaire puis renommage).
pub struct FsRunStore {
    dir: PathBuf,
}

impl FsRunStore {
    pub fn new(dir: impl Into<PathBuf>) -> Result<Self, AppError> {
        let dir = dir.into();
        std::fs::create_dir_all(&dir)
            .map_err(|e| AppError::Store(format!("{} : {e}", dir.display())))?;
        Ok(Self { dir })
    }

    /// Les ids viennent de l'URL : seuls `[A-Za-z0-9_-]` sont acceptés (pas de traversée de dossier).
    fn path(&self, id: &str) -> Option<PathBuf> {
        (!id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .then(|| self.dir.join(format!("{id}.json")))
    }
}

fn se(e: impl std::fmt::Display) -> AppError {
    AppError::Store(e.to_string())
}

#[async_trait]
impl RunStore for FsRunStore {
    async fn save(&self, run: &Run) -> Result<(), AppError> {
        let path = self
            .path(&run.id)
            .ok_or_else(|| AppError::Store("identifiant invalide".into()))?;
        let tmp = path.with_extension("tmp");
        tokio::fs::write(&tmp, serde_json::to_vec_pretty(run).map_err(se)?)
            .await
            .map_err(se)?;
        tokio::fs::rename(&tmp, &path).await.map_err(se)
    }

    async fn get(&self, id: &str) -> Result<Option<Run>, AppError> {
        let Some(path) = self.path(id) else {
            return Ok(None);
        };
        match tokio::fs::read(&path).await {
            Ok(b) => Ok(Some(serde_json::from_slice(&b).map_err(se)?)),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(se(e)),
        }
    }

    async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError> {
        let mut rd = tokio::fs::read_dir(&self.dir).await.map_err(se)?;
        let mut runs = vec![];
        while let Some(e) = rd.next_entry().await.map_err(se)? {
            if e.path().extension().is_some_and(|x| x == "json") {
                match tokio::fs::read(e.path())
                    .await
                    .map_err(se)
                    .and_then(|b| serde_json::from_slice::<Run>(&b).map_err(se))
                {
                    Ok(r) => runs.push(r),
                    Err(err) => {
                        tracing::warn!(file = %e.path().display(), error = %err, "run illisible ignoré")
                    }
                }
            }
        }
        runs.sort_by_key(|r| std::cmp::Reverse(r.started_at));
        runs.truncate(limit);
        Ok(runs)
    }
}

#[derive(Default)]
pub struct MemRunStore(Mutex<Vec<Run>>);

#[async_trait]
impl RunStore for MemRunStore {
    async fn save(&self, run: &Run) -> Result<(), AppError> {
        let mut v = self.0.lock().unwrap();
        v.retain(|r| r.id != run.id);
        v.push(run.clone());
        Ok(())
    }
    async fn get(&self, id: &str) -> Result<Option<Run>, AppError> {
        Ok(self.0.lock().unwrap().iter().find(|r| r.id == id).cloned())
    }
    async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError> {
        let mut v = self.0.lock().unwrap().clone();
        v.sort_by_key(|r| std::cmp::Reverse(r.started_at));
        v.truncate(limit);
        Ok(v)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deployer_domain::{RunStatus, Trigger};

    #[tokio::test]
    async fn roundtrip_and_path_traversal_refused() {
        let d = tempfile::tempdir().unwrap();
        let s = FsRunStore::new(d.path()).unwrap();
        let mut r = Run::new(
            "run-1".into(),
            "p",
            Trigger {
                kind: "manual".into(),
                actor: "a".into(),
            },
            chrono::Utc::now(),
        );
        r.status = RunStatus::Succeeded;
        s.save(&r).await.unwrap();
        assert_eq!(s.get("run-1").await.unwrap().unwrap(), r);
        assert_eq!(s.list(10).await.unwrap().len(), 1);
        assert!(s.get("../etc/passwd").await.unwrap().is_none());
        assert!(s
            .save(&Run {
                id: "../x".into(),
                ..r
            })
            .await
            .is_err());
    }
}
