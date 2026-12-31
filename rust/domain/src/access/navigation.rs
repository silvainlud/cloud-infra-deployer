//! Entrées de navigation de l'interface et droit qui les ouvre : source unique pour le menu (aide visuelle ; le serveur décide
//! toujours de chaque requête). Une entrée est visible avec son droit de lecture ; `agir` indique le droit d'action.

use super::permission::Permission;
use std::collections::BTreeSet;

/// (identifiant = chemin sans `/`, droit de visibilité, droit d'action).
pub const ENTRIES: [(&str, Permission, Option<Permission>); 12] = [
    (
        "applications",
        Permission::ApplicationsRead,
        Some(Permission::ApplicationsOperate),
    ),
    (
        "pipelines",
        Permission::AdminPipelines,
        Some(Permission::AdminPipelines),
    ),
    (
        "executions",
        Permission::ExecutionsRead,
        Some(Permission::ExecutionsOperate),
    ),
    (
        "sauvegardes",
        Permission::BackupsRead,
        Some(Permission::BackupsOperate),
    ),
    (
        "traefik",
        Permission::AdminTraefik,
        Some(Permission::AdminTraefik),
    ),
    (
        "crons",
        Permission::CronsRead,
        Some(Permission::CronsOperate),
    ),
    ("diagramme", Permission::DiagramRead, None),
    (
        "keycloak",
        Permission::KeycloakRead,
        Some(Permission::KeycloakOperate),
    ),
    (
        "clusters",
        Permission::ClustersRead,
        Some(Permission::ClustersOperate),
    ),
    (
        "liens-coolify",
        Permission::CoolifyLinksRead,
        Some(Permission::CoolifyLinksWrite),
    ),
    (
        "images-docker",
        Permission::DockerImagesRead,
        Some(Permission::DockerImagesOperate),
    ),
    (
        "confirmations",
        Permission::ConfirmationsRead,
        Some(Permission::ConfirmationsWrite),
    ),
];

/// Gestion des accès (entrée à part : seulement avec `access.manage`).
pub const ACCESS_ENTRY: &str = "acces";

/// Entrées visibles `(id, agir)` pour l'ensemble de permissions effectives (toutes portées confondues).
pub fn menu(effective: &BTreeSet<Permission>) -> Vec<(&'static str, bool)> {
    let mut out: Vec<(&'static str, bool)> = ENTRIES
        .iter()
        .filter(|(_, see, _)| effective.contains(see))
        .map(|(id, _, act)| (*id, act.is_some_and(|a| effective.contains(&a))))
        .collect();
    if effective.contains(&Permission::AccessManage) {
        out.push((ACCESS_ENTRY, true));
    }
    out
}

/// Rôle d'affichage dérivé des droits effectifs (modèle périmétré) : `operator` si au moins une action est permise, `viewer` si une
/// entrée de menu est visible, sinon `None`. Aide visuelle pour l'interface ; jamais une autorisation.
pub fn derived_role(effective: &BTreeSet<Permission>) -> Option<&'static str> {
    let m = menu(effective);
    if m.iter().any(|(_, agir)| *agir) {
        Some("operator")
    } else if m.is_empty() {
        None
    } else {
        Some("viewer")
    }
}

/// Niveau d'affichage de la pastille de profil (modèle périmétré), calculé sur les permissions effectives : `administrateur` (tout le
/// catalogue, ou `access.manage`), `operateur` / `lecteur` (exactement les ensembles des groupes par défaut), `personnalise` (tout autre
/// ensemble ; `niveau_max` donne alors le plus haut niveau détenu), `aucun`. Aide visuelle : jamais une autorisation.
pub fn display_level(
    effective: &BTreeSet<Permission>,
) -> (&'static str, &'static str, &'static str) {
    use crate::access::defaults::default_groups;
    let highest = if Permission::ALL.iter().all(|p| effective.contains(p))
        || effective.contains(&Permission::AccessManage)
    {
        "administrateur"
    } else if menu(effective).iter().any(|(_, agir)| *agir) {
        "operateur"
    } else if menu(effective).is_empty() {
        "aucun"
    } else {
        "lecteur"
    };
    let exact = |key: &str| {
        default_groups()
            .into_iter()
            .find(|g| g.key == key)
            .is_some_and(|g| &g.permissions == effective)
    };
    let niveau = if highest == "aucun" {
        "aucun"
    } else if highest == "administrateur" && Permission::ALL.iter().all(|p| effective.contains(p)) {
        "administrateur"
    } else if exact("operator") {
        "operateur"
    } else if exact("viewer") {
        "lecteur"
    } else {
        "personnalise"
    };
    (
        niveau,
        highest,
        match niveau {
            "administrateur" => "Administrateur",
            "operateur" => "Opérateur",
            "lecteur" => "Lecteur",
            "aucun" => "Aucun droit",
            _ => "Personnalisé",
        },
    )
}

/// Ancien modèle (rôle unique) : le lecteur voit tout sauf les accès, l'opérateur agit partout, sans rôle rien.
pub fn legacy_permissions(role: Option<&str>) -> BTreeSet<Permission> {
    match role {
        Some("operator") => Permission::ALL
            .into_iter()
            .filter(|p| *p != Permission::AccessManage)
            .collect(),
        Some("viewer") => Permission::ALL
            .into_iter()
            .filter(|p| {
                p.as_str().ends_with(".read")
                    || matches!(p, Permission::AdminPipelines | Permission::AdminTraefik)
            })
            .collect(),
        _ => BTreeSet::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::defaults::default_groups;

    fn ids(p: &BTreeSet<Permission>) -> Vec<&'static str> {
        menu(p).into_iter().map(|(i, _)| i).collect()
    }

    #[test]
    fn default_groups_and_legacy_roles_give_the_expected_menu() {
        let g = default_groups();
        let set = |k: &str| {
            g.iter()
                .find(|d| d.key == k)
                .unwrap()
                .permissions
                .iter()
                .copied()
                .collect::<BTreeSet<_>>()
        };
        let viewer = menu(&set("viewer"));
        assert!(viewer.iter().all(|(_, agir)| !agir) && !viewer.iter().any(|(i, _)| *i == "acces"));
        assert!(
            !ids(&set("viewer")).contains(&"pipelines")
                && !ids(&set("viewer")).contains(&"traefik")
        );
        assert!(ids(&set("viewer")).contains(&"applications"));
        let operator = menu(&set("operator"));
        assert!(
            operator.contains(&("applications", true)) && operator.contains(&("keycloak", false))
        );
        let admin = menu(&set("administrator"));
        assert!(
            admin.contains(&("acces", true))
                && admin.contains(&("traefik", true))
                && admin.len() == 13
        );
        assert!(menu(&BTreeSet::new()).is_empty());
        assert!(ids(&legacy_permissions(Some("viewer"))).contains(&"traefik"));
        assert!(!ids(&legacy_permissions(Some("operator"))).contains(&"acces"));
        assert!(legacy_permissions(None).is_empty());
    }

    #[test]
    fn every_entry_permission_is_in_the_catalogue() {
        for (_, see, act) in ENTRIES {
            assert!(
                Permission::ALL.contains(&see)
                    && act.map_or(true, |a| Permission::ALL.contains(&a))
            );
        }
    }
}
