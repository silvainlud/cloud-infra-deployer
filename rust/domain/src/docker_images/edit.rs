//! Édition ciblée d'une référence d'image dans un fichier Compose, sans réécrire le reste (commentaires, ordre, guillemets).

use serde::Serialize;

/// Référence `image:` d'un service, lue dans le texte YAML d'un Compose (valeur brute, sans guillemets ni commentaire).
pub fn service_image(text: &str, service: &str) -> Option<String> {
    let (_, index) = locate_image_line(text, service).ok()?;
    let line = text.lines().nth(index)?;
    let (_, value, _) = split_image_line(line)?;
    Some(value.to_string())
}

/// Trouve la ligne `image:` du service : bloc `services:` → `<service>:` → enfant direct `image:`.
fn locate_image_line(text: &str, service: &str) -> Result<(usize, usize), String> {
    let lines: Vec<&str> = text.lines().collect();
    let indent_of = |l: &str| l.len() - l.trim_start().len();
    let meaningful = |l: &str| !l.trim().is_empty() && !l.trim_start().starts_with('#');
    let services_line = lines
        .iter()
        .position(|l| indent_of(l) == 0 && l.trim_end() == "services:")
        .ok_or("bloc « services: » introuvable")?;
    let mut service_line = None;
    let mut service_indent = 0;
    // Les services sont les enfants directs de `services:` (indentation du premier enfant) : un `nom:` plus profond
    // (par exemple sous `depends_on:`) ne désigne pas le service.
    let mut children_indent = None;
    for (i, l) in lines.iter().enumerate().skip(services_line + 1) {
        if !meaningful(l) {
            continue;
        }
        let indent = indent_of(l);
        if indent == 0 {
            break;
        }
        let children = *children_indent.get_or_insert(indent);
        if indent != children {
            continue;
        }
        let t = l.trim();
        let name = t
            .strip_suffix(':')
            .map(|n| n.trim_matches(|c| c == '"' || c == '\''));
        if service_line.is_none() && name == Some(service) {
            service_line = Some(i);
            service_indent = indent;
            break;
        }
    }
    let service_line = service_line.ok_or_else(|| format!("service « {service} » introuvable"))?;
    let mut found = vec![];
    for (i, l) in lines.iter().enumerate().skip(service_line + 1) {
        if !meaningful(l) {
            continue;
        }
        let indent = indent_of(l);
        if indent <= service_indent {
            break;
        }
        if l.trim_start().starts_with("image:") && split_image_line(l).is_some() {
            // Seuls les enfants directs du service comptent.
            let child_indent = lines
                .iter()
                .skip(service_line + 1)
                .find(|x| meaningful(x))
                .map(|x| indent_of(x))
                .unwrap_or(indent);
            if indent == child_indent {
                found.push(i);
            }
        }
    }
    match found.as_slice() {
        [one] => Ok((service_line, *one)),
        [] => Err(format!("service « {service} » : aucune ligne image:")),
        _ => Err(format!("service « {service} » : plusieurs lignes image:")),
    }
}

/// Découpe `  image: "valeur"  # note` en (avant la valeur, valeur, après la valeur) ; les guillemets restent dans avant/après.
fn split_image_line(line: &str) -> Option<(&str, &str, &str)> {
    let trimmed = line.trim_start();
    let after_key = trimmed.strip_prefix("image:")?;
    let rest = after_key.trim_start();
    let mut start = line.len() - rest.len();
    let quote = rest.chars().next().filter(|c| matches!(c, '"' | '\''));
    let end = match quote {
        Some(q) => {
            start += 1;
            start + line[start..].find(q)?
        }
        None => {
            let body = &line[start..];
            start + body.find(" #").unwrap_or(body.trim_end().len())
        }
    };
    let value = line[start..end].trim_end();
    if value.is_empty() {
        return None;
    }
    let end = start + value.len();
    Some((&line[..start], value, &line[end..]))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LineChange {
    pub line: usize,
    pub before: String,
    pub after: String,
}

/// Remplace la référence du service. La référence actuelle doit être exactement `expected` : sinon le fichier a changé et rien n'est modifié.
pub fn replace_service_image(
    text: &str,
    service: &str,
    expected: &str,
    new_reference: &str,
) -> Result<(String, LineChange), String> {
    if new_reference.is_empty()
        || new_reference
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\'' | '#' | '\\'))
    {
        return Err("nouvelle référence invalide".into());
    }
    let (_, index) = locate_image_line(text, service)?;
    let mut out = String::with_capacity(text.len() + new_reference.len());
    let mut change = None;
    for (i, raw) in text.split_inclusive('\n').enumerate() {
        if i != index {
            out.push_str(raw);
            continue;
        }
        let (content, ending) = if let Some(c) = raw.strip_suffix("\r\n") {
            (c, "\r\n")
        } else if let Some(c) = raw.strip_suffix('\n') {
            (c, "\n")
        } else {
            (raw, "")
        };
        let (before, value, after) = split_image_line(content).ok_or("ligne image: illisible")?;
        if value != expected {
            return Err(format!(
                "le fichier a changé : image actuelle « {value} », attendue « {expected} »"
            ));
        }
        let edited = format!("{before}{new_reference}{after}");
        change = Some(LineChange {
            line: i + 1,
            before: content.to_string(),
            after: edited.clone(),
        });
        out.push_str(&edited);
        out.push_str(ending);
    }
    let change = change.ok_or("ligne image: introuvable")?;
    Ok((out, change))
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = "# en-tête\nservices:\n  web:\n    # commentaire\n    image: \"nginx:1.27\"  # note\n    ports: [\"80:80\"]\n  db:\n    image: postgres:16\n    environment:\n      image: nope\n";

    #[test]
    fn un_nom_de_service_cite_plus_profond_n_est_pas_le_service() {
        let f = "services:\n  bot:\n    image: a:1\n    depends_on:\n      cache:\n        condition: service_healthy\n  cache:\n    image: b:2\n";
        assert_eq!(service_image(f, "cache").as_deref(), Some("b:2"));
    }

    #[test]
    fn lit_l_image_du_service() {
        assert_eq!(service_image(FILE, "web").as_deref(), Some("nginx:1.27"));
        assert_eq!(service_image(FILE, "db").as_deref(), Some("postgres:16"));
        assert_eq!(service_image(FILE, "absent"), None);
    }

    #[test]
    fn remplace_en_gardant_guillemets_et_commentaires() {
        let (out, change) =
            replace_service_image(FILE, "web", "nginx:1.27", "nginx:1.27.3").unwrap();
        assert!(out.contains("    image: \"nginx:1.27.3\"  # note\n"));
        assert!(out.contains("# commentaire"));
        assert!(out.contains("image: postgres:16"));
        assert_eq!(change.line, 5);
        assert_eq!(out.lines().count(), FILE.lines().count());
    }

    #[test]
    fn remplace_sans_guillemets() {
        let (out, _) = replace_service_image(FILE, "db", "postgres:16", "postgres:16.4").unwrap();
        assert!(out.contains("    image: postgres:16.4\n"));
        assert!(out.contains("image: nope"));
    }

    #[test]
    fn refuse_un_fichier_modifie() {
        let err = replace_service_image(FILE, "web", "nginx:1.26", "nginx:1.27.3").unwrap_err();
        assert!(err.contains("a changé"));
    }

    #[test]
    fn refuse_reference_dangereuse_et_service_inconnu() {
        assert!(replace_service_image(FILE, "web", "nginx:1.27", "a b").is_err());
        assert!(replace_service_image(FILE, "web", "nginx:1.27", "x\"y").is_err());
        assert!(replace_service_image(FILE, "zzz", "a", "b").is_err());
    }

    #[test]
    fn conserve_la_fin_de_ligne_crlf_et_l_absence_de_saut_final() {
        let text = "services:\r\n  web:\r\n    image: nginx:1\r\n";
        let (out, _) = replace_service_image(text, "web", "nginx:1", "nginx:1.2").unwrap();
        assert_eq!(out, "services:\r\n  web:\r\n    image: nginx:1.2\r\n");
        let text = "services:\n  web:\n    image: nginx:1";
        let (out, _) = replace_service_image(text, "web", "nginx:1", "nginx:1.2").unwrap();
        assert_eq!(out, "services:\n  web:\n    image: nginx:1.2");
    }
}
