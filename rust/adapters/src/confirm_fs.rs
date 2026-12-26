//! Lecture seule du fichier du dépôt cloud-infra qui porte des éléments « à confirmer » (les flux de `diagrammes/reseau.yaml`). N'écrit jamais.

use async_trait::async_trait;
use deployer_application::confirmations::{ConfigSource, SourceFile};
use deployer_application::AppError;
use deployer_domain::confirmations::FLOWS_FILE;
use std::path::PathBuf;

pub struct FsConfigSource {
    root: PathBuf,
}

impl FsConfigSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

#[async_trait]
impl ConfigSource for FsConfigSource {
    async fn files(&self) -> Result<Vec<SourceFile>, AppError> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let paths = vec![root.join(FLOWS_FILE)];
            let mut out = vec![];
            for p in paths {
                let Ok(content) = std::fs::read_to_string(&p) else {
                    continue;
                };
                let rel = p
                    .strip_prefix(&root)
                    .unwrap_or(&p)
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().to_string())
                    .collect::<Vec<_>>()
                    .join("/");
                out.push(SourceFile { path: rel, content });
            }
            if out.is_empty() {
                return Err(AppError::Repo(format!(
                    "{} : aucun fichier lisible (CLOUD_INFRA_DIR ?)",
                    root.display()
                )));
            }
            Ok(out)
        })
        .await
        .map_err(|e| AppError::Repo(e.to_string()))?
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn reads_only_the_flows_file_not_notes_or_stack_files() {
        let d = tempfile::tempdir().unwrap();
        let w = |rel: &str, t: &str| {
            let p = d.path().join(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, t).unwrap();
        };
        w("diagrammes/reseau.yaml", "flux: []\n");
        w("BACKUPS.md", "x à confirmer\n");
        w("README.md", "convention « à confirmer »\n");
        w("src/data2/immich/compose.yaml", "services: {}\n");
        w("src/data2/immich/.cache/compose.yaml", "services: {}\n");
        w("src/data2/immich/autre.txt", "x");
        let files = FsConfigSource::new(d.path()).files().await.unwrap();
        let paths: Vec<_> = files.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(paths, ["diagrammes/reseau.yaml"]);
    }

    #[tokio::test]
    async fn an_empty_directory_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        assert!(FsConfigSource::new(d.path()).files().await.is_err());
    }
}
