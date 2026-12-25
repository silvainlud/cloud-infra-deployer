//! Chargement d'un `.env.local` de développement. Ne remplace jamais une variable déjà définie dans
//! l'environnement, est sans effet si le fichier est absent (production) et ne journalise aucune valeur.

use std::path::{Path, PathBuf};

/// Variables dont une valeur relative se lit depuis le dossier du fichier (`../cloud-infra`, `./data`…).
fn is_path_var(name: &str) -> bool {
    ["_DIR", "_PATH", "_DIST", "_FILE"]
        .iter()
        .any(|s| name.ends_with(s))
}

fn unquote(v: &str) -> String {
    let v = v.trim();
    if v.len() >= 2 {
        let (a, b) = (v.as_bytes()[0], v.as_bytes()[v.len() - 1]);
        if (a == b'"' || a == b'\'') && a == b {
            return v[1..v.len() - 1].to_string();
        }
    }
    // Valeur sans guillemets : un « # » précédé d'une espace commence un commentaire.
    match v.find(" #") {
        Some(i) => v[..i].trim_end().to_string(),
        None => v.to_string(),
    }
}

/// `CLE=valeur`, `export CLE=valeur`, commentaires `#`, guillemets simples ou doubles.
pub fn parse(text: &str) -> Vec<(String, String)> {
    text.lines()
        .filter_map(|l| {
            let l = l.trim();
            if l.is_empty() || l.starts_with('#') {
                return None;
            }
            let l = l.strip_prefix("export ").unwrap_or(l);
            let (k, v) = l.split_once('=')?;
            let k = k.trim();
            let valid = !k.is_empty()
                && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !k.chars().next()?.is_ascii_digit();
            valid.then(|| (k.to_string(), unquote(v)))
        })
        .collect()
}

/// Variables définies plusieurs fois : (nom, numéros de ligne). La première valeur est celle qui s'applique ; jamais les valeurs.
pub fn duplicates(text: &str) -> Vec<(String, Vec<usize>)> {
    let mut seen: Vec<(String, Vec<usize>)> = vec![];
    for (i, l) in text.lines().enumerate() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let l = l.strip_prefix("export ").unwrap_or(l);
        let Some((k, _)) = l.split_once('=') else {
            continue;
        };
        let k = k.trim();
        if k.is_empty() || !k.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
            continue;
        }
        match seen.iter_mut().find(|(n, _)| n == k) {
            Some((_, lines)) => lines.push(i + 1),
            None => seen.push((k.to_string(), vec![i + 1])),
        }
    }
    seen.retain(|(_, l)| l.len() > 1);
    seen
}

/// Applique le contenu via `get`/`set`. Renvoie les noms des variables posées (jamais leurs valeurs).
pub fn apply(
    text: &str,
    base: &Path,
    get: impl Fn(&str) -> Option<String>,
    mut set: impl FnMut(&str, &str),
) -> Vec<String> {
    let mut posees = vec![];
    for (k, v) in parse(text) {
        if get(&k).is_some() {
            continue; // l'environnement réel prime
        }
        let v = if is_path_var(&k) && !v.is_empty() && Path::new(&v).is_relative() {
            base.join(&v).to_string_lossy().into_owned()
        } else {
            v
        };
        set(&k, &v);
        posees.push(k);
    }
    posees
}

/// Cherche `.env.local` dans le dossier courant puis ses parents (4 niveaux : `cargo run` se lance souvent depuis `rust/`).
pub fn find(start: &Path) -> Option<PathBuf> {
    start
        .ancestors()
        .take(4)
        .map(|d| d.join(".env.local"))
        .find(|p| p.is_file())
}

/// À appeler tout au début de `main`. Sans fichier : aucun effet.
pub fn load_local() {
    let Ok(cwd) = std::env::current_dir() else {
        return;
    };
    let Some(file) = find(&cwd) else { return };
    let Ok(text) = std::fs::read_to_string(&file) else {
        return;
    };
    let base = file.parent().unwrap_or(Path::new("."));
    for (nom, lignes) in duplicates(&text) {
        let l: Vec<String> = lignes.iter().map(usize::to_string).collect();
        eprintln!(
            "avertissement: {} : {nom} définie plusieurs fois (lignes {}) ; la première valeur est gardée",
            file.display(),
            l.join(", ")
        );
    }
    let posees = apply(
        &text,
        base,
        |k| std::env::var(k).ok(),
        |k, v| std::env::set_var(k, v),
    );
    eprintln!(
        "{} chargé : {} variable(s) ({})",
        file.display(),
        posees.len(),
        posees.join(", ")
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::BTreeMap;

    #[test]
    fn parses_comments_quotes_and_export() {
        let v = parse("# c\n\nA=1\nexport B = \"deux mots\" \nC='x # y'\nD=val # commentaire\n1X=no\nE=\nbad line\n");
        let m: BTreeMap<_, _> = v.into_iter().collect();
        assert_eq!(m["A"], "1");
        assert_eq!(m["B"], "deux mots");
        assert_eq!(m["C"], "x # y");
        assert_eq!(m["D"], "val");
        assert_eq!(m["E"], "");
        assert_eq!(m.len(), 5);
    }

    #[test]
    fn duplicated_variables_are_reported_by_name_and_line_only() {
        let d = duplicates("A=1\n# c\nDATABASUS_URL=secret-un\nB=2\nexport DATABASUS_URL=secret-deux\nA=3\nDATABASUS_URL=t\n");
        assert_eq!(
            d,
            vec![
                ("A".to_string(), vec![1, 6]),
                ("DATABASUS_URL".to_string(), vec![3, 5, 7])
            ]
        );
        assert!(!format!("{d:?}").contains("secret"));
        assert!(duplicates("A=1\nB=2\n").is_empty());
    }

    #[test]
    fn the_first_value_of_a_duplicate_is_kept() {
        let posees = RefCell::new(BTreeMap::new());
        apply(
            "X=premier\nX=second\n",
            Path::new("/"),
            |k| posees.borrow().get(k).cloned(),
            |k, v| {
                posees.borrow_mut().insert(k.to_string(), v.to_string());
            },
        );
        assert_eq!(posees.borrow()["X"], "premier");
    }

    #[test]
    fn never_overrides_existing_variables_and_resolves_relative_paths() {
        let posees = RefCell::new(BTreeMap::new());
        let names = apply(
            "COOLIFY_INFRA_TOKEN=nouveau\nCLOUD_INFRA_DIR=../cloud-infra\nDEPLOYER_DATA_DIR=/abs\nDEPLOYER_AUTH_DEV=1\n",
            Path::new("/repo"),
            |k| (k == "COOLIFY_INFRA_TOKEN").then(|| "deja-la".to_string()),
            |k, v| {
                posees.borrow_mut().insert(k.to_string(), v.to_string());
            },
        );
        let p = posees.borrow();
        assert!(!p.contains_key("COOLIFY_INFRA_TOKEN"));
        assert_eq!(p["CLOUD_INFRA_DIR"], "/repo/../cloud-infra");
        assert_eq!(p["DEPLOYER_DATA_DIR"], "/abs");
        assert_eq!(p["DEPLOYER_AUTH_DEV"], "1");
        assert_eq!(
            names,
            ["CLOUD_INFRA_DIR", "DEPLOYER_DATA_DIR", "DEPLOYER_AUTH_DEV"]
        );
        assert!(
            !names.iter().any(|n| n.contains("nouveau")),
            "les valeurs ne sont jamais renvoyées"
        );
    }

    #[test]
    fn finds_the_file_in_a_parent_directory() {
        let d = std::env::temp_dir().join(format!("deployer-dotenv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("rust")).unwrap();
        assert!(find(&d.join("rust")).is_none());
        std::fs::write(d.join(".env.local"), "A=1\n").unwrap();
        assert_eq!(find(&d.join("rust")), Some(d.join(".env.local")));
        let _ = std::fs::remove_dir_all(&d);
    }
}
