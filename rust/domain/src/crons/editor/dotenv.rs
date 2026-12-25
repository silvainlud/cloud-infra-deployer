use super::{append, lines, split_eol};
use crate::crons::targets::Write;
use regex::Regex;
use std::sync::OnceLock;

fn re_line() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^([ \t\f\r\n]*(?:export[ \t\f\r\n]+)?)([A-Za-z_][A-Za-z0-9_]*)([ \t\f\r\n]*=[ \t\f\r\n]*)(.*)$").unwrap())
}

fn re_simple() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Za-z0-9_@%+=:,./-]+$").unwrap())
}

/// Sépare la valeur lue (sans guillemets), le guillemet utilisé et ce qui suit la valeur (commentaire de fin de ligne compris).
fn read_value(rest: &str) -> (String, String, String) {
    let b = rest.as_bytes();
    if !b.is_empty() && (b[0] == b'"' || b[0] == b'\'') {
        let q = b[0];
        let mut i = 1;
        while i < b.len() {
            if q == b'"' && b[i] == b'\\' {
                i += 2;
                continue;
            }
            if b[i] == q {
                return (
                    rest[1..i].to_string(),
                    (q as char).to_string(),
                    rest[i + 1..].to_string(),
                );
            }
            i += 1;
        }
        return (rest.to_string(), String::new(), String::new()); // guillemet non fermé : valeur brute
    }
    for sep in [" #", "\t#"] {
        if let Some(i) = rest.find(sep) {
            let v = rest[..i].trim_end_matches([' ', '\t']);
            return (v.to_string(), String::new(), rest[v.len()..].to_string());
        }
    }
    let v = rest.trim_end_matches([' ', '\t']);
    (v.to_string(), String::new(), rest[v.len()..].to_string())
}

fn render(v: &str, old_quote: &str) -> String {
    if old_quote == "\"" && !v.contains(['"', '\\']) {
        format!("\"{v}\"")
    } else if old_quote == "'" && !v.contains('\'') {
        format!("'{v}'")
    } else if re_simple().is_match(v) {
        v.to_string()
    } else if !v.contains('\'') {
        format!("'{v}'")
    } else {
        format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
    }
}

/// Remplace la valeur de la dernière ligne `[export ]CLE=valeur` (guillemets et commentaire de fin de ligne conservés), ou ajoute
/// `CLE=valeur` en fin de fichier.
pub(super) fn write(content: &str, w: &Write) -> Result<(String, bool), String> {
    let ls = lines(content);
    let mut target: Option<usize> = None;
    for (i, l) in ls.iter().enumerate() {
        let (text, _) = split_eol(l);
        let t = text.trim_start_matches([' ', '\t']);
        if t.is_empty() || t.starts_with('#') {
            continue;
        }
        if let Some(m) = re_line().captures(text) {
            if &m[2] == w.path.as_str() {
                target = Some(i);
            }
        }
    }
    let Some(t) = target else {
        return Ok((
            append(content, &format!("{}={}", w.path, render(&w.value, ""))),
            true,
        ));
    };
    let (text, eol) = split_eol(ls[t]);
    let m = re_line().captures(text).ok_or("ligne illisible")?;
    let (old, quote, tail) = read_value(&m[4]);
    if old == w.value {
        return Ok((content.to_string(), false));
    }
    let mut out: String = ls[..t].concat();
    out.push_str(&format!(
        "{}{}{}{}{tail}{eol}",
        &m[1],
        &m[2],
        &m[3],
        render(&w.value, &quote)
    ));
    out.push_str(&ls[t + 1..].concat());
    Ok((out, true))
}
