//! Sous-commande `valider-keycloak` : validation locale du fichier central et des `keycloak.yaml` de stack (sans réseau, sans secret).
//! Même règles que la planification du deployer (`deployer_domain::keycloak::valider_depot`).

use crate::cli_backups::parse_args;
use deployer_domain::keycloak::{valider_depot, CentralConfig, Niveau, StackFile};
use std::collections::BTreeSet;
use std::io::Write;
use std::path::Path;

const USAGE: &str = "usage: deployer-web valider-keycloak [<keycloak.yaml>…] [--racine <cloud-infra>] [--central <fichier>]";

/// Ressources du catalogue : `src/<serveur>/<stack>/` et sous-dossiers portant un `compose*.yaml` (ex. `project/headscale/headplane`).
fn ressources(racine: &Path) -> BTreeSet<String> {
    fn parcourir(dir: &Path, nom: String, profondeur: usize, v: &mut BTreeSet<String>) {
        let Ok(entrees) = std::fs::read_dir(dir) else {
            return;
        };
        for e in entrees.flatten().filter(|e| e.path().is_dir()) {
            let n = format!("{nom}/{}", e.file_name().to_string_lossy());
            let compose =
                e.path().join("compose.yaml").is_file() || e.path().join("compose.yml").is_file();
            if profondeur == 1 || compose {
                v.insert(n.clone());
            }
            if profondeur < 3 {
                parcourir(&e.path(), n, profondeur + 1, v);
            }
        }
    }
    let mut v = BTreeSet::new();
    if let Ok(serveurs) = std::fs::read_dir(racine.join("src")) {
        for s in serveurs.flatten().filter(|e| e.path().is_dir()) {
            parcourir(&s.path(), s.file_name().to_string_lossy().into(), 1, &mut v);
        }
    }
    v
}

fn fichiers_par_defaut(racine: &Path) -> Vec<String> {
    let mut v: Vec<String> = ressources(racine)
        .into_iter()
        .map(|r| format!("src/{r}/keycloak.yaml"))
        .filter(|f| racine.join(f).is_file())
        .collect();
    v.sort();
    v
}

pub fn validate_keycloak(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    let a = parse_args(args, &[], &["racine", "central"])?;
    let racine = Path::new(if a.value("racine").is_empty() {
        "."
    } else {
        ""
    })
    .to_path_buf();
    let racine = if a.value("racine").is_empty() {
        racine
    } else {
        a.value("racine").into()
    };
    let central_chemin = if a.value("central").is_empty() {
        racine.join("src/project/deployer/config/keycloak.yaml")
    } else {
        a.value("central").into()
    };
    let texte = std::fs::read_to_string(&central_chemin)
        .map_err(|e| format!("{} : {e}\n{USAGE}", central_chemin.display()))?;
    let central = CentralConfig::from_yaml(&texte)
        .map_err(|e| format!("{} : {e}", central_chemin.display()))?;
    let fichiers = if a.pos.is_empty() {
        fichiers_par_defaut(&racine)
    } else {
        a.pos.clone()
    };
    let mut stacks = vec![];
    let mut erreurs = 0;
    for f in &fichiers {
        let chemin = if Path::new(f).is_absolute() {
            f.into()
        } else {
            racine.join(f)
        };
        let rel = f.clone();
        match std::fs::read_to_string(&chemin)
            .map_err(|e| e.to_string())
            .and_then(|t| StackFile::from_yaml(&t))
        {
            Ok(s) => stacks.push((rel, s)),
            Err(e) => {
                erreurs += 1;
                writeln!(out, "ERREUR  {rel} : {e}").map_err(|e| e.to_string())?;
            }
        }
    }
    let cat = ressources(&racine);
    let probs = valider_depot(
        &central,
        &stacks,
        if cat.is_empty() { None } else { Some(&cat) },
    );
    for p in &probs {
        let t = if p.niveau == Niveau::Erreur {
            erreurs += 1;
            "ERREUR "
        } else {
            "AVERT. "
        };
        writeln!(out, "{t} {} : {}", p.fichier, p.message).map_err(|e| e.to_string())?;
    }
    let clients: usize = stacks.iter().map(|(_, s)| s.clients.len()).sum();
    writeln!(
        out,
        "{} fichier(s), {clients} client(s), {erreurs} erreur(s)",
        fichiers.len()
    )
    .map_err(|e| e.to_string())?;
    if erreurs > 0 {
        return Err(format!("{erreurs} erreur(s) de validation"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ecrire(r: &Path, f: &str, t: &str) {
        let p = r.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }

    #[test]
    fn valide_un_depot_et_signale_les_erreurs() {
        let d = tempfile::tempdir().unwrap();
        ecrire(
            d.path(),
            "src/project/deployer/config/keycloak.yaml",
            "version: 1\nbase_url: https://auth.silvain.eu\nrealms:\n  - nom: Silvain.Eu\n",
        );
        ecrire(d.path(), "src/data2/dozzle/compose.yaml", "services: {}\n");
        ecrire(
            d.path(),
            "src/data2/dozzle/keycloak.yaml",
            "version: 1\nclients:\n  - {id: d, realm: Silvain.Eu, client_id: d, mode: observe}\n",
        );
        let args = vec!["--racine".to_string(), d.path().display().to_string()];
        let mut sortie = vec![];
        validate_keycloak(&args, &mut sortie).unwrap();
        assert!(String::from_utf8(sortie)
            .unwrap()
            .contains("1 client(s), 0 erreur(s)"));
        ecrire(d.path(), "src/data2/dozzle/keycloak.yaml", "version: 1\nclients:\n  - {id: d, realm: Inconnu, client_id: account, mode: observe}\n");
        let mut sortie = vec![];
        assert!(validate_keycloak(&args, &mut sortie).is_err());
        let s = String::from_utf8(sortie).unwrap();
        assert!(
            s.contains("non couvert") && s.contains("client système"),
            "{s}"
        );
    }
}
