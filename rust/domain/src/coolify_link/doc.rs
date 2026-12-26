use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Named {
    pub nom: String,
    pub uuid: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Res {
    pub uuid: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub nom: String,
}

/// Contenu complet d'un `.coolify.yaml` (schéma `docs/schemas/coolify-lien.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LinkDoc {
    pub version: u32,
    pub serveur: String,
    pub coolify: String,
    pub projet: Named,
    pub environnement: Named,
    pub ressources: BTreeMap<String, Res>,
}

impl LinkDoc {
    pub fn parse(text: &str) -> Result<Self, String> {
        serde_yaml::from_str(text).map_err(|e| format!(".coolify.yaml illisible : {e}"))
    }
}

fn q(s: &str) -> String {
    // Valeurs simples en clair ; sinon entre guillemets (YAML scalaire sûr).
    if !s.is_empty()
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.'))
        && !s.starts_with(' ')
        && !s.ends_with(' ')
        && !matches!(s, "true" | "false" | "null" | "yes" | "no" | "on" | "off")
        && s.parse::<f64>().is_err()
    {
        s.to_string()
    } else {
        format!("{:?}", s)
    }
}

fn key_text(k: &str) -> String {
    if k == "." {
        ".".to_string()
    } else {
        q(k)
    }
}

fn entry_line(k: &str, r: &Res) -> String {
    format!(
        "  {}: {{ uuid: {}, type: {}, nom: {} }}",
        key_text(k),
        q(&r.uuid),
        q(&r.kind),
        q(&r.nom)
    )
}

fn head_lines(d: &LinkDoc) -> [(&'static str, String); 5] {
    [
        ("version", format!("version: {}", d.version)),
        ("serveur", format!("serveur: {}", q(&d.serveur))),
        ("coolify", format!("coolify: {}", q(&d.coolify))),
        (
            "projet",
            format!(
                "projet: {{ nom: {}, uuid: {} }}",
                q(&d.projet.nom),
                q(&d.projet.uuid)
            ),
        ),
        (
            "environnement",
            format!(
                "environnement: {{ nom: {}, uuid: {} }}",
                q(&d.environnement.nom),
                q(&d.environnement.uuid)
            ),
        ),
    ]
}

/// Texte d'un `.coolify.yaml` dans le style des fichiers existants (une ligne par ressource, ordre stable).
pub fn render(d: &LinkDoc) -> String {
    let mut out = String::new();
    for (_, l) in head_lines(d) {
        out.push_str(&l);
        out.push('\n');
    }
    out.push_str("ressources:\n");
    for (k, r) in &d.ressources {
        out.push_str(&entry_line(k, r));
        out.push('\n');
    }
    out
}

/// Sépare une ligne de son commentaire de fin (` # …`), hors guillemets : (contenu sans espace final, commentaire avec son espace de tête).
fn split_comment(line: &str) -> (&str, &str) {
    let mut in_str = false;
    let mut prev = ' ';
    for (i, c) in line.char_indices() {
        match c {
            '"' if prev != '\\' => in_str = !in_str,
            '#' if !in_str && prev == ' ' => {
                let code = line[..i].trim_end();
                return (code, &line[code.len()..]);
            }
            _ => {}
        }
        prev = c;
    }
    (line, "")
}

fn entry_key(code: &str) -> Option<String> {
    let body = code.strip_prefix("  ")?;
    if body.starts_with(' ') || !body.contains(": {") {
        return None;
    }
    let key = body.split(": {").next()?;
    Some(key.trim_matches('"').to_string())
}

/// Comme [`render`], mais à partir du texte actuel du fichier : commentaires (en-tête, lignes commentées, fin de ligne) et lignes inchangées sont conservés
/// à l'identique, seules les lignes dont la valeur change sont réécrites (avec leur commentaire de fin) et les nouvelles ressources insérées à leur
/// place triée. Repli sur [`render`] si le texte n'a pas la forme habituelle ou si le résultat ne se relit pas comme le document voulu.
pub fn render_preserving(source: &str, d: &LinkDoc) -> String {
    match edit_source(source, d) {
        Some(t) if LinkDoc::parse(&t).ok().as_ref() == Some(d) => t,
        _ => render(d),
    }
}

fn edit_source(source: &str, d: &LinkDoc) -> Option<String> {
    let heads = head_lines(d);
    let mut out: Vec<String> = vec![];
    let mut seen_head = [false; 5];
    let mut in_res = false;
    let mut seen_res_header = false;
    // Ressources du document pas encore placées, dans l'ordre trié.
    let mut todo: Vec<(&String, &Res)> = d.ressources.iter().collect();
    let mut last_entry_at: Option<usize> = None;
    for line in source.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            out.push(line.to_string());
            continue;
        }
        let (code, comment) = split_comment(line);
        if !in_res {
            if code == "ressources:" {
                in_res = true;
                seen_res_header = true;
                out.push(line.to_string());
                continue;
            }
            let (name, new_line) = heads
                .iter()
                .find(|(n, _)| code.starts_with(&format!("{n}:")))?;
            let i = heads.iter().position(|(n, _)| n == name)?;
            if seen_head[i] {
                return None;
            }
            seen_head[i] = true;
            out.push(if code == new_line {
                line.to_string()
            } else {
                format!("{new_line}{comment}")
            });
            continue;
        }
        let key = entry_key(code)?;
        // Nouvelles ressources triées avant cette entrée.
        while let Some(pos) = todo.iter().position(|(k, _)| k.as_str() < key.as_str()) {
            let (k, r) = todo.remove(pos);
            out.push(entry_line(k, r));
        }
        // Une entrée absente du document est retirée.
        if let Some(r) = d.ressources.get(&key) {
            todo.retain(|(k, _)| **k != key);
            let new_line = entry_line(&key, r);
            out.push(if code == new_line {
                line.to_string()
            } else {
                format!("{new_line}{comment}")
            });
            last_entry_at = Some(out.len());
        }
    }
    if !seen_res_header || seen_head.iter().any(|s| !s) {
        return None;
    }
    // Reste à insérer : après la dernière entrée (ou à la fin).
    let at = last_entry_at.unwrap_or(out.len());
    let rest: Vec<String> = todo.into_iter().map(|(k, r)| entry_line(k, r)).collect();
    out.splice(at..at, rest);
    let mut t = out.join("\n");
    t.push('\n');
    Some(t)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = "version: 1\nserveur: data2\ncoolify: infra\nprojet: { nom: Backup, uuid: axqrrfgefaghhrmigiraewgy }\nenvironnement: { nom: production, uuid: cmi11iklq8avflennchrohyt }\nressources:\n  databasus: { uuid: cmyc4nyyyu01bwk3tndedhwc, type: application, nom: databasus }\n  zerobyte: { uuid: 8uzmzojhsm7ot4ac5bovg4vp, type: application, nom: zerobyte }\n";

    #[test]
    fn rendering_a_parsed_file_reproduces_the_repository_style_byte_for_byte() {
        assert_eq!(render(&LinkDoc::parse(SAMPLE).unwrap()), SAMPLE);
    }

    const COMMENTED: &str = "version: 1\nserveur: project\ncoolify: projet # id historique\nprojet: { nom: Deployer, uuid: fg3ouuahykq2mx6okcyvagys }\nenvironnement: { nom: production, uuid: xdzluwqsetx3cyppfdlwwwoe }\n# Une seule ressource (ancienne api).\n# La ressource ui est supprimée à la bascule.\nressources:\n  .: { uuid: trinf9gzp4fshzdayer4iwjh, type: application, nom: deployer } # la principale\n";

    #[test]
    fn rendering_preserves_header_comments_and_trailing_comments_when_nothing_changes() {
        let d = LinkDoc::parse(COMMENTED).unwrap();
        assert_eq!(render_preserving(COMMENTED, &d), COMMENTED);
        assert_ne!(render(&d), COMMENTED);
    }

    #[test]
    fn updating_a_uuid_rewrites_only_that_line_and_keeps_its_trailing_comment() {
        let mut d = LinkDoc::parse(COMMENTED).unwrap();
        d.ressources.get_mut(".").unwrap().uuid = "nouveau00uuid".into();
        let t = render_preserving(COMMENTED, &d);
        assert_eq!(
            t,
            COMMENTED.replace("trinf9gzp4fshzdayer4iwjh", "nouveau00uuid")
        );
        assert_eq!(LinkDoc::parse(&t).unwrap(), d);
    }

    #[test]
    fn updating_a_header_value_keeps_the_other_lines_and_comments() {
        let mut d = LinkDoc::parse(COMMENTED).unwrap();
        d.coolify = "project".into();
        let t = render_preserving(COMMENTED, &d);
        assert!(t.contains("coolify: project # id historique\n"));
        assert!(t.contains("# La ressource ui est supprimée à la bascule.\n"));
        assert_eq!(LinkDoc::parse(&t).unwrap(), d);
    }

    #[test]
    fn adding_an_entry_inserts_it_in_sorted_place_and_keeps_every_comment() {
        let mut d = LinkDoc::parse(SAMPLE).unwrap();
        let src = SAMPLE
            .replace("ressources:\n", "# ressources du backup\nressources:\n")
            .replace("  zerobyte: {", "  # la dernière\n  zerobyte: {");
        d.ressources.insert(
            "api".into(),
            Res {
                uuid: "u1".into(),
                kind: "application".into(),
                nom: "api".into(),
            },
        );
        d.ressources.insert(
            "zzz".into(),
            Res {
                uuid: "u2".into(),
                kind: "service".into(),
                nom: "zzz".into(),
            },
        );
        let t = render_preserving(&src, &d);
        let lines: Vec<&str> = t.lines().collect();
        let pos = |p: &str| {
            lines
                .iter()
                .position(|l| l.trim_start().starts_with(p))
                .unwrap()
        };
        assert!(t.contains("# ressources du backup\n") && t.contains("# la dernière\n"));
        assert!(
            pos("api:") < pos("databasus:")
                && pos("databasus:") < pos("zerobyte:")
                && pos("zerobyte:") < pos("zzz:")
        );
        assert_eq!(LinkDoc::parse(&t).unwrap(), d);
    }

    #[test]
    fn an_unusual_layout_falls_back_to_the_standard_rendering() {
        let d = LinkDoc::parse(SAMPLE).unwrap();
        let odd = SAMPLE.replace("  databasus: { uuid: cmyc4nyyyu01bwk3tndedhwc, type: application, nom: databasus }", "  databasus:\n    uuid: cmyc4nyyyu01bwk3tndedhwc\n    type: application\n    nom: databasus");
        assert_eq!(render_preserving(&odd, &d), SAMPLE);
    }

    #[test]
    fn unknown_keys_and_missing_fields_are_refused_like_the_schema() {
        assert!(LinkDoc::parse(&SAMPLE.replace("version: 1", "version: 1\nextra: 1")).is_err());
        assert!(LinkDoc::parse("version: 1\nserveur: a\n").is_err());
    }

    #[test]
    fn awkward_values_are_quoted() {
        let mut d = LinkDoc::parse(SAMPLE).unwrap();
        d.projet.nom = "Hub: Silvain (prod)".into();
        let t = render(&d);
        assert!(t.contains(r#"nom: "Hub: Silvain (prod)""#));
        assert_eq!(LinkDoc::parse(&t).unwrap(), d);
    }
}
