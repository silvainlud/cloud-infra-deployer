//! Fichiers du dépôt applicatif : confinement sous une racine (liens symboliques compris) et écriture minimale des valeurs de crons.

use deployer_domain::crons::{
    apply_writes, validate_file_path, DestinationCheck, Write, MAX_DESTINATION_BYTES,
};
use std::path::{Path, PathBuf};

/// Résout le fichier relatif sous la racine et refuse tout ce qui en sort ; il doit exister, être régulier et ne pas dépasser
/// `MAX_DESTINATION_BYTES`. Renvoie le chemin réel.
pub fn confine(root: &Path, relative: &str) -> Result<PathBuf, String> {
    validate_file_path(relative)?;
    let r = root
        .canonicalize()
        .map_err(|e| format!("racine illisible : {e}"))?;
    let real = r.join(relative).canonicalize().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            "fichier introuvable".to_string()
        } else {
            "fichier illisible".to_string()
        }
    })?;
    if !real.starts_with(&r) {
        return Err("le fichier sort du dépôt (lien symbolique ?)".into());
    }
    let md = std::fs::metadata(&real).map_err(|_| "fichier illisible".to_string())?;
    if !md.is_file() {
        return Err("ce n'est pas un fichier régulier".into());
    }
    if md.len() > MAX_DESTINATION_BYTES {
        return Err(format!(
            "fichier trop volumineux ({} octets, maximum {MAX_DESTINATION_BYTES})",
            md.len()
        ));
    }
    Ok(real)
}

/// `DestinationCheck` sur un dossier racine (validation locale de `crons.yaml`).
pub struct FsDestinations(pub PathBuf);

impl DestinationCheck for FsDestinations {
    fn check(&self, relative: &str) -> Result<(), String> {
        confine(&self.0, relative).map(|_| ())
    }
}

/// Édite le fichier (relatif à la racine, qu'il ne peut pas quitter) et ne le réécrit que s'il change ; les droits sont conservés.
pub fn write_file(root: &Path, file: &str, format: &str, writes: &[Write]) -> Result<bool, String> {
    let path = confine(root, file).map_err(|e| format!("{file} : {e}"))?;
    let content = std::fs::read_to_string(&path)
        .map_err(|_| format!("{file} : lecture impossible (UTF-8 attendu)"))?;
    let (out, modified) =
        apply_writes(format, &content, writes).map_err(|e| format!("{file} : {e}"))?;
    if !modified {
        return Ok(false);
    }
    // écriture en place : les droits et le propriétaire du fichier sont conservés
    std::fs::write(&path, out).map_err(|_| format!("{file} : écriture impossible"))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use deployer_domain::crons::FORMAT_PROPERTIES;
    use std::os::unix::fs::{symlink, PermissionsExt};

    const U1: &str = "05712bf6-23b8-4713-ac4d-ff3aec11f734";

    fn w(p: &str, v: &str) -> Write {
        Write {
            path: p.into(),
            value: v.into(),
        }
    }

    #[test]
    fn writes_stay_inside_the_root_and_keep_permissions() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("secret.properties"), "a=1\n").unwrap();
        std::fs::create_dir(root.path().join("src")).unwrap();
        let f = root.path().join("src/app.properties");
        std::fs::write(&f, "a=1\n").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o640)).unwrap();
        symlink(
            outside.path().join("secret.properties"),
            root.path().join("src/lien.properties"),
        )
        .unwrap();
        symlink(outside.path(), root.path().join("dossier-lien")).unwrap();
        std::fs::write(
            root.path().join("gros.properties"),
            "a=1\n".repeat(MAX_DESTINATION_BYTES as usize / 4 + 10),
        )
        .unwrap();

        assert_eq!(
            write_file(
                root.path(),
                "src/app.properties",
                FORMAT_PROPERTIES,
                &[w("a", U1)]
            ),
            Ok(true)
        );
        assert_eq!(
            std::fs::metadata(&f).unwrap().permissions().mode() & 0o777,
            0o640
        );
        assert_eq!(std::fs::read_to_string(&f).unwrap(), format!("a={U1}\n"));
        assert_eq!(
            write_file(
                root.path(),
                "src/app.properties",
                FORMAT_PROPERTIES,
                &[w("a", U1)]
            ),
            Ok(false)
        );
        for rel in [
            "../x",
            "/etc/passwd",
            "src/lien.properties",
            "dossier-lien/secret.properties",
            "absent.properties",
            "src",
            "gros.properties",
            "src/../src/app.properties",
        ] {
            assert!(
                write_file(root.path(), rel, FORMAT_PROPERTIES, &[w("a", U1)]).is_err(),
                "{rel} : refus attendu"
            );
        }
        assert_eq!(
            std::fs::read_to_string(outside.path().join("secret.properties")).unwrap(),
            "a=1\n",
            "fichier hors du dépôt modifié"
        );
    }
}
