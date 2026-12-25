use super::{append, lines, split_eol};
use crate::crons::targets::Write;
use regex::Regex;
use std::sync::OnceLock;

fn re_line() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^([ \t\f\r\n]*)([^ \t\f\r\n=:#!\\][^ \t\f\r\n=:\\]*)([ \t\f\r\n]*[=:][ \t\f\r\n]*|[ \t\f\r\n]+)(.*)$").unwrap())
}

/// `${NOM:défaut}` : valeur Spring avec variable d'environnement ; seul le défaut est remplacé.
fn re_placeholder() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^\$\{([^:{}]+):([^{}]*)\}$").unwrap())
}

/// La ligne se termine par un nombre impair d'antislashs (la valeur continue sur la ligne suivante).
fn continuation(text: &str) -> bool {
    text.bytes().rev().take_while(|b| *b == b'\\').count() % 2 == 1
}

/// Remplace la valeur de la dernière ligne qui définit la clé (dernière occurrence = valeur effective pour Java), ou ajoute
/// `clé=valeur` en fin de fichier. Une valeur `${NOM:défaut}` voit son défaut remplacé.
pub(super) fn write(content: &str, w: &Write) -> Result<(String, bool), String> {
    let ls = lines(content);
    let mut target: Option<usize> = None;
    let mut i = 0;
    while i < ls.len() {
        let (mut text, _) = split_eol(ls[i]);
        let t = text.trim_start_matches([' ', '\t', '\x0c']);
        if t.is_empty() || t.starts_with('#') || t.starts_with('!') {
            i += 1;
            continue;
        }
        if let Some(m) = re_line().captures(text) {
            if &m[2] == w.path.as_str() {
                target = Some(i);
            }
        }
        while continuation(text) && i + 1 < ls.len() {
            i += 1;
            text = split_eol(ls[i]).0;
        }
        i += 1;
    }
    let value = w.value.replace('\\', "\\\\");
    let Some(target) = target else {
        return Ok((append(content, &format!("{}={value}", w.path)), true));
    };
    // end : fin (exclue) de la ligne logique, lignes de continuation comprises
    let mut end = target;
    loop {
        let (t, _) = split_eol(ls[end]);
        end += 1;
        if !continuation(t) || end >= ls.len() {
            break;
        }
    }
    let (text, _) = split_eol(ls[target]);
    let (_, eol) = split_eol(ls[end - 1]);
    let m = re_line().captures(text).ok_or("ligne illisible")?;
    let (old, mut new) = (m[4].to_string(), value.clone());
    let trimmed = old.trim_end_matches([' ', '\t']);
    if let Some(p) = re_placeholder().captures(trimmed) {
        if end == target + 1 {
            new = format!("${{{}:{value}}}{}", &p[1], &old[trimmed.len()..]);
        }
    }
    if old == new && end == target + 1 {
        return Ok((content.to_string(), false));
    }
    // la valeur et ses lignes de continuation sont remplacées par la seule nouvelle valeur
    let mut out: String = ls[..target].concat();
    out.push_str(&format!("{}{}{}{new}{eol}", &m[1], &m[2], &m[3]));
    out.push_str(&ls[end..].concat());
    Ok((out, true))
}
