//! Diagramme filtré par périmètre (§5 « Diagramme »).
//!
//! Un nœud n'apparaît que si sa stack principale est visible ; un lien n'apparaît que si **ses deux extrémités** sont
//! visibles ; serveurs, externes et bases ne sont conservés que s'ils sont référencés par un lien restant ; un constat
//! n'est conservé que si son sujet est une stack visible et que son message ne cite aucun objet masqué. Un nœud ou une
//! extrémité non résolus sont exclus, même avec `tous`.

use super::grants::Visible;
use super::resolve::{Failure, Resolver};
use super::scope::StackName;
use crate::stack::Catalog;
use crate::{Endpoint, Finding, NetworkDiagram};
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilteredDiagram {
    pub diagram: NetworkDiagram,
    pub catalog: Catalog,
    pub findings: Vec<Finding>,
    /// Pour le journal d'administration uniquement (warning) : jamais renvoyé dans la réponse.
    pub unresolved: Vec<Failure>,
}

fn is_visible(v: &Visible, s: &StackName) -> bool {
    match v {
        Visible::AllResolved => true,
        Visible::Only(set) => set.contains(s),
    }
}

pub fn filter_diagram(
    diagram: &NetworkDiagram,
    catalog: &Catalog,
    findings: &[Finding],
    visible: &Visible,
) -> FilteredDiagram {
    let resolver = Resolver::new(catalog);
    let mut unresolved = Vec::new();
    let mut kept = Catalog {
        nodes: Default::default(),
        revision: catalog.revision.clone(),
    };
    let mut hidden_paths: Vec<String> = Vec::new();
    for (path, node) in &catalog.nodes {
        match resolver.stack_node(path) {
            // Dossier de serveur : ses services agrègent ceux de toutes ses stacks, donc ceux d'objets masqués.
            Ok(None) => {}
            Ok(Some(s)) if is_visible(visible, &s) => {
                kept.nodes.insert(path.clone(), node.clone());
            }
            Ok(Some(_)) => hidden_paths.push(path.clone()),
            Err(f) => {
                hidden_paths.push(path.clone());
                unresolved.push(f);
            }
        }
    }

    let servers = catalog.servers();
    let externals: BTreeSet<String> = diagram.externes.keys().cloned().collect();
    // Extrémité : `Some(true)` visible, `Some(false)` masquée, `None` non résolue. Serveurs et externes n'ont pas de périmètre.
    let end = |e: &str| -> Option<bool> {
        match catalog.resolve(e, &servers, &externals) {
            Endpoint::Node { path, .. } => Some(kept.nodes.contains_key(&path)),
            Endpoint::External(_) | Endpoint::Server(_) => Some(true),
            Endpoint::UnknownService { .. } | Endpoint::Unknown => None,
        }
    };
    let is_stack_end = |e: &str| {
        matches!(
            catalog.resolve(e, &servers, &externals),
            Endpoint::Node { .. }
        )
    };

    let mut flows = Vec::new();
    for f in &diagram.flux {
        match (end(&f.de), end(&f.vers)) {
            (Some(true), Some(true)) if is_stack_end(&f.de) || is_stack_end(&f.vers) => {
                flows.push(f.clone())
            }
            (None, _) | (_, None) => unresolved.push(Failure {
                reference: format!("{} -> {}", f.de, f.vers)
                    .chars()
                    .take(120)
                    .collect(),
                reason: "extrémité de flux non résolue".into(),
            }),
            _ => {}
        }
    }

    let mut used: BTreeSet<String> = BTreeSet::new();
    for f in &flows {
        for e in [&f.de, &f.vers] {
            match catalog.resolve(e, &servers, &externals) {
                Endpoint::Server(s) | Endpoint::External(s) => {
                    used.insert(s);
                }
                Endpoint::Node { path, .. } => {
                    if let Some(n) = kept.nodes.get(&path) {
                        used.insert(n.server.clone());
                    }
                }
                _ => {}
            }
        }
    }
    let out = NetworkDiagram {
        serveurs: diagram
            .serveurs
            .iter()
            .filter(|(k, _)| used.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        proxy: if used.contains(&diagram.proxy) {
            diagram.proxy.clone()
        } else {
            String::new()
        },
        bases: diagram
            .bases
            .iter()
            .filter(|(k, _)| {
                flows.iter().any(|f| {
                    [&f.de, &f.vers]
                        .iter()
                        .any(|e| e.as_str() == k.as_str() || e.starts_with(&format!("{k}/")))
                })
            })
            .map(|(k, v)| (k.clone(), *v))
            .collect(),
        externes: diagram
            .externes
            .iter()
            .filter(|(k, _)| used.contains(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect(),
        flux: flows,
    };

    let kept_findings = findings
        .iter()
        .filter(|f| {
            resolver
                .reference(&f.subject)
                .is_ok_and(|s| is_visible(visible, &s))
                && !hidden_paths.iter().any(|h| f.message.contains(h.as_str()))
        })
        .cloned()
        .collect();

    FilteredDiagram {
        diagram: out,
        catalog: kept,
        findings: kept_findings,
        unresolved,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::Node;
    use crate::{Severity, Via};

    fn node(path: &str) -> (String, Node) {
        (
            path.into(),
            Node {
                path: path.into(),
                server: path.split('/').next().unwrap().into(),
                has_compose: true,
                own_services: ["web".to_string()].into(),
                all_services: ["web".to_string()].into(),
                link: None,
            },
        )
    }
    fn flow(de: &str, vers: &str) -> crate::Flow {
        crate::Flow {
            de: de.into(),
            vers: vers.into(),
            ports: vec![],
            via: Via::Public,
            usage: "secret-usage".into(),
            a_confirmer: false,
            sans_proxy: false,
            ports_internes: vec![],
        }
    }
    fn fixture() -> (NetworkDiagram, Catalog) {
        let catalog = Catalog {
            nodes: [
                node("project/losc"),
                node("project/losc/api"),
                node("data2/rcl"),
                node("project/orphan/../x"),
            ]
            .into(),
            revision: None,
        };
        let diagram = NetworkDiagram {
            serveurs: [
                ("project".to_string(), "p.example".to_string()),
                ("data2".to_string(), "d.example".to_string()),
            ]
            .into(),
            proxy: "data2".into(),
            bases: Default::default(),
            externes: [
                ("utilisateurs".to_string(), "U".to_string()),
                ("cloudflare".to_string(), "CF".to_string()),
            ]
            .into(),
            flux: vec![
                flow("utilisateurs", "project/losc"),
                flow("cloudflare", "data2/rcl"),
                flow("project/losc/api", "data2/rcl"),
                flow("project/losc/api", "project/losc"),
                flow("project/losc", "inconnu/x"),
                flow("utilisateurs", "project"),
            ],
        };
        (diagram, catalog)
    }
    fn only(n: &[&str]) -> Visible {
        Visible::Only(n.iter().map(|s| StackName::parse(s).unwrap()).collect())
    }

    #[test]
    fn links_need_both_ends_visible_and_unreferenced_objects_vanish() {
        let (d, c) = fixture();
        let out = filter_diagram(&d, &c, &[], &only(&["losc"]));
        let pairs: Vec<_> = out
            .diagram
            .flux
            .iter()
            .map(|f| (f.de.as_str(), f.vers.as_str()))
            .collect();
        assert_eq!(
            pairs,
            vec![
                ("utilisateurs", "project/losc"),
                ("project/losc/api", "project/losc")
            ]
        );
        assert!(out.diagram.externes.contains_key("utilisateurs"));
        assert!(
            !out.diagram.externes.contains_key("cloudflare"),
            "externe référencé seulement par un lien masqué"
        );
        assert!(!out.diagram.serveurs.contains_key("data2"));
        assert_eq!(out.diagram.proxy, "");
        assert!(out.catalog.nodes.contains_key("project/losc/api"));
        assert!(!out.catalog.nodes.contains_key("data2/rcl"));
    }

    #[test]
    fn unresolved_nodes_and_flows_are_excluded_even_with_all() {
        let (d, c) = fixture();
        let out = filter_diagram(&d, &c, &[], &Visible::AllResolved);
        assert!(!out.catalog.nodes.contains_key("project/orphan/../x"));
        assert!(out.diagram.flux.iter().all(|f| f.vers != "inconnu/x"));
        assert!(!out.unresolved.is_empty());
        // serveur ↔ externe sans stack : pas de périmètre, donc masqué
        assert!(out.diagram.flux.iter().all(|f| f.vers != "project"));
        assert_eq!(out.diagram.flux.len(), 4);
    }

    #[test]
    fn server_level_directories_never_leak_hidden_services() {
        let (d, mut c) = fixture();
        let (p, mut n) = node("data2");
        n.has_compose = false;
        n.all_services = ["service-secret-masque".to_string()].into();
        c.nodes.insert(p, n);
        let out = filter_diagram(&d, &c, &[], &Visible::AllResolved);
        assert!(!out.catalog.nodes.contains_key("data2"));
        assert!(!format!("{:?}", out.catalog).contains("service-secret-masque"));
        assert!(out.unresolved.iter().all(|f| f.reference != "data2"));
    }

    #[test]
    fn nothing_visible_gives_an_empty_diagram() {
        let (d, c) = fixture();
        let out = filter_diagram(&d, &c, &[], &only(&[]));
        assert!(out.diagram.flux.is_empty() && out.catalog.nodes.is_empty());
        assert!(out.diagram.serveurs.is_empty() && out.diagram.externes.is_empty());
    }

    #[test]
    fn findings_are_kept_only_for_visible_subjects_without_hidden_mentions() {
        let (d, c) = fixture();
        let fs = vec![
            Finding::new("a", Severity::Warning, "project/losc/api", "ok"),
            Finding::new(
                "b",
                Severity::Warning,
                "project/losc/api",
                "flux vers data2/rcl inconnu",
            ),
            Finding::new("c", Severity::Warning, "data2/rcl", "autre"),
            Finding::new("d", Severity::Warning, "libre", "sujet non résolu"),
        ];
        let out = filter_diagram(&d, &c, &fs, &only(&["losc"]));
        let codes: Vec<_> = out.findings.iter().map(|f| f.code.as_str()).collect();
        assert_eq!(codes, vec!["a"]);
    }
}
