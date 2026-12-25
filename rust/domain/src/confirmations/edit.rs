use super::scan::{flow_block, mention_re, scan_file};
use super::{Decision, ItemKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError(pub String);

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for EditError {}

/// Texte mis à la place d'une mention infirmée : une personne reprend ensuite la phrase.
pub const INFIRMED_TEXT: &str = "infirmé : à corriger";

/// Applique des décisions (`id` de l'élément, décision) au contenu d'un fichier. Un élément qui n'est plus dans le fichier est une
/// erreur : le dépôt a changé depuis la décision. Les fins de ligne et le reste du fichier sont conservés.
pub fn apply_decisions(
    path: &str,
    content: &str,
    decisions: &[(String, Decision)],
) -> Result<String, EditError> {
    let items = scan_file(path, content);
    let trailing_newline = content.ends_with('\n');
    let src: Vec<&str> = content.lines().collect();
    let mut lines: Vec<Option<String>> = src.iter().map(|l| Some(l.to_string())).collect();
    let mut chosen = vec![];
    for (id, d) in decisions {
        let item = items
            .iter()
            .find(|i| &i.id == id)
            .ok_or_else(|| EditError(format!("{path} : l'élément {id} n'existe plus")))?;
        chosen.push((item, *d));
    }
    // De bas en haut, et de droite à gauche dans une ligne : les rangs et numéros restants ne bougent pas.
    chosen.sort_by_key(|(i, _)| std::cmp::Reverse((i.line, i.occurrence)));
    for (item, d) in chosen {
        let at = item.line - 1;
        match (item.kind, d) {
            (ItemKind::Flux, Decision::Confirme) => lines[at] = None,
            (ItemKind::Flux, Decision::Infirme) => {
                let (s, e) = flow_block(&src, at).ok_or_else(|| {
                    EditError(format!("{path} : flux introuvable ligne {}", item.line))
                })?;
                for l in &mut lines[s..e] {
                    *l = None;
                }
            }
            (ItemKind::Mention, d) => {
                let line = lines[at].clone().unwrap_or_default();
                lines[at] = Some(edit_mention(&line, item.occurrence, d));
            }
        }
    }
    let mut out = lines.into_iter().flatten().collect::<Vec<_>>().join("\n");
    if trailing_newline && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}

fn edit_mention(line: &str, occurrence: usize, d: Decision) -> String {
    let re = mention_re();
    let Some(c) = re.captures_iter(line).nth(occurrence) else {
        return line.to_string();
    };
    let whole = c.get(0).unwrap();
    let marker = c.get(2).unwrap();
    let (from, to, repl) = match d {
        Decision::Confirme => (whole.start(), whole.end(), ""),
        Decision::Infirme => (marker.start(), marker.end(), INFIRMED_TEXT),
    };
    let mut out = format!("{}{repl}{}", &line[..from], &line[to..]);
    if d == Decision::Confirme {
        out = tidy(&out);
    }
    out
}

/// Retire les parenthèses vides et les espaces de fin laissés par la suppression d'une mention.
fn tidy(line: &str) -> String {
    let mut s = line.to_string();
    while let Some(i) = s.find("()") {
        let start = s[..i].trim_end().len();
        s.replace_range(start..i + 2, "");
    }
    s.trim_end().to_string()
}
