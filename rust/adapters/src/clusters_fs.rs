//! Lecture des définitions de clusters du clone cloud-infra (`src/project/deployer/config/clusters/<nom>.yaml`) et résolution des
//! stacks en ressources Coolify par les `.coolify.yaml`. Lecture seule ; un fichier invalide est rapporté, jamais ignoré en silence.

use async_trait::async_trait;
use deployer_application::cluster::{ClustersLus, DepotClusters, Liaison};
use deployer_domain::cluster::Cluster;
use deployer_domain::stack::CoolifyLink;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

pub const DOSSIER: &str = "src/project/deployer/config/clusters";
const MAX_OCTETS: u64 = 128 * 1024;

pub struct FsClusters {
    root: PathBuf,
    /// Hôtes de sondes admis en plus du tailnet (`DEPLOYER_CLUSTER_SONDES_HOTES`, réglé dans Coolify).
    hotes: Vec<String>,
}

impl FsClusters {
    pub fn new(root: impl Into<PathBuf>, hotes: Vec<String>) -> Self {
        Self {
            root: root.into(),
            hotes,
        }
    }
}

fn lire_fichier(p: &Path) -> Result<String, String> {
    let md = std::fs::symlink_metadata(p).map_err(|e| e.to_string())?;
    if !md.is_file() {
        return Err("n'est pas un fichier ordinaire".into());
    }
    if md.len() > MAX_OCTETS {
        return Err(format!("fichier trop gros ({} octets)", md.len()));
    }
    std::fs::read_to_string(p).map_err(|e| e.to_string())
}

/// Charge toutes les définitions d'un dossier. Une définition invalide donne un problème (une ligne par défaut de la définition).
pub fn charger_dossier(dossier: &Path, hotes: &[String]) -> ClustersLus {
    let mut lus = ClustersLus::default();
    let Ok(entrees) = std::fs::read_dir(dossier) else {
        return lus;
    };
    let mut fichiers: Vec<PathBuf> = entrees
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
        .collect();
    fichiers.sort();
    for f in fichiers {
        let nom = f
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        match lire_fichier(&f)
            .map_err(|e| vec![e])
            .and_then(|t| Cluster::depuis_yaml(&nom, &t, hotes))
        {
            Ok(c) => {
                lus.clusters.insert(nom, c);
            }
            Err(p) => {
                for x in p {
                    lus.problemes.push(format!("{nom}.yaml : {x}"));
                }
            }
        }
    }
    lus
}

/// Liaison Coolify d'une stack (`serveur/stack[/sous-stack]`) : `.coolify.yaml` du dossier parent (clé = dernier segment) ou du dossier
/// lui-même (clé `.`).
pub fn liaison_de(root: &Path, stack: &str) -> Option<Liaison> {
    let candidats = [
        stack.rsplit_once('/').map(|(p, _)| p.to_string()),
        Some(stack.to_string()),
    ];
    for dir in candidats.into_iter().flatten() {
        let f = root.join("src").join(&dir).join(".coolify.yaml");
        let Ok(t) = lire_fichier(&f) else { continue };
        let Ok(l) = CoolifyLink::from_yaml(&t) else {
            continue;
        };
        if let Some(e) = l.entry_for(&dir, stack) {
            return Some(Liaison {
                equipe: e.coolify,
                uuid: e.uuid,
                kind: e.kind,
            });
        }
    }
    None
}

#[async_trait]
impl DepotClusters for FsClusters {
    async fn lire(&self) -> ClustersLus {
        charger_dossier(&self.root.join(DOSSIER), &self.hotes)
    }
    async fn liaisons(&self, c: &Cluster) -> BTreeMap<String, Liaison> {
        c.membres
            .values()
            .flat_map(|m| m.ressources.iter())
            .filter_map(|r| liaison_de(&self.root, &r.stack).map(|l| (r.stack.clone(), l)))
            .collect()
    }
}

/// Fichiers `.coolify.yaml` où `liaison_de` cherche la liaison d'une stack (message « sans liaison » : où elle devrait être, et sous quelle clé).
pub fn liaison_attendue(stack: &str) -> String {
    let cle = stack.rsplit('/').next().unwrap_or(stack);
    let parent = stack.rsplit_once('/').map(|(p, _)| p).unwrap_or(stack);
    format!("src/{parent}/.coolify.yaml (clé « {cle} ») ou src/{stack}/.coolify.yaml (clé « . »)")
}

#[cfg(test)]
mod tests_liaison {
    use super::*;

    #[test]
    fn les_stacks_keycloak_du_depot_reel_ont_une_liaison_quand_le_depot_est_present() {
        let racine = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cloud-infra");
        if !racine.join("src/project/keycloak/.coolify.yaml").exists() {
            return; // dépôt voisin absent : rien à vérifier ici
        }
        for s in [
            "project/keycloak/keycloak",
            "project/keycloak/database",
            "data2/keycloak/keycloak",
            "data2/keycloak/database",
        ] {
            let l =
                liaison_de(&racine, s).unwrap_or_else(|| panic!("{s} : {}", liaison_attendue(s)));
            assert!(!l.uuid.is_empty() && !l.equipe.is_empty(), "{s}");
        }
    }

    #[test]
    fn liaison_attendue_nomme_les_fichiers_et_la_cle() {
        let a = liaison_attendue("project/keycloak/keycloak");
        assert!(
            a.contains("src/project/keycloak/.coolify.yaml") && a.contains("« keycloak »"),
            "{a}"
        );
    }
}
