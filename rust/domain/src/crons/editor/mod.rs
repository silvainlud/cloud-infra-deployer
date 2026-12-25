//! Écrit des valeurs (URL ou UUID de ping) dans les fichiers de configuration d'un dépôt applicatif : properties (style Spring),
//! dotenv et yaml. L'édition est minimale : commentaires, ordre et mise en forme sont conservés, une valeur identique laisse le
//! fichier intact (idempotence).

mod dotenv;
mod properties;
mod yaml;

use super::paths::{validate_path, FORMAT_DOTENV, FORMAT_PROPERTIES, FORMAT_YAML};
use super::targets::Write;

/// Renvoie le contenu modifié ; le booléen est faux (et le contenu identique) si toutes les valeurs y étaient déjà.
pub fn apply_writes(
    format: &str,
    content: &str,
    writes: &[Write],
) -> Result<(String, bool), String> {
    for w in writes {
        if w.value.contains(['\r', '\n', '\0']) || w.value.is_empty() {
            return Err("valeur vide ou contenant un saut de ligne".into());
        }
        validate_path(format, &w.path).map_err(|e| format!("chemin {:?} : {e}", w.path))?;
    }
    let mut out = content.to_string();
    let mut modified = false;
    for w in writes {
        let (next, m) = match format {
            FORMAT_PROPERTIES => properties::write(&out, w),
            FORMAT_DOTENV => dotenv::write(&out, w),
            FORMAT_YAML => yaml::write(&out, w),
            other => Err(format!("format {other:?} inconnu")),
        }
        .map_err(|e| format!("chemin {:?} : {e}", w.path))?;
        out = next;
        modified = modified || m;
    }
    Ok((out, modified))
}

/// Découpe en conservant la fin de ligne de chaque ligne (`\n` ou `\r\n`) : un fichier sans fin de ligne finale donne une dernière
/// ligne sans fin.
pub(super) fn lines(s: &str) -> Vec<&str> {
    let mut out = vec![];
    let mut rest = s;
    while !rest.is_empty() {
        match rest.find('\n') {
            Some(i) => {
                out.push(&rest[..=i]);
                rest = &rest[i + 1..];
            }
            None => {
                out.push(rest);
                break;
            }
        }
    }
    out
}

/// `\r\n` si le fichier l'utilise (première fin de ligne), sinon `\n`.
pub(super) fn eol(s: &str) -> &'static str {
    match s.find('\n') {
        Some(i) if i > 0 && s.as_bytes()[i - 1] == b'\r' => "\r\n",
        _ => "\n",
    }
}

pub(super) fn split_eol(l: &str) -> (&str, &str) {
    if let Some(t) = l.strip_suffix("\r\n") {
        (t, "\r\n")
    } else if let Some(t) = l.strip_suffix('\n') {
        (t, "\n")
    } else {
        (l, "")
    }
}

/// Ajoute une ligne en fin de fichier (en terminant au besoin la dernière).
pub(super) fn append(s: &str, line: &str) -> String {
    let e = eol(s);
    let mut out = s.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push_str(e);
    }
    out.push_str(line);
    out.push_str(e);
    out
}

#[cfg(test)]
mod tests;
