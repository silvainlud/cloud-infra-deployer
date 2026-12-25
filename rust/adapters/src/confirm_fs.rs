//! Lecture seule des fichiers du dépôt cloud-infra qui peuvent porter des éléments « à confirmer ». N'écrit jamais.

use async_trait::async_trait;
use deployer_application::confirmations::{ConfigSource, SourceFile};
use deployer_application::AppError;
use deployer_domain::confirmations::FLOWS_FILE;
use std::path::{Path, PathBuf};

const MAX_DEPTH: usize = 6;
/// Fichiers d'une stack qui portent des mentions.
const STACK_FILES: [&str; 4] = ["README.md", "endpoint.md", "compose.yaml", "compose.yml"];

pub struct FsConfigSource {
    root: PathBuf,
}

impl FsConfigSource {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<_> = rd.filter_map(Result::ok).collect();
    entries.sort_by_key(|e| e.file_name());
    for e in entries {
        let p = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if p.is_dir() {
            if depth < MAX_DEPTH && !name.starts_with('.') && name != "node_modules" {
                walk(&p, depth + 1, out);
            }
        } else if STACK_FILES.contains(&name.as_str()) {
            out.push(p);
        }
    }
}

#[async_trait]
impl ConfigSource for FsConfigSource {
    async fn files(&self) -> Result<Vec<SourceFile>, AppError> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut paths = vec![root.join(FLOWS_FILE)];
            // Notes du dépôt à la racine (BACKUPS.md, MIGRATION.md…) ; le README explique la convention « à confirmer », il n'en porte pas.
            if let Ok(rd) = std::fs::read_dir(&root) {
                let mut md: Vec<_> = rd
                    .filter_map(Result::ok)
                    .map(|e| e.path())
                    .filter(|p| {
                        p.is_file()
                            && p.extension().is_some_and(|x| x == "md")
                            && p.file_name().is_some_and(|n| n != "README.md")
                    })
                    .collect();
                md.sort();
                paths.extend(md);
            }
            walk(&root.join("src"), 0, &mut paths);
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
    async fn reads_flows_root_notes_and_stack_files_but_not_the_readme() {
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
        assert_eq!(
            paths,
            [
                "diagrammes/reseau.yaml",
                "BACKUPS.md",
                "src/data2/immich/compose.yaml"
            ]
        );
    }

    #[tokio::test]
    async fn an_empty_directory_is_an_error() {
        let d = tempfile::tempdir().unwrap();
        assert!(FsConfigSource::new(d.path()).files().await.is_err());
    }
}
