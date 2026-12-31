//! Aperçu des stacks qu'un périmètre couvre, d'après le catalogue cloud-infra (même résolution que les droits : stack principale
//! = deuxième segment du chemin `<serveur>/<stack>/…`, rien d'approché). Réservé à `access.manage` : il montre des stacks hors des
//! droits de la personne qui gère les accès.

use super::resolve::Resolver;
use super::scope::Scope;
use crate::stack::Catalog;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct StackPreview {
    /// Nom exact de la stack principale.
    pub stack: String,
    /// Serveurs qui portent cette stack.
    pub serveurs: Vec<String>,
    /// Sous-stacks (`<serveur>/<stack>/<sous>`), chemins complets.
    pub sous_stacks: Vec<String>,
    /// Services des composes de la stack et de ses sous-stacks.
    pub services: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ScopePreview {
    pub stacks: Vec<StackPreview>,
    /// Dossiers du catalogue dont la stack principale n'est pas résolue (exclus, même avec `tous`).
    pub non_resolus: usize,
    /// Quand rien ne correspond : stacks dont le nom ne diffère que par la casse (les périmètres restent sensibles à la casse).
    pub suggestions: Vec<String>,
}

/// Serveurs, sous-stacks et services d'une stack principale.
type StackParts = (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>);

/// Stacks couvertes par `scope` ; vide si le périmètre ne correspond à aucune stack connue (faute de frappe, stack supprimée).
pub fn preview(catalog: &Catalog, scope: &Scope) -> ScopePreview {
    let r = Resolver::new(catalog);
    let mut by: BTreeMap<String, StackParts> = BTreeMap::new();
    let mut non_resolus = 0;
    for (path, node) in &catalog.nodes {
        match r.stack_node(path) {
            Ok(None) => {}
            Err(_) => non_resolus += 1,
            Ok(Some(name)) => {
                let covered = match scope {
                    Scope::All => true,
                    Scope::Stack(n) => *n == name,
                };
                if !covered {
                    continue;
                }
                let e = by.entry(name.to_string()).or_default();
                e.0.insert(node.server.clone());
                if path.split('/').count() > 2 {
                    e.1.insert(path.clone());
                }
                e.2.extend(node.own_services.iter().cloned());
            }
        }
    }
    let suggestions = match scope {
        Scope::Stack(n) if by.is_empty() => {
            let mut all: BTreeSet<String> = BTreeSet::new();
            for path in catalog.nodes.keys() {
                if let Ok(Some(name)) = r.stack_node(path) {
                    if name.as_str() != n.as_str() && name.as_str().eq_ignore_ascii_case(n.as_str())
                    {
                        all.insert(name.to_string());
                    }
                }
            }
            all.into_iter().collect()
        }
        _ => Vec::new(),
    };
    ScopePreview {
        suggestions,
        stacks: by
            .into_iter()
            .map(|(stack, (s, sub, svc))| StackPreview {
                stack,
                serveurs: s.into_iter().collect(),
                sous_stacks: sub.into_iter().collect(),
                services: svc.into_iter().collect(),
            })
            .collect(),
        non_resolus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::Node;

    fn node(path: &str, svcs: &[&str]) -> (String, Node) {
        (
            path.to_string(),
            Node {
                path: path.into(),
                server: path.split('/').next().unwrap().into(),
                has_compose: true,
                own_services: svcs.iter().map(|s| s.to_string()).collect(),
                all_services: svcs.iter().map(|s| s.to_string()).collect(),
                link: None,
            },
        )
    }

    fn cat() -> Catalog {
        Catalog {
            nodes: [
                node("project/losc", &["api"]),
                node("project/losc/front", &["front"]),
                node("data2/losc", &["db"]),
                node("project/rcl", &["web"]),
            ]
            .into(),
            revision: None,
        }
    }

    #[test]
    fn a_scope_lists_its_main_stack_servers_substacks_and_services() {
        let p = preview(&cat(), &Scope::parse("losc").unwrap());
        assert_eq!(p.stacks.len(), 1);
        let s = &p.stacks[0];
        assert_eq!(s.stack, "losc");
        assert_eq!(s.serveurs, ["data2", "project"]);
        assert_eq!(s.sous_stacks, ["project/losc/front"]);
        assert_eq!(s.services, ["api", "db", "front"]);
    }

    #[test]
    fn all_lists_every_resolved_stack_and_unknown_scopes_list_nothing() {
        let all = preview(&cat(), &Scope::All);
        assert_eq!(
            all.stacks
                .iter()
                .map(|s| s.stack.as_str())
                .collect::<Vec<_>>(),
            ["losc", "rcl"]
        );
        let none = preview(&cat(), &Scope::parse("losc-typo").unwrap());
        assert!(none.stacks.is_empty() && none.suggestions.is_empty());
        // la casse compte : « LOSC » ne couvre rien, mais « losc » est proposé
        let casse = preview(&cat(), &Scope::parse("LOSC").unwrap());
        assert!(casse.stacks.is_empty());
        assert_eq!(casse.suggestions, ["losc"]);
    }
}
