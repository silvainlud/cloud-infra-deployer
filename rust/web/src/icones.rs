//! Icônes personnalisées des stacks : un fichier `icon.<extension>` à la racine d'une stack ou d'une sous-stack du dépôt cloud-infra
//! (lu par git-sync). Lecture seule ; l'interface les préfère au CDN selfh.st.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

/// Extensions acceptées (image affichable par un `<img>`), par ordre de préférence si plusieurs fichiers coexistent.
const EXTENSIONS: &[&str] = &["svg", "png", "webp", "jpg", "jpeg", "gif", "ico"];
const PROFONDEUR_MAX: usize = 6;
const TAILLE_MAX: u64 = 2 * 1024 * 1024;

pub fn content_type(ext: &str) -> &'static str {
    match ext {
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "webp" => "image/webp",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        _ => "image/x-icon",
    }
}

/// `icon.<ext>` du dossier, selon l'ordre de préférence des extensions.
fn icone_du_dossier(dir: &Path) -> Option<(&'static str, PathBuf)> {
    EXTENSIONS.iter().find_map(|ext| {
        let p = dir.join(format!("icon.{ext}"));
        let ok = std::fs::metadata(&p)
            .map(|m| m.is_file() && m.len() <= TAILLE_MAX)
            .unwrap_or(false);
        ok.then_some((*ext, p))
    })
}

fn parcourir(dir: &Path, rel: &str, profondeur: usize, out: &mut BTreeMap<String, String>) {
    if !rel.is_empty() {
        if let Some((ext, _)) = icone_du_dossier(dir) {
            out.insert(rel.to_string(), ext.to_string());
        }
    }
    if profondeur >= PROFONDEUR_MAX {
        return;
    }
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for e in rd.filter_map(Result::ok) {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "node_modules" || !e.path().is_dir() {
            continue;
        }
        let sub = if rel.is_empty() {
            name
        } else {
            format!("{rel}/{name}")
        };
        parcourir(&e.path(), &sub, profondeur + 1, out);
    }
}

/// Dossier des stacks : `src/` dans cloud-infra (`src/<serveur>/<stack>`), sinon la racine.
fn racine_stacks(root: &Path) -> PathBuf {
    let src = root.join("src");
    if src.is_dir() {
        src
    } else {
        root.to_path_buf()
    }
}

/// Stacks (chemins `<serveur>/<stack>[/<sous-stack>]`, comme dans le diagramme) qui ont une icône → extension du fichier.
pub fn lister(root: &Path) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    parcourir(&racine_stacks(root), "", 0, &mut out);
    out
}

/// Contenu et type de l'icône d'une stack ; `None` si le chemin est invalide, sort du dépôt ou n'a pas d'icône.
pub fn lire(root: &Path, chemin: &str) -> Option<(&'static str, Vec<u8>)> {
    let rel = Path::new(chemin);
    if chemin.is_empty()
        || !rel
            .components()
            .all(|c| matches!(c, Component::Normal(n) if !n.to_string_lossy().starts_with('.')))
    {
        return None;
    }
    let base = racine_stacks(root);
    let dir = base.join(rel);
    let (ext, fichier) = icone_du_dossier(&dir)?;
    // Un lien symbolique ne doit pas faire sortir du dépôt.
    let reel = std::fs::canonicalize(&fichier).ok()?;
    if !reel.starts_with(std::fs::canonicalize(&base).ok()?) {
        return None;
    }
    Some((content_type(ext), std::fs::read(reel).ok()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn depot() -> tempfile::TempDir {
        let d = tempfile::tempdir().unwrap();
        let p = &d.path().join("src");
        std::fs::create_dir_all(p.join("data2/immich/sub")).unwrap();
        std::fs::create_dir_all(p.join("data2/.git")).unwrap();
        std::fs::write(p.join("data2/immich/icon.png"), b"png").unwrap();
        std::fs::write(p.join("data2/immich/icon.svg"), b"<svg/>").unwrap();
        std::fs::write(p.join("data2/immich/sub/icon.webp"), b"w").unwrap();
        std::fs::write(p.join("data2/.git/icon.png"), b"x").unwrap();
        std::fs::write(p.join("icon.png"), b"racine").unwrap();
        d
    }

    #[test]
    fn liste_les_stacks_et_sous_stacks_avec_svg_prioritaire() {
        let d = depot();
        let l = lister(d.path());
        assert_eq!(l.get("data2/immich").map(String::as_str), Some("svg"));
        assert_eq!(l.get("data2/immich/sub").map(String::as_str), Some("webp"));
        assert_eq!(l.len(), 2, "ni dossier caché ni racine : {l:?}");
    }

    #[test]
    fn lit_le_fichier_et_refuse_les_chemins_hors_depot() {
        let d = depot();
        let (ct, body) = lire(d.path(), "data2/immich").unwrap();
        assert_eq!(
            (ct, body.as_slice()),
            ("image/svg+xml", b"<svg/>".as_slice())
        );
        assert!(lire(d.path(), "data2/inconnue").is_none());
        assert!(lire(d.path(), "../etc").is_none());
        assert!(lire(d.path(), "data2/.git").is_none());
        assert!(lire(d.path(), "").is_none());
    }
}
