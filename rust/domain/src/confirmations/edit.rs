use super::scan::{flow_block, scan_file};
use super::{Decision, ItemKind};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditError(pub String);

impl std::fmt::Display for EditError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for EditError {}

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
        }
    }
    let mut out = lines.into_iter().flatten().collect::<Vec<_>>().join("\n");
    if trailing_newline && !out.is_empty() {
        out.push('\n');
    }
    Ok(out)
}
