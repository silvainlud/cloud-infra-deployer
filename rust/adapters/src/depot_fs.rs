//! Lecture du dépôt cloud-infra sur disque (port `Depot` du domaine). Les chemins sont relatifs à la racine du dépôt.

use deployer_domain::backups::depot::Depot;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct FsDepot {
    root: PathBuf,
}

impl FsDepot {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
    pub fn root(&self) -> &Path {
        &self.root
    }
    fn resolve(&self, rel: &str) -> PathBuf {
        rel.split('/')
            .filter(|s| !s.is_empty() && *s != "." && *s != "..")
            .fold(self.root.clone(), |p, s| p.join(s))
    }
}

impl Depot for FsDepot {
    fn read(&self, path: &str) -> Option<String> {
        std::fs::read_to_string(self.resolve(path)).ok()
    }
    fn is_dir(&self, path: &str) -> bool {
        self.resolve(path).is_dir()
    }
}
