//! Lecture des fichiers `keycloak.yaml` du clone cloud-infra : le fichier central (`src/project/deployer/config/keycloak.yaml`) et
//! celui de chaque stack (`src/<serveur>/<stack>/keycloak.yaml`). Lecture seule ; un fichier invalide est rapporté, jamais ignoré en silence.

use async_trait::async_trait;
use deployer_application::keycloak::{ConfigSource, KeycloakConfig, StackDeclaration};
use deployer_domain::keycloak::{CentralConfig, StackFile};
use std::path::{Path, PathBuf};

const CENTRAL: &str = "src/project/deployer/config/keycloak.yaml";
const MAX_OCTETS: u64 = 256 * 1024;

pub struct FsKeycloakConfig {
    root: PathBuf,
}

impl FsKeycloakConfig {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

/// Texte d'un fichier ordinaire (ni lien symbolique ni fichier trop gros).
fn lire(chemin: &Path) -> Result<Option<String>, String> {
    let md = match std::fs::symlink_metadata(chemin) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    if !md.is_file() {
        return Err("n'est pas un fichier ordinaire".into());
    }
    if md.len() > MAX_OCTETS {
        return Err(format!(
            "fichier trop gros ({} octets, maximum {MAX_OCTETS})",
            md.len()
        ));
    }
    std::fs::read_to_string(chemin)
        .map(Some)
        .map_err(|e| e.to_string())
}

fn charger(root: &Path) -> KeycloakConfig {
    let mut cfg = KeycloakConfig::default();
    match lire(&root.join(CENTRAL)) {
        Ok(Some(t)) => match CentralConfig::from_yaml(&t) {
            Ok(c) => cfg.central = Some(c),
            Err(e) => cfg.problemes.push(format!("{CENTRAL} : {e}")),
        },
        Ok(None) => cfg.problemes.push(format!("{CENTRAL} absent du dépôt lu")),
        Err(e) => cfg.problemes.push(format!("{CENTRAL} : {e}")),
    }
    let mut fichiers = vec![];
    let src = root.join("src");
    if let Ok(serveurs) = std::fs::read_dir(&src) {
        for serveur in serveurs.flatten() {
            let Ok(md) = std::fs::symlink_metadata(serveur.path()) else {
                continue;
            };
            if !md.is_dir() {
                continue;
            }
            let Ok(stacks) = std::fs::read_dir(serveur.path()) else {
                continue;
            };
            for stack in stacks.flatten() {
                let f = stack.path().join("keycloak.yaml");
                if std::fs::symlink_metadata(&f).is_ok() {
                    let rel = format!(
                        "src/{}/{}/keycloak.yaml",
                        serveur.file_name().to_string_lossy(),
                        stack.file_name().to_string_lossy()
                    );
                    fichiers.push((rel, f));
                }
            }
        }
    }
    fichiers.sort();
    for (rel, chemin) in fichiers {
        match lire(&chemin) {
            Ok(Some(t)) => match StackFile::from_yaml(&t) {
                Ok(contenu) => cfg.stacks.push(StackDeclaration {
                    fichier: rel,
                    contenu,
                }),
                Err(e) => cfg.problemes.push(format!("{rel} : {e}")),
            },
            Ok(None) => {}
            Err(e) => cfg.problemes.push(format!("{rel} : {e}")),
        }
    }
    cfg
}

#[async_trait]
impl ConfigSource for FsKeycloakConfig {
    async fn load(&self) -> KeycloakConfig {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || charger(&root))
            .await
            .unwrap_or_else(|e| KeycloakConfig {
                problemes: vec![format!("lecture des keycloak.yaml interrompue : {e}")],
                ..Default::default()
            })
    }
    async fn lire_fichier(&self, chemin: &str) -> Result<Option<String>, String> {
        if !relatif_sur(chemin) {
            return Err("chemin non admis".into());
        }
        let p = self.root.join(chemin);
        tokio::task::spawn_blocking(move || lire(&p))
            .await
            .map_err(|e| e.to_string())?
    }
}

/// Chemin relatif sûr : composants ordinaires, sans `..` ni chemin absolu.
fn relatif_sur(chemin: &str) -> bool {
    !chemin.is_empty()
        && !chemin.starts_with('/')
        && chemin
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ecrire(root: &Path, rel: &str, texte: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, texte).unwrap();
    }

    #[tokio::test]
    async fn lit_central_et_stacks_et_rapporte_les_fichiers_invalides() {
        let d = tempfile::tempdir().unwrap();
        ecrire(
            d.path(),
            CENTRAL,
            "version: 1\nbase_url: https://auth.silvain.eu\nrealms:\n  - nom: Silvain.Eu\n",
        );
        ecrire(
            d.path(),
            "src/data2/dozzle/keycloak.yaml",
            "version: 1\nclients:\n  - {id: d, realm: Silvain.Eu, client_id: d, profil: service}\n",
        );
        ecrire(
            d.path(),
            "src/data2/casse/keycloak.yaml",
            "version: 1\nclients: [truc]\n",
        );
        // plus profond : ignoré (ce n'est pas le fichier d'une stack)
        ecrire(d.path(), "src/data2/a/b/keycloak.yaml", "n'importe quoi");
        let cfg = FsKeycloakConfig::new(d.path()).load().await;
        assert!(cfg.central.is_some());
        assert_eq!(cfg.stacks.len(), 1);
        assert_eq!(cfg.stacks[0].fichier, "src/data2/dozzle/keycloak.yaml");
        assert_eq!(cfg.problemes.len(), 1);
        assert!(cfg.problemes[0].contains("src/data2/casse/keycloak.yaml"));
    }

    #[tokio::test]
    async fn depot_sans_fichier_central() {
        let d = tempfile::tempdir().unwrap();
        let cfg = FsKeycloakConfig::new(d.path()).load().await;
        assert!(cfg.central.is_none() && cfg.problemes[0].contains("absent"));
    }

    #[tokio::test]
    async fn lire_fichier_borne_au_depot() {
        let d = tempfile::tempdir().unwrap();
        ecrire(d.path(), "src/a/b/keycloak.yaml", "version: 1\n");
        let fs = FsKeycloakConfig::new(d.path());
        assert_eq!(
            fs.lire_fichier("src/a/b/keycloak.yaml")
                .await
                .unwrap()
                .as_deref(),
            Some("version: 1\n")
        );
        assert_eq!(
            fs.lire_fichier("src/a/c/keycloak.yaml").await.unwrap(),
            None
        );
        assert!(fs.lire_fichier("../x").await.is_err());
        assert!(fs.lire_fichier("/etc/passwd").await.is_err());
    }
}
