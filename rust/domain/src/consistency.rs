//! Règles de cohérence entre le dépôt, le diagramme réseau et Coolify. Fonction pure.

use crate::diagram::{NetworkDiagram, Via};
use crate::finding::{Finding, Severity};
use crate::stack::{Catalog, CoolifyInventory, Endpoint};
use std::collections::BTreeSet;

pub struct ConsistencyInput<'a> {
    pub catalog: &'a Catalog,
    pub diagram: &'a NetworkDiagram,
    pub coolify: &'a CoolifyInventory,
}

pub fn check_consistency(i: &ConsistencyInput) -> Vec<Finding> {
    let mut out = Vec::new();
    let servers: BTreeSet<String> = i.diagram.serveurs.keys().cloned().collect();
    let externals: BTreeSet<String> = i.diagram.externes.keys().cloned().collect();

    // 1. Diagramme : chaque extrémité doit exister dans le dépôt.
    let check_endpoint = |what: &str, ep: &str, out: &mut Vec<Finding>| {
        match i.catalog.resolve(ep, &servers, &externals) {
        Endpoint::UnknownService { path, service } => out.push(Finding::new(
            "diagramme-service-inconnu",
            Severity::Error,
            ep,
            format!("{what} : le service « {service} » n'existe pas dans les compose de src/{path}"),
        )),
        Endpoint::Unknown => out.push(Finding::new(
            "diagramme-extremite-inconnue",
            Severity::Error,
            ep,
            format!("{what} : « {ep} » ne correspond à aucun dossier de src/, serveur ni extérieur déclaré"),
        )),
        _ => {}
    }
    };
    let mut seen = BTreeSet::new();
    for f in &i.diagram.flux {
        for (what, ep) in [("flux (de)", &f.de), ("flux (vers)", &f.vers)] {
            if seen.insert((what, ep.clone())) {
                check_endpoint(what, ep, &mut out);
            }
        }
        // Règle du dépôt : un flux public routé par le reverse proxy doit préciser les ports internes.
        if f.via == Via::Public
            && !f.sans_proxy
            && f.ports_internes.is_empty()
            && matches!(
                i.catalog.resolve(&f.vers, &servers, &externals),
                Endpoint::Node { .. }
            )
        {
            out.push(Finding::new(
                "flux-public-sans-ports-internes",
                Severity::Warning,
                format!("{} → {}", f.de, f.vers),
                "flux public routé par le reverse proxy sans `ports_internes`",
            ));
        }
    }
    for key in i.diagram.bases.keys() {
        check_endpoint("bases", key, &mut out);
    }

    // 2. Liaison Coolify de chaque dossier déployable.
    for node in i.catalog.nodes.values().filter(|n| n.has_compose) {
        let Some(link) = &node.link else {
            out.push(Finding::new(
                "stack-sans-liaison-coolify",
                Severity::Warning,
                &node.path,
                "aucune entrée `.coolify.yaml` pour cette stack (lancer l'outil local de liaison)",
            ));
            continue;
        };
        if link.server != node.server {
            out.push(Finding::new(
                "liaison-serveur-incoherent",
                Severity::Error,
                &node.path,
                format!(
                    "`.coolify.yaml` annonce le serveur « {} » mais la stack est sous src/{}",
                    link.server, node.server
                ),
            ));
        }
        if let Some(reason) = i.coolify.unreachable.get(&link.coolify) {
            out.push(Finding::new(
                "coolify-injoignable",
                Severity::Warning,
                &node.path,
                format!(
                    "équipe Coolify « {} » non lue ({reason}) : liaison non vérifiée",
                    link.coolify
                ),
            ));
            continue;
        }
        let Some(resources) = i.coolify.teams.get(&link.coolify) else {
            out.push(Finding::new(
                "coolify-non-configure",
                Severity::Info,
                &node.path,
                format!(
                    "aucun accès configuré pour l'équipe Coolify « {} »",
                    link.coolify
                ),
            ));
            continue;
        };
        match resources.iter().find(|r| r.uuid == link.uuid) {
            None => out.push(Finding::new(
                "coolify-ressource-introuvable",
                Severity::Error,
                &node.path,
                format!(
                    "l'uuid {} (type {}) n'existe pas dans l'équipe Coolify « {} »",
                    link.uuid, link.kind, link.coolify
                ),
            )),
            Some(r) => {
                if !link.name.is_empty() && r.name != link.name {
                    out.push(Finding::new(
                        "coolify-nom-different",
                        Severity::Warning,
                        &node.path,
                        format!("nom Coolify « {} » ≠ nom du lien « {} »", r.name, link.name),
                    ));
                }
                match r.status.as_deref() {
                    Some(s) if s.starts_with("running") && !s.contains("unhealthy") => {}
                    Some(s) => out.push(Finding::new(
                        "coolify-ressource-non-saine",
                        Severity::Warning,
                        &node.path,
                        format!("état Coolify « {s} »"),
                    )),
                    None => {}
                }
            }
        }
    }

    // 3. Ressources Coolify non reliées à une stack du dépôt.
    let linked: BTreeSet<(&str, &str)> = i
        .catalog
        .nodes
        .values()
        .filter_map(|n| n.link.as_ref())
        .map(|l| (l.coolify.as_str(), l.uuid.as_str()))
        .collect();
    for (team, resources) in &i.coolify.teams {
        for r in resources {
            if !linked.contains(&(team.as_str(), r.uuid.as_str())) {
                out.push(Finding::new(
                    "coolify-ressource-orpheline",
                    Severity::Info,
                    format!("{team}/{}", r.name),
                    format!(
                        "ressource Coolify {} ({}) absente de tout `.coolify.yaml` du dépôt",
                        r.uuid, r.name
                    ),
                ));
            }
        }
    }
    out.sort_by(|a, b| {
        b.severity
            .cmp(&a.severity)
            .then_with(|| a.code.cmp(&b.code))
            .then_with(|| a.subject.cmp(&b.subject))
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::{CoolifyKind, CoolifyLinkEntry, CoolifyResource, Node};

    fn node(path: &str, svcs: &[&str], link: Option<(&str, &str)>) -> Node {
        let server = path.split('/').next().unwrap().to_string();
        Node {
            path: path.into(),
            server: server.clone(),
            has_compose: true,
            own_services: svcs.iter().map(|s| s.to_string()).collect(),
            all_services: svcs.iter().map(|s| s.to_string()).collect(),
            link: link.map(|(uuid, name)| CoolifyLinkEntry {
                coolify: server.clone(),
                server,
                uuid: uuid.into(),
                kind: "service".into(),
                name: name.into(),
            }),
        }
    }

    fn fixture() -> (Catalog, NetworkDiagram, CoolifyInventory) {
        let mut c = Catalog::default();
        c.nodes.insert(
            "data2/immich".into(),
            node("data2/immich", &["immich-server"], Some(("u1", "immich"))),
        );
        c.nodes.insert(
            "data2/paperless".into(),
            node("data2/paperless", &["webserver"], None),
        );
        let d = NetworkDiagram::from_yaml(
            "serveurs: {data2: d}\nexternes: {utilisateurs: U}\nflux:\n  - {de: utilisateurs, vers: data2/immich, via: public, ports: [443]}\n  - {de: data2/paperless/web, vers: data2/immich/immich-server, via: local}\n  - {de: data2/fantome, vers: data2/immich, via: tailnet}\n",
        )
        .unwrap();
        let mut inv = CoolifyInventory::default();
        inv.teams.insert(
            "data2".into(),
            vec![
                CoolifyResource {
                    uuid: "u1".into(),
                    name: "immich".into(),
                    kind: CoolifyKind::Service,
                    status: Some("exited:unhealthy".into()),
                },
                CoolifyResource {
                    uuid: "u9".into(),
                    name: "autre".into(),
                    kind: CoolifyKind::Application,
                    status: None,
                },
            ],
        );
        (c, d, inv)
    }

    #[test]
    fn reports_expected_findings() {
        let (c, d, inv) = fixture();
        let f = check_consistency(&ConsistencyInput {
            catalog: &c,
            diagram: &d,
            coolify: &inv,
        });
        let codes: Vec<_> = f.iter().map(|x| x.code.as_str()).collect();
        assert!(codes.contains(&"diagramme-service-inconnu"), "{codes:?}");
        assert!(codes.contains(&"diagramme-extremite-inconnue"));
        assert!(codes.contains(&"flux-public-sans-ports-internes"));
        assert!(codes.contains(&"stack-sans-liaison-coolify"));
        assert!(codes.contains(&"coolify-ressource-non-saine"));
        assert!(codes.contains(&"coolify-ressource-orpheline"));
        // les erreurs viennent en premier
        assert_eq!(f[0].severity, Severity::Error);
    }

    #[test]
    fn missing_uuid_is_an_error_and_unreachable_is_not() {
        let (mut c, d, mut inv) = fixture();
        c.nodes
            .get_mut("data2/immich")
            .unwrap()
            .link
            .as_mut()
            .unwrap()
            .uuid = "zzz".into();
        let f = check_consistency(&ConsistencyInput {
            catalog: &c,
            diagram: &d,
            coolify: &inv,
        });
        assert!(f
            .iter()
            .any(|x| x.code == "coolify-ressource-introuvable" && x.severity == Severity::Error));
        inv.teams.clear();
        inv.unreachable.insert("data2".into(), "HTTP 403".into());
        let f = check_consistency(&ConsistencyInput {
            catalog: &c,
            diagram: &d,
            coolify: &inv,
        });
        assert!(f.iter().any(|x| x.code == "coolify-injoignable"));
        assert!(!f.iter().any(|x| x.code == "coolify-ressource-introuvable"));
    }
}
