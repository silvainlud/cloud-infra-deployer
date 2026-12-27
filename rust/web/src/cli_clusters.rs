//! Sous-commande `valider-clusters` : validation locale des définitions de clusters (sans réseau, sans secret), et vérification que
//! chaque stack citée a bien une liaison Coolify (`.coolify.yaml`) dans le dépôt. Utilisée par `lint.yml` de cloud-infra.

use crate::cli_backups::parse_args;
use deployer_adapters::clusters_fs::{charger_dossier, liaison_de, DOSSIER};
use deployer_domain::cluster::Cluster;
use std::io::Write;
use std::path::Path;

const USAGE: &str = "usage: deployer-web valider-clusters [<cluster.yaml|dossier>…] [--racine <cloud-infra>] [--hotes h1,h2]";

pub fn validate_clusters(args: &[String], out: &mut dyn Write) -> Result<(), String> {
    let a = parse_args(args, &[], &["racine", "hotes"])?;
    let racine = if a.value("racine").is_empty() {
        ".".to_string()
    } else {
        a.value("racine").to_string()
    };
    let racine = Path::new(&racine);
    let hotes: Vec<String> = a
        .value("hotes")
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    let cibles: Vec<String> = if a.pos.is_empty() {
        vec![racine.join(DOSSIER).display().to_string()]
    } else {
        a.pos.clone()
    };
    let mut definitions: Vec<(String, Cluster)> = vec![];
    let mut erreurs = 0usize;
    let mut w = |s: String| writeln!(out, "{s}").map_err(|e| e.to_string());
    for c in &cibles {
        let p = Path::new(c);
        if p.is_dir() {
            let lus = charger_dossier(p, &hotes);
            for pb in &lus.problemes {
                erreurs += 1;
                w(format!("ERREUR  {pb}"))?;
            }
            definitions.extend(lus.clusters);
        } else {
            let nom = p
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_default();
            let t = std::fs::read_to_string(p).map_err(|e| format!("{c} : {e}\n{USAGE}"))?;
            match Cluster::depuis_yaml(&nom, &t, &hotes) {
                Ok(d) => definitions.push((nom, d)),
                Err(pb) => {
                    for x in pb {
                        erreurs += 1;
                        w(format!("ERREUR  {nom}.yaml : {x}"))?;
                    }
                }
            }
        }
    }
    // Liaisons : seulement si le dépôt est présent (validation locale d'un seul fichier sans dépôt : avertissement).
    let depot = racine.join("src").is_dir();
    for (nom, d) in &definitions {
        for (mid, m) in &d.membres {
            for r in &m.ressources {
                if !depot {
                    continue;
                }
                if liaison_de(racine, &r.stack).is_none() {
                    erreurs += 1;
                    w(format!("ERREUR  {nom}.yaml : membre {mid} : la stack {} n'a pas de liaison Coolify (.coolify.yaml)", r.stack))?;
                }
            }
        }
    }
    if !depot {
        w("AVERT.  dépôt cloud-infra absent (--racine) : liaisons Coolify non vérifiées".into())?;
    }
    w(format!(
        "{} définition(s) valide(s), {erreurs} erreur(s)",
        definitions.len()
    ))?;
    if erreurs > 0 {
        return Err(format!("{erreurs} erreur(s) de validation"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const KC: &str = include_str!("../../../docs/rust/exemples/clusters/keycloak.yaml");

    fn ecrire(r: &Path, f: &str, t: &str) {
        let p = r.join(f);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, t).unwrap();
    }

    #[test]
    fn valide_les_definitions_et_les_liaisons_du_depot() {
        let d = tempfile::tempdir().unwrap();
        ecrire(
            d.path(),
            "src/project/deployer/config/clusters/keycloak.yaml",
            KC,
        );
        for (srv, h) in [("data2", "a"), ("project", "b")] {
            ecrire(
                d.path(),
                &format!("src/{srv}/keycloak/.coolify.yaml"),
                &format!("version: 1\nserveur: {srv}\ncoolify: infra\nressources:\n  keycloak: {{ uuid: uuid-{h}, type: application, nom: keycloak }}\n  database: {{ uuid: uuid-db-{h}, type: application, nom: database }}\n"),
            );
        }
        let args = vec!["--racine".to_string(), d.path().display().to_string()];
        let mut s = vec![];
        validate_clusters(&args, &mut s).unwrap();
        assert!(String::from_utf8(s)
            .unwrap()
            .contains("1 définition(s) valide(s), 0 erreur(s)"));
        // Une stack sans liaison est refusée.
        std::fs::remove_file(d.path().join("src/project/keycloak/.coolify.yaml")).unwrap();
        let mut s = vec![];
        assert!(validate_clusters(&args, &mut s).is_err());
        assert!(String::from_utf8(s)
            .unwrap()
            .contains("n'a pas de liaison Coolify"));
        // Une définition invalide est refusée avec sa cause.
        ecrire(
            d.path(),
            "src/project/deployer/config/clusters/keycloak.yaml",
            &KC.replace("max_indisponibles: 1", "max_indisponibles: 5"),
        );
        let mut s = vec![];
        assert!(validate_clusters(&args, &mut s).is_err());
        assert!(String::from_utf8(s).unwrap().contains("max_indisponibles"));
    }
}
