use super::{Item, ItemKind};
use regex::Regex;
use sha2::{Digest, Sha256};
use std::sync::OnceLock;

/// Fichier des flux réseau du dépôt cloud-infra.
pub const FLOWS_FILE: &str = "diagrammes/reseau.yaml";

pub(super) fn mention_re() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        // Séparateur éventuel avant (« , », « ; », « : » ou espace), gras éventuel, puis le marqueur.
        Regex::new(r"(?i)(?:\s*[,;]\s*|\s+:\s+|\s+)?(\*\*)?(à confirmer)(\*\*)?").unwrap()
    })
}

pub(super) fn short_hash(parts: &[&str]) -> String {
    let mut h = Sha256::new();
    for p in parts {
        h.update(p.as_bytes());
        h.update([0]);
    }
    h.finalize()
        .iter()
        .take(5)
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn indent(l: &str) -> usize {
    l.len() - l.trim_start().len()
}

/// Début du flux (ligne `- de:`) contenant la ligne `at`, et première ligne qui n'en fait plus partie.
pub(super) fn flow_block(lines: &[&str], at: usize) -> Option<(usize, usize)> {
    let start = (0..=at).rev().find(|&i| {
        let t = lines[i].trim_start();
        t.starts_with("- de:") || t.starts_with("-   de:")
    })?;
    let dash = indent(lines[start]);
    let end = (start + 1..lines.len())
        .find(|&i| lines[i].trim().is_empty() || indent(lines[i]) <= dash)
        .unwrap_or(lines.len());
    (at < end).then_some((start, end))
}

fn field<'a>(block: &[&'a str], key: &str) -> Option<&'a str> {
    let first = format!("- {key}:");
    block.iter().find_map(|l| {
        let t = l.trim_start();
        t.strip_prefix(&first)
            .or_else(|| t.strip_prefix(&format!("{key}:")))
            .map(|v| v.trim().trim_matches('"'))
    })
}

/// Éléments d'un fichier : les flux `a_confirmer: true` pour `reseau.yaml`, les mentions « à confirmer » sinon.
pub fn scan_file(path: &str, content: &str) -> Vec<Item> {
    let lines: Vec<&str> = content.lines().collect();
    if path == FLOWS_FILE {
        return scan_flows(path, &lines);
    }
    let re = mention_re();
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    let mut out = vec![];
    for (i, l) in lines.iter().enumerate() {
        let n = re.find_iter(l).count();
        if n == 0 {
            continue;
        }
        let key = l.trim().to_string();
        let rank = seen.entry(key.clone()).or_default();
        for occ in 0..n {
            let id = format!("mention:{path}:{}:{}", short_hash(&[&key]), *rank);
            *rank += 1;
            out.push(Item {
                id,
                kind: ItemKind::Mention,
                file: path.into(),
                line: i + 1,
                title: title_of(l),
                excerpt: key.clone(),
                detail: None,
                occurrence: occ,
            });
        }
    }
    out
}

fn title_of(line: &str) -> String {
    let t = line
        .trim()
        .trim_start_matches(['-', '*', '|', '#', '/', ' '])
        .trim();
    let t: String = t.chars().take(90).collect();
    t.trim().to_string()
}

fn scan_flows(path: &str, lines: &[&str]) -> Vec<Item> {
    let mut seen: std::collections::BTreeMap<String, usize> = Default::default();
    let mut out = vec![];
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim();
        if t != "a_confirmer: true" || l.trim_start().starts_with('-') {
            continue;
        }
        let Some((s, e)) = flow_block(lines, i) else {
            continue;
        };
        let block = &lines[s..e];
        let de = field(block, "de").unwrap_or("?");
        let vers = field(block, "vers").unwrap_or("?");
        let via = field(block, "via").unwrap_or("?");
        let ports = field(block, "ports").unwrap_or("");
        let usage = field(block, "usage").unwrap_or("");
        let key = format!("{de}>{vers}>{via}>{ports}>{usage}");
        let rank = seen.entry(key.clone()).or_default();
        let id = format!("flux:{}:{}", short_hash(&[&key]), *rank);
        *rank += 1;
        out.push(Item {
            id,
            kind: ItemKind::Flux,
            file: path.into(),
            line: i + 1,
            title: format!("{de} → {vers}"),
            excerpt: block
                .iter()
                .map(|l| l.trim_end())
                .collect::<Vec<_>>()
                .join("\n"),
            detail: Some(
                [
                    (!usage.is_empty()).then(|| usage.to_string()),
                    Some(format!(
                        "via {via}{}",
                        if ports.is_empty() {
                            String::new()
                        } else {
                            format!(", ports {ports}")
                        }
                    )),
                ]
                .into_iter()
                .flatten()
                .collect::<Vec<_>>()
                .join(" · "),
            ),
            occurrence: 0,
        });
    }
    out
}
