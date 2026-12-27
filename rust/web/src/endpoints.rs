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
    /// Le fichier déclare explicitement que la stack n'est pas publiée (« Aucun. »).
    pub aucune_exposition: bool,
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
    let mut in_fence = false;
    // Service cité juste avant un bloc de code (« champ Domains du service `api` »).
    let mut fence_service = String::new();
    // Colonnes de l'en-tête du tableau courant : une colonne « Remarques » ne doit pas être lue comme un middleware.
    let mut mw_col: Option<usize> = None;
    let mut dom_col: Option<usize> = None;
    let mut port_col: Option<usize> = None;
    let push_mw = |doc: &mut EndpointDoc, m: &str| {
        if !doc.middlewares.iter().any(|x| x == m) {
            doc.middlewares.push(m.to_string());
        }
    };
    for line in md.lines() {
        let l = line.trim();
        if l.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence {
            // Liste de domaines saisie telle quelle dans Coolify : `https://h/chemin:8080,https://h/autre:8080`.
            if in_domains {
                for u in l.split(',').filter(|u| u.contains("://")) {
                    let (url, port) = split_port(u);
                    let d = EndpointDomain {
                        url,
                        port,
                        service: fence_service.clone(),
                    };
                    if !doc.domains.contains(&d) {
                        doc.domains.push(d);
                    }
                }
            }
            continue;
        }
        if l.starts_with('#') {
            let low = l.to_lowercase();
            in_domains = low.contains("domaine");
            in_middlewares_table = low.contains("middleware");
            mw_col = None;
            dom_col = None;
            port_col = None;
            fence_service.clear();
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
            let is_header = !c.iter().any(|x| x.contains("://"));
            if is_header {
                let col = |k: &str| c.iter().position(|x| x.to_lowercase().contains(k));
                // Un tableau dont l'en-tête a une colonne « Domains » décrit des domaines, quel que soit le titre de la section.
                if let Some(i) = col("domain") {
                    dom_col = Some(i);
                    in_domains = true;
                    in_middlewares_table = false;
                    port_col = col("port");
                    mw_col = col("middleware");
                    continue;
                }
                if in_domains && mw_col.is_none() {
                    if let Some(i) = col("middleware") {
                        mw_col = Some(i);
                        port_col = col("port");
                        continue;
                    }
                }
            }
            let dcol = dom_col.unwrap_or(1);
            if in_domains && c.len() > dcol && backticked(c[dcol]).iter().any(|u| u.contains("://"))
            {
                // Colonne « Middleware » du tableau des domaines (`private-app@file`) : sans elle, une route restreinte passerait pour publique.
                if let Some(cell) = mw_col.and_then(|i| c.get(i)) {
                    for m in backticked(cell)
                        .into_iter()
                        .filter(|m| is_middleware_name(m))
                    {
                        push_mw(&mut doc, m);
                    }
                }
                let pcol = port_col.unwrap_or(2);
                for u in backticked(c[dcol]).into_iter().flat_map(|u| u.split(',')) {
                    if !u.contains("://") {
                        continue;
                    }
                    let (url, port) = split_port(u);
                    let port = port.or_else(|| {
                        c.get(pcol)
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
                    push_mw(&mut doc, m);
                }
            }
            continue;
        }
        if in_domains {
            if let Some(svc) = low
                .find("service `")
                .or_else(|| low.find("ressource `"))
                .and_then(|i| backticked(&l[i..]).first().copied())
            {
                fence_service = svc.to_string();
            }
        }
        // « Aucun. » / « Aucun domaine » en tête de ligne : la stack n'est volontairement pas publiée.
        if low.starts_with("aucun.")
            || low.starts_with("aucun domaine")
            || low.starts_with("aucune url")
            || low.starts_with("aucune exposition")
        {
            doc.aucune_exposition = true;
        }
        // Mentions hors tableau : « `coolify.traefik.middlewares=private-app@file` ». Une mention « plus tard » n'est pas active.
        if low.contains("middleware")
            && !low.contains("aucun middleware")
            && !low.contains("plus tard")
        {
            for t in backticked(l) {
                if let Some((k, v)) = t.split_once('=') {
                    if k.ends_with("middlewares") {
                        for m in v
                            .split(',')
                            .map(str::trim)
                            .filter(|m| is_middleware_name(m))
                        {
                            push_mw(&mut doc, m);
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
    fn a_table_with_a_domains_column_is_read_under_any_heading() {
        let md = "# Endpoints : project/deployer\n\n## Réglages Coolify\n\n| Service | Domains | Port interne | Accès |\n|---|---|---|---|\n| `deployer` | `https://api.d.example.test:8081` | 8081 | public |\n| `caddy` | `https://d.example.test:8080` | 8080 | session |\n\nPlus tard : ajouter `coolify.traefik.middlewares=private-app@file` au service caddy.\n";
        let d = parse_endpoint_md(md);
        assert_eq!(d.domains.len(), 2);
        assert_eq!(d.domains[0].url, "https://api.d.example.test");
        assert_eq!(d.domains[0].port.as_deref(), Some("8081"));
        assert_eq!(d.domains[1].service, "caddy");
        assert!(
            d.middlewares.is_empty(),
            "mention « plus tard » : {:?}",
            d.middlewares
        );
    }

    #[test]
    fn domains_in_a_code_block_are_read_with_their_service() {
        let md = "## Domaines à saisir dans Coolify\n\nChamp « Domains » du service `api` :\n\n```\nhttps://r.example.test/api:8080,https://r.example.test/ws:8080\n```\n\n| Chemin | Port interne |\n|---|---|\n| `/api` | 8080 |\n";
        let d = parse_endpoint_md(md);
        assert_eq!(
            d.domains
                .iter()
                .map(|x| (x.url.as_str(), x.service.as_str()))
                .collect::<Vec<_>>(),
            [
                ("https://r.example.test/api", "api"),
                ("https://r.example.test/ws", "api")
            ]
        );
        assert_eq!(d.domains[0].port.as_deref(), Some("8080"));
    }

    #[test]
    fn an_explicit_no_exposure_is_flagged_and_outbound_urls_are_not_domains() {
        let md = "# Endpoint public : project/agent\n\nAucun. L'agent n'est pas publié :\n\n| Direction | URL | Remarques |\n|---|---|---|\n| project → data2 | `https://z.example.test` | tailnet |\n";
        let d = parse_endpoint_md(md);
        assert!(d.aucune_exposition);
        assert!(d.domains.is_empty());
    }

    #[test]
    fn real_deployer_riftbound_and_agent_files_expose_their_urls() {
        if let Some(md) = real("project/deployer") {
            let d = parse_endpoint_md(&md);
            let urls: Vec<_> = d.domains.iter().map(|x| x.url.as_str()).collect();
            assert!(
                urls.contains(&"https://api.deploy.project.silvain.eu"),
                "{urls:?}"
            );
            assert!(
                urls.contains(&"https://deploy.project.silvain.eu"),
                "{urls:?}"
            );
            // l'interface (service caddy) est en `private-app` (tailnet seulement) ; l'API GitHub reste publique
            assert_eq!(d.middlewares, ["private-app@file"], "{:?}", d.middlewares);
        }
        if let Some(md) = real("project/riftbound/api") {
            let urls: Vec<_> = parse_endpoint_md(&md)
                .domains
                .into_iter()
                .map(|x| x.url)
                .collect();
            assert_eq!(
                urls,
                [
                    "https://riftbound.silvain.eu/api",
                    "https://riftbound.silvain.eu/swagger-ui",
                    "https://riftbound.silvain.eu/ws"
                ]
            );
        }
        if let Some(md) = real("project/riftbound/mcp") {
            let d = parse_endpoint_md(&md);
            assert_eq!(d.domains.len(), 7);
            assert_eq!(d.domains[0].port.as_deref(), Some("8082"));
            assert!(d.domains.iter().all(|x| x.service == "mcp"));
        }
        if let Some(md) = real("project/backups-agent") {
            let d = parse_endpoint_md(&md);
            assert!(d.domains.is_empty() && d.aucune_exposition);
        }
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
