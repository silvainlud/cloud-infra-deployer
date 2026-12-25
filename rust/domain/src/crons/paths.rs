//! Chemins dans les fichiers de destination (properties, dotenv, yaml) et chemins de fichiers du dépôt.

use regex::Regex;
use std::sync::OnceLock;

pub const FORMAT_PROPERTIES: &str = "properties";
pub const FORMAT_DOTENV: &str = "dotenv";
pub const FORMAT_YAML: &str = "yaml";

/// Taille maximale d'un fichier de destination.
pub const MAX_DESTINATION_BYTES: u64 = 1 << 20;

fn re_properties() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z0-9_][A-Za-z0-9_.\-\[\]]{0,199}$").unwrap())
}
fn re_dotenv() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z_][A-Za-z0-9_]{0,127}$").unwrap())
}
fn re_segment() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^([A-Za-z0-9_-]+)((?:\[[0-9]{1,4}\])*)$").unwrap())
}
fn re_index() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"\[([0-9]+)\]").unwrap())
}

/// Une étape du chemin « a.b[0].c » : une clé, ou un indice de séquence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum YamlSegment {
    Key(String),
    Index(usize),
}

/// Analyse un chemin yaml « a.b[0].c » (sous-ensemble strict : clés simples et indices).
pub fn segments_yaml(path: &str) -> Result<Vec<YamlSegment>, String> {
    if path.is_empty() || path.len() > 200 {
        return Err("chemin vide ou trop long".into());
    }
    let mut out = vec![];
    for part in path.split('.') {
        let Some(m) = re_segment().captures(part) else {
            return Err(format!(
                "segment {part:?} invalide (clé simple suivie d'indices éventuels, ex. a.b[0].c)"
            ));
        };
        out.push(YamlSegment::Key(m[1].to_string()));
        for idx in re_index().captures_iter(&m[2]) {
            out.push(YamlSegment::Index(idx[1].parse().unwrap_or(0)));
        }
    }
    Ok(out)
}

/// Vérifie qu'un chemin est valide pour le format de la destination.
pub fn validate_path(format: &str, path: &str) -> Result<(), String> {
    match format {
        FORMAT_PROPERTIES if !re_properties().is_match(path) => Err("propriété invalide (lettres, chiffres, « _ », « . », « - », « [ » et « ] », 200 caractères au plus)".into()),
        FORMAT_DOTENV if !re_dotenv().is_match(path) => Err("nom de variable invalide (^[A-Za-z_][A-Za-z0-9_]*$)".into()),
        FORMAT_YAML => segments_yaml(path).map(|_| ()),
        FORMAT_PROPERTIES | FORMAT_DOTENV => Ok(()),
        other => Err(format!("format {other:?} inconnu")),
    }
}

/// Forme d'un chemin de fichier : relatif au dépôt, propre, sans « .. », sans antislash.
pub fn validate_file_path(f: &str) -> Result<(), String> {
    if f.is_empty() {
        return Err("chemin vide".into());
    }
    if f.len() > 200 {
        return Err("chemin trop long".into());
    }
    if f.contains(['\\', '\0', '\n', '\r']) {
        return Err("caractère interdit".into());
    }
    if f.starts_with('/') {
        return Err("chemin absolu interdit : relatif au dépôt attendu".into());
    }
    if clean(f) != f || f == "." {
        return Err("chemin non normalisé (pas de « .. », « ./ » ni « // »)".into());
    }
    if f.split('/').any(|p| p == "..") {
        return Err("« .. » interdit".into());
    }
    Ok(())
}

/// Équivalent de `filepath.Clean` pour un chemin relatif séparé par « / ».
fn clean(p: &str) -> String {
    let mut out: Vec<&str> = vec![];
    for part in p.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else {
                    out.push("..");
                }
            }
            x => out.push(x),
        }
    }
    if out.is_empty() {
        ".".into()
    } else {
        out.join("/")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_segments() {
        let s = segments_yaml("a.b[0].c[1][2]").unwrap();
        assert_eq!(
            s,
            vec![
                YamlSegment::Key("a".into()),
                YamlSegment::Key("b".into()),
                YamlSegment::Index(0),
                YamlSegment::Key("c".into()),
                YamlSegment::Index(1),
                YamlSegment::Index(2)
            ]
        );
        for ko in ["", "a..b", ".a", "a.", "a[", "a[x]", "a b", "[0]", "a.*"] {
            assert!(segments_yaml(ko).is_err(), "{ko:?} : refus attendu");
        }
    }

    #[test]
    fn paths_by_format() {
        assert!(validate_path(FORMAT_DOTENV, "HC_PRICES").is_ok());
        assert!(validate_path(FORMAT_DOTENV, "a.b")
            .unwrap_err()
            .contains("nom de variable invalide"));
        assert!(validate_path(FORMAT_PROPERTIES, "app.job.prices.healthcheck-uuid").is_ok());
        assert!(validate_path(FORMAT_PROPERTIES, "a b").is_err());
        assert!(validate_path("toml", "a").unwrap_err().contains("inconnu"));
    }

    #[test]
    fn file_paths() {
        for ok in [".env.prod", "src/main/resources/application.properties"] {
            assert!(validate_file_path(ok).is_ok(), "{ok}");
        }
        for (ko, why) in [
            ("", "vide"),
            ("/etc/passwd", "absolu"),
            ("../x", ".."),
            ("a/../b", "non normalisé"),
            ("a//b", "non normalisé"),
            ("./a", "non normalisé"),
            ("a\\b", "interdit"),
            (".", "non normalisé"),
        ] {
            let e = validate_file_path(ko).unwrap_err();
            assert!(e.contains(why), "{ko:?} : {e}");
        }
    }
}
