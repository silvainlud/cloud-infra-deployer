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

/// Étiquette de version de la première image du compose de la stack (`image: x/y:26.8.4` ou `:${V:-26.8.4}`).
pub fn version_image(root: &Path, stack: &str) -> Option<String> {
    for nom in ["compose.yaml", "compose.yml"] {
        let Ok(t) = lire_fichier(&root.join("src").join(stack).join(nom)) else {
            continue;
        };
        for l in t.lines() {
            let l = l.trim();
            let Some(img) = l.strip_prefix("image:") else {
                continue;
            };
            let img = img.trim().trim_matches(['"', '\'']);
            let img = match img.split_once(":-") {
                Some((_, d)) => d.trim_end_matches('}'),
                None => img,
            };
            if let Some(v) = deployer_domain::cluster::version_d_image(img).or_else(|| {
                // `${VAR:-26.8.4}` : la partie après `:-` est déjà isolée ci-dessus.
                img.chars()
                    .next()
                    .filter(char::is_ascii_digit)
                    .map(|_| img.to_string())
            }) {
                return Some(v);
            }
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
    async fn version_cible(&self, c: &Cluster) -> Option<String> {
        let premiere = c
            .ordre
            .redeployer
            .first()
            .and_then(|m| c.membres.get(m))
            .and_then(|m| m.ressources.iter().find(|r| !r.optionnelle))?;
        version_image(&self.root, &premiere.stack)
    }
}
