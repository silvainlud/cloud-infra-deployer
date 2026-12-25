//! Lecture seule du dépôt cloud-infra (fichiers compose, `.coolify.yaml`, `endpoint.md`…) : un port minimal, les chemins sont relatifs à
//! la racine du dépôt, séparés par `/`. L'implémentation disque est dans les adaptateurs ; `MemDepot` sert aux tests.

use std::collections::BTreeMap;

pub trait Depot: Send + Sync {
    /// Contenu d'un fichier texte, `None` s'il est absent ou illisible.
    fn read(&self, path: &str) -> Option<String>;
    fn is_dir(&self, path: &str) -> bool;
}

/// Dépôt en mémoire (chemin → contenu).
#[derive(Debug, Clone, Default)]
pub struct MemDepot(pub BTreeMap<String, String>);

impl MemDepot {
    pub fn with(mut self, path: &str, content: &str) -> Self {
        self.0.insert(path.into(), content.into());
        self
    }
}

impl Depot for MemDepot {
    fn read(&self, path: &str) -> Option<String> {
        self.0.get(path).cloned()
    }
    fn is_dir(&self, path: &str) -> bool {
        let p = format!("{}/", path.trim_end_matches('/'));
        self.0.keys().any(|k| k.starts_with(&p))
    }
}

/// Assemble des segments de chemin (sans `..` ni doublon de `/`).
pub fn join(parts: &[&str]) -> String {
    let mut out: Vec<&str> = vec![];
    for p in parts {
        for s in p.split('/') {
            match s {
                "" | "." => {}
                ".." => {
                    out.pop();
                }
                s => out.push(s),
            }
        }
    }
    out.join("/")
}

/// Dossier parent (`""` pour la racine).
pub fn dir_of(path: &str) -> String {
    path.rsplit_once('/')
        .map_or(String::new(), |(d, _)| d.to_string())
}

/// `src` si présent, sinon la racine du dépôt.
pub fn stacks_root(d: &dyn Depot) -> String {
    if d.is_dir("src") {
        "src".into()
    } else {
        String::new()
    }
}

pub fn stack_dir(d: &dyn Depot, server: &str, stack: &str) -> String {
    join(&[&stacks_root(d), server, stack])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_are_joined_and_cleaned() {
        assert_eq!(join(&["src", "data2", "a/b/"]), "src/data2/a/b");
        assert_eq!(join(&["src/p/x", "./config/client/.."]), "src/p/x/config");
        assert_eq!(dir_of("src/a/compose.yaml"), "src/a");
        let d = MemDepot::default().with("src/data2/x/compose.yaml", "a");
        assert!(d.is_dir("src") && d.is_dir("src/data2") && !d.is_dir("src/data3"));
        assert_eq!(stack_dir(&d, "data2", "x"), "src/data2/x");
        assert_eq!(stack_dir(&MemDepot::default(), "data2", "x"), "data2/x");
    }
}
