//! Lecture des références d'image Compose : dépôt, tag, digest et expression de variable dans le tag.

/// Référence décomposée. `repository` est normalisé (`docker.io/library/postgres`) sauf si une variable
/// intervient hors du tag : il reste alors la valeur brute et `repository_is_variable` est vrai.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedReference {
    pub repository: String,
    pub repository_is_variable: bool,
    /// Tag littéral (`latest` implicite sans tag ni digest).
    pub tag: Option<String>,
    /// Expression de variable occupant le tag (`${VERSION}`, `${VERSION:-1.2}`, `$VERSION`).
    pub tag_expression: Option<String>,
    pub digest: Option<String>,
}

/// Normalise un nom de dépôt sans tag : registre explicite ou `docker.io`, préfixe `library/` pour les images officielles.
pub fn normalize_repository(name: &str) -> String {
    let mut parts = name.splitn(2, '/');
    let first = parts.next().unwrap_or_default();
    let has_registry = first.contains('.') || first.contains(':') || first == "localhost";
    let (registry, path) = if has_registry {
        (first, parts.next().unwrap_or_default().to_string())
    } else {
        ("docker.io", name.to_string())
    };
    let path = if registry == "docker.io" && !path.contains('/') {
        format!("library/{path}")
    } else {
        path
    };
    let registry = if registry == "index.docker.io" {
        "docker.io"
    } else {
        registry
    };
    format!("{registry}/{path}")
}

pub fn parse_reference(raw: &str) -> ParsedReference {
    let (name, digest) = match raw.split_once('@') {
        Some((name, digest)) => (name, Some(digest.to_string())),
        None => (raw, None),
    };
    let (name_part, tag_part) = match name.rsplit_once('/') {
        Some((prefix, last)) => match split_tag(last) {
            Some((image, tag)) => (format!("{prefix}/{image}"), Some(tag)),
            None => (name.to_string(), None),
        },
        None => match split_tag(name) {
            Some((image, tag)) => (image, Some(tag)),
            None => (name.to_string(), None),
        },
    };
    if name_part.contains('$') {
        return ParsedReference {
            repository: raw.to_string(),
            repository_is_variable: true,
            tag: None,
            tag_expression: None,
            digest,
        };
    }
    let repository = normalize_repository(&name_part);
    match tag_part {
        Some(tag) if tag.contains('$') => ParsedReference {
            repository,
            repository_is_variable: false,
            tag: None,
            tag_expression: Some(tag),
            digest,
        },
        Some(tag) => ParsedReference {
            repository,
            repository_is_variable: false,
            tag: Some(tag),
            tag_expression: None,
            digest,
        },
        None => ParsedReference {
            repository,
            repository_is_variable: false,
            tag: digest.is_none().then(|| "latest".to_string()),
            tag_expression: None,
            digest,
        },
    }
}

/// Sépare `image:tag` ; un `:` dans `${VAR:-x}` n'est pas le séparateur de tag.
fn split_tag(segment: &str) -> Option<(String, String)> {
    let mut depth = 0usize;
    let mut separator = None;
    for (index, c) in segment.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ':' if depth == 0 => {
                separator = Some(index);
                break;
            }
            _ => {}
        }
    }
    let index = separator?;
    Some((
        segment[..index].to_string(),
        segment[index + 1..].to_string(),
    ))
}

/// Variable gouvernant tout le tag : `${NOM}`, `${NOM:-défaut}`, `${NOM-défaut}` ou `$NOM`. Autre forme : `None`.
pub fn tag_variable(expression: &str) -> Option<(String, Option<String>)> {
    let valid_name = |name: &str| {
        !name.is_empty()
            && !name.starts_with(|c: char| c.is_ascii_digit())
            && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
    };
    if let Some(inner) = expression
        .strip_prefix("${")
        .and_then(|e| e.strip_suffix('}'))
    {
        let end = inner
            .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .unwrap_or(inner.len());
        let (name, modifier) = inner.split_at(end);
        if !valid_name(name) {
            return None;
        }
        let default = if modifier.is_empty() {
            None
        } else {
            // `:?`, `:+` et autres : non gérés
            let d = modifier
                .strip_prefix(":-")
                .or_else(|| modifier.strip_prefix('-'))?;
            if d.contains('$') {
                return None;
            }
            Some(d.to_string())
        };
        return Some((name.to_string(), default));
    }
    let name = expression.strip_prefix('$')?;
    valid_name(name).then(|| (name.to_string(), None))
}

/// Registres consultés : Docker Hub toujours, les autres seulement s'ils sont configurés (jeton dédié, par exemple ghcr.io).
/// Les images des autres registres sont exclues de la recherche de versions et de l'analyse.
pub fn is_registry_supported(repository: &str, configured: &[String]) -> bool {
    repository.starts_with("docker.io/")
        || repository
            .split_once('/')
            .is_some_and(|(host, _)| configured.iter().any(|c| c == host))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decompose_les_references_usuelles() {
        let p = parse_reference("postgres:16.2");
        assert_eq!(
            (p.repository.as_str(), p.tag.as_deref()),
            ("docker.io/library/postgres", Some("16.2"))
        );
        let p = parse_reference("ghcr.io/immich-app/immich-server:v1.106.6");
        assert_eq!(p.repository, "ghcr.io/immich-app/immich-server");
        assert_eq!(p.tag.as_deref(), Some("v1.106.6"));
        let p = parse_reference("nginx");
        assert_eq!(p.tag.as_deref(), Some("latest"));
        let p = parse_reference("localhost:5000/app:1");
        assert_eq!(p.repository, "localhost:5000/app");
        let p = parse_reference("redis:7@sha256:abc");
        assert_eq!(p.digest.as_deref(), Some("sha256:abc"));
        assert_eq!(p.tag.as_deref(), Some("7"));
        let p = parse_reference("redis@sha256:abc");
        assert_eq!(p.tag, None);
    }

    #[test]
    fn isole_la_variable_du_tag() {
        let p = parse_reference("ghcr.io/org/app:${TAG_VERSION_APP}");
        assert_eq!(p.repository, "ghcr.io/org/app");
        assert_eq!(p.tag_expression.as_deref(), Some("${TAG_VERSION_APP}"));
        assert!(!p.repository_is_variable);
        let p = parse_reference("ghcr.io/org/app:${TAG:-1.2.3}");
        assert_eq!(p.tag_expression.as_deref(), Some("${TAG:-1.2.3}"));
        let p = parse_reference("${REGISTRY}/app:1.2");
        assert!(p.repository_is_variable);
        assert_eq!(p.repository, "${REGISTRY}/app:1.2");
    }

    #[test]
    fn lit_les_variables_de_tag() {
        assert_eq!(tag_variable("${TAG}"), Some(("TAG".into(), None)));
        assert_eq!(
            tag_variable("${TAG:-1.2}"),
            Some(("TAG".into(), Some("1.2".into())))
        );
        assert_eq!(
            tag_variable("${TAG-1.2}"),
            Some(("TAG".into(), Some("1.2".into())))
        );
        assert_eq!(tag_variable("$TAG"), Some(("TAG".into(), None)));
        for bad in [
            "v${TAG}",
            "${TAG:?erreur}",
            "${1X}",
            "${}",
            "${TAG:-${OTHER}}",
            "$",
        ] {
            assert_eq!(tag_variable(bad), None, "{bad}");
        }
    }
}
