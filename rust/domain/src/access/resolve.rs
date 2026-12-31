//! Résolution ressource → stack(s) principale(s) (§5), uniquement par les relations fiables du catalogue cloud-infra.
//!
//! La stack principale est le **deuxième segment** du chemin `src/<serveur>/<stack>/…` d'un dossier du catalogue ;
//! le premier segment doit être le serveur du nœud. Rien n'est déduit d'un préfixe, d'un nom approchant, d'un alias ni
//! d'une valeur fournie par le navigateur. Toute référence absente, ambiguë ou conflictuelle est **non résolue**.

use super::scope::{Impact, StackName};
use crate::stack::Catalog;
use std::collections::BTreeSet;

/// Échec de résolution, destiné aux journaux d'administration (warning) : jamais renvoyé dans une réponse périmétrée.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Failure {
    /// Référence technique tronquée, sans secret (chemin, uuid, identifiant de client).
    pub reference: String,
    pub reason: String,
}

impl Failure {
    fn new(reference: &str, reason: impl Into<String>) -> Failure {
        Failure {
            reference: reference.chars().take(120).collect(),
            reason: reason.into(),
        }
    }
}

pub struct Resolver<'a> {
    catalog: &'a Catalog,
}

impl<'a> Resolver<'a> {
    pub fn new(catalog: &'a Catalog) -> Self {
        Resolver { catalog }
    }

    /// Stack principale d'un dossier **présent au catalogue** (`<serveur>/<stack>[/…]`).
    pub fn node(&self, path: &str) -> Result<StackName, Failure> {
        if path
            .split('/')
            .any(|seg| seg.is_empty() || seg == "." || seg == "..")
        {
            return Err(Failure::new(path, "chemin invalide"));
        }
        let node = self
            .catalog
            .nodes
            .get(path)
            .ok_or_else(|| Failure::new(path, "dossier absent du catalogue"))?;
        let mut parts = path.split('/');
        let (server, stack) = (parts.next(), parts.next());
        match (server, stack) {
            (Some(s), Some(st)) if s == node.server => StackName::parse(st)
                .ok_or_else(|| Failure::new(path, "nom de stack principale invalide")),
            (Some(_), Some(_)) => Err(Failure::new(
                path,
                "serveur du chemin différent de celui du nœud",
            )),
            _ => Err(Failure::new(path, "chemin sans stack principale")),
        }
    }

    /// Comme `node`, mais un dossier de serveur sans compose (`src/<serveur>`, simple conteneur de stacks) n'est pas un objet :
    /// `Ok(None)`, sans échec ni périmètre. Un compose posé directement à ce niveau n'a pas de stack principale : non résolu.
    pub fn stack_node(&self, path: &str) -> Result<Option<StackName>, Failure> {
        if !path.contains('/') && self.catalog.nodes.get(path).is_some_and(|n| !n.has_compose) {
            return Ok(None);
        }
        self.node(path).map(Some)
    }

    /// Référence `<serveur>/<chemin>` éventuellement suivie de `#<service>[:<chemin>]` ou de `/<service>`.
    /// Un service inconnu du dossier rend la référence non résolue (impossible d'affirmer à quoi elle renvoie).
    pub fn reference(&self, raw: &str) -> Result<StackName, Failure> {
        let base = raw.split_once('#').map_or(raw, |(b, _)| b);
        if base.is_empty() || base.starts_with('/') || base.contains("..") {
            return Err(Failure::new(raw, "référence invalide"));
        }
        let base = base.trim_end_matches('/');
        let servers = self.catalog.servers();
        match self.catalog.resolve(base, &servers, &BTreeSet::new()) {
            crate::Endpoint::Node { path, .. } => self.node(&path),
            crate::Endpoint::UnknownService { .. } => {
                Err(Failure::new(raw, "service inconnu du dossier"))
            }
            _ => Err(Failure::new(raw, "référence inconnue du catalogue")),
        }
    }

    /// Ressource Coolify (serveur + uuid) rattachée via les `.coolify.yaml`. Le serveur est celui de `ressources.yaml` et du `.coolify.yaml`
    /// (`project`, `data2`) : le nom d'équipe n'est pas comparé, car `ressources.yaml` y met le suffixe des variables d'environnement
    /// (`PROJECT`) alors que `.coolify.yaml` y met le nom de l'équipe Coolify (`projet`) : ils ne coïncident jamais. Plusieurs stacks principales
    /// distinctes pour un même uuid : conflit, donc non résolu. Plusieurs sous-stacks d'une même stack : résolu.
    pub fn coolify(&self, server: &str, uuid: &str) -> Result<StackName, Failure> {
        if uuid.is_empty() {
            return Err(Failure::new(uuid, "uuid vide"));
        }
        let mut found = BTreeSet::new();
        for (path, node) in &self.catalog.nodes {
            if node
                .link
                .as_ref()
                .is_some_and(|l| l.uuid == uuid && l.server == server)
            {
                found.insert(self.node(path)?);
            }
        }
        let mut it = found.into_iter();
        match (it.next(), it.next()) {
            (Some(s), None) => Ok(s),
            (None, _) => Err(Failure::new(
                uuid,
                "ressource Coolify sans liaison .coolify.yaml",
            )),
            _ => Err(Failure::new(
                uuid,
                "ressource Coolify liée à plusieurs stacks principales",
            )),
        }
    }

    /// Impact d'une liste de références : ensemble de toutes les stacks, ou non résolu si une seule échoue
    /// (les échecs sont retournés pour le journal). Liste vide : non résolu.
    pub fn impact<'r>(&self, refs: impl IntoIterator<Item = &'r str>) -> (Impact, Vec<Failure>) {
        let mut stacks = Vec::new();
        let mut failures = Vec::new();
        for r in refs {
            match self.reference(r) {
                Ok(s) => stacks.push(s),
                Err(f) => failures.push(f),
            }
        }
        if !failures.is_empty() {
            return (Impact::Unresolved, failures);
        }
        (Impact::of(stacks), failures)
    }
}

/// Chemins des dossiers du catalogue visibles pour `visible` ; les non résolus sont exclus (même avec `tous`) et retournés
/// pour le journal d'administration.
pub fn visible_paths(
    catalog: &Catalog,
    visible: &super::grants::Visible,
) -> (BTreeSet<String>, Vec<Failure>) {
    use super::grants::Visible;
    let r = Resolver::new(catalog);
    let mut paths = BTreeSet::new();
    let mut failures = Vec::new();
    for path in catalog.nodes.keys() {
        match r.stack_node(path) {
            Ok(None) => {}
            Ok(Some(s)) => {
                let ok = match visible {
                    Visible::AllResolved => true,
                    Visible::Only(set) => set.contains(&s),
                };
                if ok {
                    paths.insert(path.clone());
                }
            }
            Err(f) => failures.push(f),
        }
    }
    (paths, failures)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::{CoolifyLinkEntry, Node};

    fn node(path: &str, svcs: &[&str], uuid: Option<&str>) -> (String, Node) {
        (
            path.to_string(),
            Node {
                path: path.into(),
                server: path.split('/').next().unwrap().into(),
                has_compose: true,
                own_services: svcs.iter().map(|s| s.to_string()).collect(),
                all_services: svcs.iter().map(|s| s.to_string()).collect(),
                link: uuid.map(|u| CoolifyLinkEntry {
                    coolify: "main".into(),
                    server: "project".into(),
                    uuid: u.into(),
                    kind: "application".into(),
                    name: "n".into(),
                }),
            },
        )
    }

    fn cat() -> Catalog {
        Catalog {
            nodes: [
                node("project/losc", &["api", "front"], None),
                node("project/losc/api", &["api"], Some("u-api")),
                node("project/losc/front", &["front"], Some("u-front")),
                node("data2/losc", &["front"], None),
                node("data2/losc/front", &["front"], Some("u-front2")),
                node("project/keycloak/database", &["postgres"], Some("u-kc")),
                node("data2/keycloak/database", &["postgres"], Some("u-kc2")),
                node("project/losc-site", &["web"], Some("u-site")),
                node("project/dup/a", &["a"], Some("u-dup")),
                node("data2/other/a", &["a"], Some("u-dup")),
            ]
            .into(),
            revision: None,
        }
    }

    fn s(n: &str) -> StackName {
        StackName::parse(n).unwrap()
    }

    #[test]
    fn substacks_resolve_to_main_stack_not_to_themselves() {
        let c = cat();
        let r = Resolver::new(&c);
        assert_eq!(r.node("project/losc/api").unwrap(), s("losc"));
        assert_eq!(r.node("project/losc/front").unwrap(), s("losc"));
        assert_eq!(r.node("data2/losc/front").unwrap(), s("losc"));
        assert_eq!(r.reference("project/losc-site").unwrap(), s("losc-site"));
        assert_ne!(r.reference("project/losc-site").unwrap(), s("losc"));
    }

    #[test]
    fn backup_sources_and_service_forms() {
        let c = cat();
        let r = Resolver::new(&c);
        assert_eq!(
            r.reference("data2/keycloak/database#postgres").unwrap(),
            s("keycloak")
        );
        assert_eq!(
            r.reference("project/keycloak/database#postgres").unwrap(),
            s("keycloak")
        );
        assert_eq!(r.reference("project/losc/api/api").unwrap(), s("losc"));
        assert_eq!(
            r.reference("project/keycloak/database#postgres:/var/lib/data")
                .unwrap(),
            s("keycloak")
        );
        assert!(
            r.reference("project/losc/api#x").is_ok(),
            "le service après # n'est pas contrôlé par la stack"
        );
    }

    #[test]
    fn unknown_and_invalid_references_are_unresolved() {
        let c = cat();
        let r = Resolver::new(&c);
        for bad in [
            "",
            "project",
            "nope/x",
            "project/inconnu",
            "/project/losc",
            "project/../losc",
            "project/losc/api/nope",
            "externe",
        ] {
            assert!(r.reference(bad).is_err(), "{bad:?}");
        }
        assert!(r.node("project/inconnu").is_err());
    }

    #[test]
    fn coolify_uuid_resolution_and_conflicts() {
        let c = cat();
        let r = Resolver::new(&c);
        assert_eq!(r.coolify("project", "u-api").unwrap(), s("losc"));
        assert_eq!(r.coolify("project", "u-front2").unwrap(), s("losc"));
        assert!(
            r.coolify("project", "u-dup").is_err(),
            "conflit entre deux stacks principales"
        );
        assert!(r.coolify("project", "inconnu").is_err());
        assert!(r.coolify("data2", "u-api").is_err(), "serveur différent");
        assert!(r.coolify("project", "").is_err());
    }

    #[test]
    fn impact_is_union_or_unresolved() {
        let c = cat();
        let r = Resolver::new(&c);
        let (i, f) = r.impact(["project/losc/api", "data2/keycloak/database#postgres"]);
        assert!(f.is_empty());
        assert_eq!(i.stacks().unwrap().len(), 2);
        let (i, f) = r.impact(["project/losc/api", "inconnu/x"]);
        assert_eq!(i, Impact::Unresolved);
        assert_eq!(f.len(), 1);
        assert_eq!(r.impact([]).0, Impact::Unresolved);
        assert_eq!(
            r.impact(["project/losc/api", "data2/losc/front"]).0,
            Impact::single(s("losc"))
        );
    }

    #[test]
    fn visible_paths_follow_main_stack_and_skip_unresolved() {
        use super::super::grants::Visible;
        let mut c = cat();
        let (p, mut n) = node("project/x/a", &["a"], None);
        n.server = "data2".into();
        c.nodes.insert(p, n);
        let (all, fails) = visible_paths(&c, &Visible::AllResolved);
        assert!(!all.contains("project/x/a") && all.contains("project/losc/api"));
        assert_eq!(fails.len(), 1);
        let (only, _) = visible_paths(&c, &Visible::Only([s("losc")].into()));
        assert_eq!(
            only.iter().cloned().collect::<Vec<_>>(),
            vec![
                "data2/losc",
                "data2/losc/front",
                "project/losc",
                "project/losc/api",
                "project/losc/front"
            ]
        );
    }

    #[test]
    fn node_with_mismatching_server_is_unresolved() {
        let mut c = cat();
        let (p, mut n) = node("project/x/a", &["a"], None);
        n.server = "data2".into();
        c.nodes.insert(p, n);
        assert!(Resolver::new(&c).node("project/x/a").is_err());
    }
}
