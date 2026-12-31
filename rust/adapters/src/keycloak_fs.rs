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

/// Profondeur maximale (sous `src/`) d'un dossier de stack : `src/<serveur>/<a>/<b>/<c>/`.
const PROFONDEUR_MAX: usize = 4;

fn parcourir(
    dir: &Path,
    rel: &str,
    profondeur: usize,
    sortie: &mut Vec<(String, std::path::PathBuf)>,
) {
    let Ok(entrees) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entrees.flatten() {
        let nom = e.file_name().to_string_lossy().to_string();
        let Ok(md) = std::fs::symlink_metadata(e.path()) else {
            continue;
        };
        if md.is_dir() {
            // `config/` porte la configuration du deployer (fichier central, définitions de clusters, …) : jamais une stack.
            if profondeur < PROFONDEUR_MAX
                && !nom.starts_with('.')
                && !matches!(nom.as_str(), "node_modules" | "config")
            {
                parcourir(&e.path(), &format!("{rel}/{nom}"), profondeur + 1, sortie);
            }
        } else if nom == "keycloak.yaml" && profondeur >= 2 {
            sortie.push((format!("{rel}/{nom}"), e.path()));
        }
    }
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
    // Un keycloak.yaml par dossier de stack, à n'importe quelle profondeur utile (src/<serveur>/<stack>/ ou plus bas, ex.
    // src/data2/backups/zerobyte/). Le fichier central et les dossiers cachés sont ignorés ; les liens symboliques ne sont pas suivis.
    parcourir(&root.join("src"), "src", 0, &mut fichiers);
    fichiers.retain(|(rel, _)| rel != CENTRAL);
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
        // plus profond (stack dans un sous-dossier, ex. src/data2/backups/zerobyte) : lu aussi ; fichier illisible rapporté
        ecrire(
            d.path(),
            "src/data2/backups/zerobyte/keycloak.yaml",
            "version: 1\nclients:\n  - {id: z, realm: Silvain.Eu, client_id: z, mode: observe}\n",
        );
        ecrire(d.path(), "src/data2/a/b/keycloak.yaml", "n'importe quoi");
        // dossier caché et fichier central : jamais pris pour une stack
        ecrire(
            d.path(),
            "src/data2/.cache/x/keycloak.yaml",
            "n'importe quoi",
        );
        let cfg = FsKeycloakConfig::new(d.path()).load().await;
        assert!(cfg.central.is_some());
        let fichiers: Vec<&str> = cfg.stacks.iter().map(|s| s.fichier.as_str()).collect();
        assert_eq!(
            fichiers,
            [
                "src/data2/backups/zerobyte/keycloak.yaml",
                "src/data2/dozzle/keycloak.yaml"
            ]
        );
        assert_eq!(cfg.problemes.len(), 2, "{:?}", cfg.problemes);
        assert!(cfg
            .problemes
            .iter()
            .any(|p| p.contains("src/data2/casse/keycloak.yaml")));
        assert!(cfg
            .problemes
            .iter()
            .any(|p| p.contains("src/data2/a/b/keycloak.yaml")));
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

#[cfg(test)]
mod depot_reel {
    use super::*;

    /// Rapport par fichier sur une copie locale du vrai dépôt cloud-infra (ignoré s'il est absent) : tout fichier doit être chargé.
    #[tokio::test]
    async fn tous_les_keycloak_yaml_du_depot_reel_sont_charges() {
        let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cloud-infra");
        if !racine.join("src").is_dir() {
            return;
        }
        let cfg = FsKeycloakConfig::new(&racine).load().await;
        assert!(cfg.problemes.is_empty(), "{:?}", cfg.problemes);
        for s in &cfg.stacks {
            let dossier = s
                .fichier
                .strip_prefix("src/")
                .unwrap()
                .strip_suffix("/keycloak.yaml")
                .unwrap();
            let mut d = Path::new(dossier);
            let mut lien = None;
            while let Some(p) = d.parent() {
                if racine.join("src").join(p).join(".coolify.yaml").is_file() {
                    lien = Some(p.to_path_buf());
                    break;
                }
                d = p;
            }
            println!(
                "RAPPORT {} -> ressource {} (.coolify.yaml : {:?}) clients {}",
                s.fichier,
                dossier,
                lien,
                s.contenu.clients.len()
            );
        }
        // Aucun nombre en dur : chaque `keycloak.yaml` de stack présent dans le dépôt (hors `config/`, dossiers cachés, node_modules) doit
        // avoir été chargé, ni plus ni moins.
        let mut attendus = vec![];
        let mut pile = vec![racine.join("src")];
        while let Some(d) = pile.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                let nom = e.file_name().to_string_lossy().to_string();
                if p.is_dir() {
                    if !nom.starts_with('.') && !matches!(nom.as_str(), "node_modules" | "config") {
                        pile.push(p);
                    }
                } else if nom == "keycloak.yaml" {
                    attendus.push(
                        p.strip_prefix(&racine)
                            .unwrap()
                            .to_string_lossy()
                            .replace('\\', "/"),
                    );
                }
            }
        }
        attendus.sort();
        let mut charges: Vec<String> = cfg.stacks.iter().map(|s| s.fichier.clone()).collect();
        charges.sort();
        assert!(!charges.is_empty(), "aucun keycloak.yaml de stack chargé");
        assert_eq!(
            charges, attendus,
            "chargés et présents dans le dépôt diffèrent"
        );
    }
}

#[cfg(test)]
mod roles_retrocompat {
    use super::*;

    /// Rétrocompatibilité sur la copie du vrai dépôt (ignoré s'il est absent) : tous les keycloak.yaml existants (rôles en forme simple)
    /// se lisent toujours, sans changement.
    #[tokio::test]
    async fn les_roles_en_forme_simple_du_depot_reel_se_lisent_toujours() {
        let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cloud-infra");
        if !racine.join("src").is_dir() {
            return;
        }
        let cfg = FsKeycloakConfig::new(&racine).load().await;
        assert!(cfg.problemes.is_empty(), "{:?}", cfg.problemes);
        let n: usize = cfg
            .stacks
            .iter()
            .flat_map(|s| s.contenu.clients.iter())
            .filter_map(|c| c.roles.as_ref())
            .map(|r| r.noms().len())
            .sum();
        println!("RÔLES lus dans le dépôt réel : {n}");
    }
}

#[cfg(test)]
mod resync_depot_reel {
    use super::*;
    use deployer_domain::keycloak::{
        appliquer_ecarts, comparer_fichier, entree_existante, remplacer_entree, violations_yamllint,
    };
    use serde_yaml::Value as Y;
    use std::collections::BTreeSet;

    /// Lignes de la section `injection` du premier niveau de chaque entrée (de `    injection:` à la clé suivante), commentaires compris.
    fn injections(texte: &str) -> Vec<String> {
        let mut out = vec![];
        let mut cur: Option<Vec<&str>> = None;
        for l in texte.lines() {
            let cle4 = l.starts_with("    ")
                && !l.starts_with("     ")
                && !l.trim_start().starts_with('#');
            if l.trim_end() == "    injection:" {
                cur = Some(vec![l]);
            } else if cle4 || l.starts_with("  - ") || !l.starts_with(' ') {
                if let Some(c) = cur.take() {
                    out.push(c.join("\n"));
                }
            } else if let Some(c) = cur.as_mut() {
                c.push(l);
            }
        }
        if let Some(c) = cur {
            out.push(c.join("\n"));
        }
        out
    }

    /// Sur la copie du vrai dépôt (ignoré s'il est absent) : une resynchronisation qui change autre chose (un rôle ajouté) laisse la
    /// section `injection` de chaque client **identique, octet pour octet**, et la sortie reste conforme à `.yamllint`.
    #[test]
    fn la_resynchronisation_ne_touche_pas_a_injection_dans_les_fichiers_reels() {
        let racine = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cloud-infra/src");
        if !racine.is_dir() {
            return;
        }
        let mut fichiers = vec![];
        let mut pile = vec![racine];
        while let Some(d) = pile.pop() {
            for e in std::fs::read_dir(d).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    pile.push(p);
                } else if p.file_name().is_some_and(|n| n == "keycloak.yaml") {
                    fichiers.push(p);
                }
            }
        }
        let mut avec_injection = 0;
        for f in fichiers {
            let texte = std::fs::read_to_string(&f).unwrap();
            let v: Y = serde_yaml::from_str(&texte).unwrap();
            for c in v["clients"]
                .as_sequence()
                .cloned()
                .unwrap_or_default()
                .iter()
            {
                let (realm, id) = (
                    c["realm"].as_str().unwrap(),
                    c["client_id"].as_str().unwrap(),
                );
                let (i, existant) = entree_existante(&texte, realm, id).unwrap();
                // Keycloak « a » un rôle de plus
                let mut reprise = existant.clone();
                let mut roles = serde_yaml::Mapping::new();
                let mut liste = existant
                    .get("roles")
                    .and_then(|r| r.get("client"))
                    .and_then(Y::as_sequence)
                    .cloned()
                    .unwrap_or_default();
                liste.push(Y::String("zz-resync".into()));
                roles.insert("client".into(), Y::Sequence(liste));
                reprise.insert("roles".into(), Y::Mapping(roles));
                let ecarts = comparer_fichier(&existant, &reprise, id, &BTreeSet::new());
                assert!(
                    ecarts.iter().all(|e| e.section == "roles.client"),
                    "{f:?} {id} : {ecarts:?}"
                );
                let cles: Vec<String> = ecarts.iter().map(|e| e.cle.clone()).collect();
                let n = appliquer_ecarts(&existant, &reprise, &cles, &ecarts).unwrap();
                let (apres, _) = remplacer_entree(&texte, i, &existant, &n).unwrap();
                assert_eq!(injections(&texte), injections(&apres), "{f:?} {id}");
                assert!(apres.contains("zz-resync"));
                let avant: BTreeSet<String> = violations_yamllint(&texte).into_iter().collect();
                assert!(
                    violations_yamllint(&apres)
                        .iter()
                        .all(|x| avant.contains(x)),
                    "{f:?}"
                );
                if existant.get("injection").is_some() {
                    avec_injection += 1;
                }
            }
        }
        println!("clients réels avec injection vérifiés : {avec_injection}");
    }
}
