//! Catalogue des stacks du dépôt cloud-infra (`src/<serveur>/<stack>/…`) et inventaire Coolify.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Dossier du dépôt contenant (directement ou plus bas) au moins un `compose.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Node {
    /// Chemin relatif à `src/`, ex. `project/keycloak/database`.
    pub path: String,
    pub server: String,
    /// Le dossier porte lui-même un compose (déployable tel quel).
    pub has_compose: bool,
    /// Services du compose du dossier.
    pub own_services: BTreeSet<String>,
    /// Services du dossier et de tous ses sous-dossiers.
    pub all_services: BTreeSet<String>,
    /// Fichier de liaison Coolify (`.coolify.yaml`) applicable, clé comprise.
    pub link: Option<CoolifyLinkEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoolifyLinkEntry {
    /// Équipe Coolify (suffixe `COOLIFY_<NOM>_URL`).
    pub coolify: String,
    pub server: String,
    pub uuid: String,
    pub kind: String,
    pub name: String,
}

/// Contenu d'un `.coolify.yaml`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CoolifyLink {
    pub serveur: String,
    pub coolify: String,
    pub ressources: BTreeMap<String, CoolifyLinkResource>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct CoolifyLinkResource {
    pub uuid: String,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default)]
    pub nom: String,
}

impl CoolifyLink {
    pub fn from_yaml(text: &str) -> Result<Self, String> {
        serde_yaml::from_str(text).map_err(|e| format!(".coolify.yaml illisible : {e}"))
    }

    /// Entrée applicable au dossier `node_path` (clé `.` pour le dossier du fichier, sinon dernier segment).
    pub fn entry_for(&self, link_dir: &str, node_path: &str) -> Option<CoolifyLinkEntry> {
        let key = if node_path == link_dir {
            ".".to_string()
        } else {
            node_path.rsplit('/').next()?.to_string()
        };
        let parent_ok =
            node_path == link_dir || node_path.rsplit_once('/').map(|(p, _)| p) == Some(link_dir);
        if !parent_ok {
            return None;
        }
        let r = self.ressources.get(&key)?;
        Some(CoolifyLinkEntry {
            coolify: self.coolify.clone(),
            server: self.serveur.clone(),
            uuid: r.uuid.clone(),
            kind: r.kind.clone(),
            name: r.nom.clone(),
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Catalog {
    pub nodes: BTreeMap<String, Node>,
    pub revision: Option<String>,
}

/// Résultat de la résolution d'une extrémité de flux (`de` / `vers`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    External(String),
    Server(String),
    Node {
        path: String,
        service: Option<String>,
    },
    UnknownService {
        path: String,
        service: String,
    },
    Unknown,
}

impl Catalog {
    pub fn servers(&self) -> BTreeSet<String> {
        self.nodes.values().map(|n| n.server.clone()).collect()
    }

    /// Résout `externe`, `serveur`, `serveur/chemin` ou `serveur/chemin/service`.
    pub fn resolve(
        &self,
        endpoint: &str,
        servers: &BTreeSet<String>,
        externals: &BTreeSet<String>,
    ) -> Endpoint {
        if externals.contains(endpoint) {
            return Endpoint::External(endpoint.to_string());
        }
        if servers.contains(endpoint) {
            return Endpoint::Server(endpoint.to_string());
        }
        // Plus long préfixe qui est un dossier connu.
        let parts: Vec<&str> = endpoint.split('/').collect();
        for cut in (1..=parts.len()).rev() {
            let prefix = parts[..cut].join("/");
            if let Some(node) = self.nodes.get(&prefix) {
                return match &parts[cut..] {
                    [] => Endpoint::Node {
                        path: prefix,
                        service: None,
                    },
                    [svc] if node.all_services.contains(*svc) => Endpoint::Node {
                        path: prefix,
                        service: Some((*svc).to_string()),
                    },
                    [svc] => Endpoint::UnknownService {
                        path: prefix,
                        service: (*svc).to_string(),
                    },
                    _ => Endpoint::Unknown,
                };
            }
        }
        Endpoint::Unknown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CoolifyKind {
    Application,
    Service,
    Database,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoolifyResource {
    pub uuid: String,
    pub name: String,
    pub kind: CoolifyKind,
    /// Statut brut Coolify (`running:healthy`, `exited:unhealthy`…), s'il est renvoyé.
    pub status: Option<String>,
}

/// Ressources visibles par équipe Coolify (clé = nom de l'équipe, ex. `data2`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CoolifyInventory {
    pub teams: BTreeMap<String, Vec<CoolifyResource>>,
    /// Équipes dont l'API n'a pas pu être lue (équipe → raison).
    pub unreachable: BTreeMap<String, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn node(path: &str, svcs: &[&str]) -> Node {
        Node {
            path: path.into(),
            server: path.split('/').next().unwrap().into(),
            has_compose: true,
            own_services: svcs.iter().map(|s| s.to_string()).collect(),
            all_services: svcs.iter().map(|s| s.to_string()).collect(),
            link: None,
        }
    }

    #[test]
    fn resolves_longest_prefix() {
        let mut c = Catalog::default();
        c.nodes.insert(
            "project/riftbound".into(),
            node("project/riftbound", &["api", "react"]),
        );
        c.nodes.insert(
            "project/riftbound/api".into(),
            node("project/riftbound/api", &["api"]),
        );
        let s: BTreeSet<_> = ["project".to_string()].into();
        let e = BTreeSet::new();
        assert_eq!(
            c.resolve("project/riftbound/react", &s, &e),
            Endpoint::Node {
                path: "project/riftbound".into(),
                service: Some("react".into())
            }
        );
        assert_eq!(
            c.resolve("project/riftbound/api", &s, &e),
            Endpoint::Node {
                path: "project/riftbound/api".into(),
                service: None
            }
        );
        assert_eq!(
            c.resolve("project/riftbound/nope", &s, &e),
            Endpoint::UnknownService {
                path: "project/riftbound".into(),
                service: "nope".into()
            }
        );
        assert_eq!(
            c.resolve("project", &s, &e),
            Endpoint::Server("project".into())
        );
        assert_eq!(c.resolve("ailleurs/x", &s, &e), Endpoint::Unknown);
    }

    #[test]
    fn link_entry_key_rules() {
        let l = CoolifyLink::from_yaml(
            "serveur: data2\ncoolify: data2\nressources:\n  database: {uuid: aaaaaaaa, type: service, nom: kc-db}\n  keycloak: {uuid: bbbbbbbb, type: service}\n",
        )
        .unwrap();
        assert_eq!(
            l.entry_for("data2/keycloak", "data2/keycloak/database")
                .unwrap()
                .uuid,
            "aaaaaaaa"
        );
        assert!(l
            .entry_for("data2/keycloak", "data2/keycloak/autre")
            .is_none());
        assert!(l
            .entry_for("data2/keycloak", "data2/other/database")
            .is_none());
        let single = CoolifyLink::from_yaml("serveur: data2\ncoolify: data2\nressources:\n  .: {uuid: cccccccc, type: application}\n").unwrap();
        assert_eq!(
            single
                .entry_for("data2/immich", "data2/immich")
                .unwrap()
                .kind,
            "application"
        );
    }
}
