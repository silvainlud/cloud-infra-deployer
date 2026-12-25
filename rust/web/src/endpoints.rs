//! Lecture tolérante des `endpoint.md` de cloud-infra : domaines d'exposition, ports internes, middlewares.
//! Sert de repli quand Coolify ne renvoie pas de domaine (sur data2, le routage n'est documenté que là).

use serde::Serialize;
use std::path::Path;

/// Un domaine d'exposition lu dans un `endpoint.md`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct EndpointDomain {
    /// `https://hôte[/chemin]`, sans le port interne.
    pub url: String,
    /// Port interne visé par le reverse proxy.
    pub port: Option<String>,
    /// Service Docker concerné (première colonne du tableau).
    pub service: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EndpointDoc {
    pub domains: Vec<EndpointDomain>,
    pub middlewares: Vec<String>,
}

pub fn split_url_port(raw: &str) -> (String, Option<String>) {
    split_port(raw)
}

/// `https://a.eu/admin:3000` → (`https://a.eu/admin`, `3000`).
fn split_port(raw: &str) -> (String, Option<String>) {
    let raw = raw.trim().trim_matches('`').trim();
    let host_start = raw.find("//").map(|i| i + 2).unwrap_or(0);
    if let Some(i) = raw.rfind(':') {
        let digits = &raw[i + 1..];
        // Un `:` situé avant la fin de l'hôte est un séparateur de port ; `https:` seul n'en est pas un.
        if i >= host_start && !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) {
            return (raw[..i].to_string(), Some(digits.to_string()));
        }
    }
    (raw.to_string(), None)
}

fn cells(line: &str) -> Vec<&str> {
    line.trim()
        .trim_matches('|')
        .split('|')
        .map(str::trim)
        .collect()
}

fn backticked(text: &str) -> Vec<&str> {
    text.split('`').skip(1).step_by(2).collect()
}

fn is_middleware_name(t: &str) -> bool {
    !t.is_empty()
        && t.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '@'))
}

pub fn parse_endpoint_md(md: &str) -> EndpointDoc {
    let mut doc = EndpointDoc::default();
    let mut in_domains = false;
    let mut in_middlewares_table = false;
    // Colonne « Middleware » de l'en-tête du tableau des domaines (une colonne « Remarques » ne doit pas être lue).
    let mut mw_col: Option<usize> = None;
    for line in md.lines() {
        let l = line.trim();
        if l.starts_with('#') {
            let low = l.to_lowercase();
            in_domains = low.contains("domaine");
            in_middlewares_table = low.contains("middleware");
            mw_col = None;
            continue;
        }
        let low = l.to_lowercase();
        if l.starts_with('|') {
            let c = cells(l);
            if c.iter()
                .all(|x| x.chars().all(|ch| matches!(ch, '-' | ':' | ' ')))
            {
                continue; // ligne de séparation
            }
            if in_domains
                && mw_col.is_none()
                && !c.iter().any(|x| x.contains("://"))
                && c.iter().any(|x| x.to_lowercase().contains("middleware"))
            {
                mw_col = c
                    .iter()
                    .position(|x| x.to_lowercase().contains("middleware"));
                continue;
            }
            if in_domains && c.len() >= 2 && backticked(c[1]).iter().any(|u| u.contains("://")) {
                // Colonne « Middleware » du tableau des domaines (`private-app@file`) : sans elle, une route restreinte passerait pour publique.
                if let Some(cell) = mw_col.and_then(|i| c.get(i)) {
                    for m in backticked(cell)
                        .into_iter()
                        .filter(|m| is_middleware_name(m))
                    {
                        if !doc.middlewares.iter().any(|x| x == m) {
                            doc.middlewares.push(m.to_string());
                        }
                    }
                }
                for u in backticked(c[1]).into_iter().flat_map(|u| u.split(',')) {
                    if !u.contains("://") {
                        continue;
                    }
                    let (url, port) = split_port(u);
                    let port = port.or_else(|| {
                        c.get(2)
                            .map(|p| p.trim_matches('`').to_string())
                            .filter(|p| p.chars().all(|ch| ch.is_ascii_digit()) && !p.is_empty())
                    });
                    let d = EndpointDomain {
                        url,
                        port,
                        service: c[0].trim_matches('`').to_string(),
                    };
                    if !doc.domains.contains(&d) {
                        doc.domains.push(d);
                    }
                }
            } else if in_middlewares_table && c.len() >= 2 {
                if let Some(m) = backticked(c[0]).into_iter().find(|m| is_middleware_name(m)) {
                    if !doc.middlewares.iter().any(|x| x == m) {
                        doc.middlewares.push(m.to_string());
                    }
                }
            }
            continue;
        }
        // Mentions hors tableau : « `coolify.traefik.middlewares=private-app@file` ».
        if low.contains("middleware") && !low.contains("aucun middleware") {
            for t in backticked(l) {
                if let Some((k, v)) = t.split_once('=') {
                    if k.ends_with("middlewares") {
                        for m in v
                            .split(',')
                            .map(str::trim)
                            .filter(|m| is_middleware_name(m))
                        {
                            if !doc.middlewares.iter().any(|x| x == m) {
                                doc.middlewares.push(m.to_string());
                            }
                        }
                    }
                }
            }
        }
    }
    doc
}

/// `<racine>/src/<chemin>/endpoint.md`, en remontant au dossier de la stack (deux premiers segments).
pub fn read_endpoint(root: &Path, node_path: &str) -> Option<EndpointDoc> {
    let stack: String = node_path.split('/').take(2).collect::<Vec<_>>().join("/");
    for p in [node_path, stack.as_str()] {
        if let Ok(md) = std::fs::read_to_string(root.join("src").join(p).join("endpoint.md")) {
            return Some(parse_endpoint_md(&md));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn real(p: &str) -> Option<String> {
        // Lecture seule du dépôt voisin ; absent en CI : le test est alors sans objet.
        std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../../cloud-infra/src")
                .join(p)
                .join("endpoint.md"),
        )
        .ok()
    }

    #[test]
    fn splits_ports_from_urls() {
        assert_eq!(
            split_port("https://a.eu:2283"),
            ("https://a.eu".into(), Some("2283".into()))
        );
        assert_eq!(
            split_port("`https://a.eu/admin:3000`"),
            ("https://a.eu/admin".into(), Some("3000".into()))
        );
        assert_eq!(split_port("https://a.eu"), ("https://a.eu".into(), None));
    }

    #[test]
    fn parses_table_with_two_domains() {
        let md = "## Domaines à saisir dans Coolify\n\n| Service | Domaine | Port interne | R |\n|---|---|---|---|\n| panel | `https://p.data2.eu:80,https://p.data.eu:80` | 80 | deux |\n";
        let d = parse_endpoint_md(md);
        assert_eq!(d.domains.len(), 2);
        assert_eq!(d.domains[1].url, "https://p.data.eu");
        assert_eq!(d.domains[1].port.as_deref(), Some("80"));
        assert_eq!(d.domains[0].service, "panel");
    }

    #[test]
    fn the_middleware_column_of_the_domains_table_is_read_and_remarks_are_not() {
        let md = "## Domaine\n\n| Service | Domaine | Port | Middleware |\n|---|---|---|---|\n| ui | `https://u.example.test:8080` | 8080 | `private-app@file` (label `coolify.traefik.middlewares`) |\n\n## Domaine bis\n\n| Service | Domaine | Port | Remarques |\n|---|---|---|---|\n| a | `https://a.example.test:80` | 80 | `crowdsec@file` commenté |\n";
        assert_eq!(
            parse_endpoint_md(md).middlewares,
            vec!["private-app@file".to_string()]
        );
    }

    #[test]
    fn parses_real_endpoint_files_when_available() {
        if let Some(md) = real("data2/pelican") {
            let d = parse_endpoint_md(&md);
            assert_eq!(
                d.domains.iter().map(|x| x.url.as_str()).collect::<Vec<_>>(),
                [
                    "https://pelican.data2.silvain.eu",
                    "https://pelican.data.silvain.eu"
                ]
            );
            assert!(d.middlewares.is_empty());
        }
        if let Some(md) = real("data2/immich") {
            let d = parse_endpoint_md(&md);
            assert_eq!(d.domains.len(), 1);
            assert_eq!(d.domains[0].port.as_deref(), Some("2283"));
            assert!(
                d.middlewares.is_empty(),
                "« aucun middleware » ne doit rien produire : {:?}",
                d.middlewares
            );
        }
        if let Some(md) = real("data2/dozzle") {
            assert_eq!(parse_endpoint_md(&md).middlewares, ["private-app@file"]);
        }
        if let Some(md) = real("project/headscale") {
            let d = parse_endpoint_md(&md);
            assert_eq!(d.domains.len(), 3);
            assert_eq!(d.domains[1].url, "https://headscale.silvain.eu/admin");
            assert_eq!(d.domains[1].port.as_deref(), Some("3000"));
            assert!(d.middlewares.contains(&"headscale-cors".to_string()));
        }
    }
}
