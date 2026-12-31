//! Groupes par défaut du deployer et convention de nom des groupes (DROITS-PERIMETRES.md §6.1).
//!
//! Trois groupes **universels** (sans périmètre déclaré : ils couvrent tous les périmètres, marquage explicite
//! `deployer_universel=true` côté Keycloak, jamais déduit d'un attribut absent) portent chacun leurs droits seuls :
//! - `Deployer | Viewer` : toutes les lectures (`*.read`, périmétrées et globales) ;
//! - `Deployer | Operator` : Viewer + les actions courantes (`*.operate` hors Keycloak) ;
//! - `Deployer | Administrator` : tout le catalogue (Operator + `keycloak.operate|admin`, `admin.*`, `coolify-links.write`,
//!   `confirmations.write`, `access.manage`).
//!
//! Noms : `Deployer | <type>` (universel) et `Deployer | <périmètre> - <type>` (groupe périmétré personnalisé).

use super::permission::{expand, Permission};
use std::collections::BTreeSet;

pub const PREFIX: &str = "Deployer | ";
/// Attribut de groupe : identifiant technique stable d'un groupe par défaut (indépendant du nom d'affichage).
pub const ATTR_DEFAULT: &str = "deployer_default";
/// Attribut de groupe : marquage explicite « couvre tous les périmètres ».
pub const ATTR_UNIVERSAL: &str = "deployer_universel";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DefaultGroup {
    /// Identifiant technique stable (`viewer`, `operator`, `administrator`).
    pub key: &'static str,
    pub name: String,
    pub permissions: BTreeSet<Permission>,
}

fn reads() -> BTreeSet<Permission> {
    Permission::ALL
        .into_iter()
        .filter(|p| p.as_str().ends_with(".read"))
        .collect()
}

fn operator() -> BTreeSet<Permission> {
    let mut set = reads();
    set.extend(expand([
        Permission::ApplicationsOperate,
        Permission::ExecutionsOperate,
        Permission::BackupsOperate,
        Permission::CronsOperate,
        Permission::DockerImagesOperate,
        Permission::ClustersOperate,
    ]));
    set
}

/// Les trois groupes par défaut, dans l'ordre Viewer, Operator, Administrator.
pub fn default_groups() -> Vec<DefaultGroup> {
    vec![
        DefaultGroup {
            key: "viewer",
            name: universal_name("Viewer"),
            permissions: reads(),
        },
        DefaultGroup {
            key: "operator",
            name: universal_name("Operator"),
            permissions: operator(),
        },
        DefaultGroup {
            key: "administrator",
            name: universal_name("Administrator"),
            permissions: Permission::ALL.into_iter().collect(),
        },
    ]
}

/// `Deployer | <type>`.
pub fn universal_name(kind: &str) -> String {
    format!("{PREFIX}{kind}")
}

/// `Deployer | <périmètre> - <type>`.
pub fn scoped_name(scope: &str, kind: &str) -> String {
    format!("{PREFIX}{scope} - {}", kind.trim())
}

/// Type de droits d'un nom `Deployer | <périmètre> - <type>` du périmètre donné, sinon `None`.
pub fn scoped_kind<'a>(name: &'a str, scope: &str) -> Option<&'a str> {
    let rest = name.strip_prefix(PREFIX)?.strip_prefix(scope)?;
    let kind = rest.strip_prefix(" - ")?;
    (!kind.trim().is_empty()).then_some(kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_universal_groups_with_exact_names() {
        let g = default_groups();
        let names: Vec<&str> = g.iter().map(|g| g.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Deployer | Viewer",
                "Deployer | Operator",
                "Deployer | Administrator"
            ]
        );
        let keys: Vec<&str> = g.iter().map(|g| g.key).collect();
        assert_eq!(keys, ["viewer", "operator", "administrator"]);
    }

    #[test]
    fn each_group_carries_its_rights_alone_and_they_nest() {
        let g = default_groups();
        let (v, o, a) = (&g[0].permissions, &g[1].permissions, &g[2].permissions);
        assert!(v.is_subset(o) && o.is_subset(a));
        assert!(v.iter().all(|p| p.as_str().ends_with(".read")));
        assert!(v.contains(&Permission::CoolifyLinksRead) && v.contains(&Permission::DiagramRead));
        assert!(
            o.contains(&Permission::ApplicationsOperate) && o.contains(&Permission::BackupsOperate)
        );
        // L'opérateur n'écrit pas dans Keycloak, ne gère pas les accès, n'administre rien de global.
        for p in [
            Permission::KeycloakOperate,
            Permission::KeycloakAdmin,
            Permission::AccessManage,
            Permission::AdminPipelines,
            Permission::AdminTraefik,
            Permission::CoolifyLinksWrite,
            Permission::ConfirmationsWrite,
        ] {
            assert!(!o.contains(&p), "{p:?}");
            assert!(a.contains(&p), "{p:?}");
        }
        assert_eq!(a.len(), Permission::ALL.len());
        // Aucune permission implicite manquante : chaque groupe est stable par fermeture.
        for set in [v, o, a] {
            assert_eq!(&expand(set.iter().copied()), set);
        }
    }

    #[test]
    fn scoped_names_roundtrip() {
        assert_eq!(
            scoped_name("losc", " Opérateurs "),
            "Deployer | losc - Opérateurs"
        );
        assert_eq!(
            scoped_kind("Deployer | losc - Opérateurs", "losc"),
            Some("Opérateurs")
        );
        assert_eq!(scoped_kind("Deployer | losc - Opérateurs", "rcl"), None);
        assert_eq!(scoped_kind("Deployer | losc - ", "losc"), None);
        assert_eq!(scoped_kind("LOSC - Opérateurs", "losc"), None);
        assert_eq!(scoped_kind("Deployer | Viewer", "Viewer"), None);
    }
}
