//! Catalogue des permissions (DROITS-PERIMETRES.md §4) et profils génériques (§6.1).
//!
//! Le catalogue est la source de référence des rôles du client Keycloak du deployer : les noms techniques sont un contrat.

use std::collections::BTreeSet;
use std::fmt;

/// Une permission du catalogue. Les noms techniques (`as_str`) sont stables et servent de rôles Keycloak.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Permission {
    ApplicationsRead,
    ApplicationsOperate,
    AdminPipelines,
    ExecutionsRead,
    ExecutionsOperate,
    BackupsRead,
    BackupsOperate,
    AdminTraefik,
    DiagramRead,
    KeycloakRead,
    KeycloakOperate,
    KeycloakAdmin,
    ClustersRead,
    ClustersOperate,
    CoolifyLinksRead,
    CoolifyLinksWrite,
    ConfirmationsRead,
    ConfirmationsWrite,
    DockerImagesRead,
    DockerImagesOperate,
    CronsRead,
    CronsOperate,
    AccessManage,
}

/// Portée d'une permission : liée à un périmètre ou globale.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reach {
    Scoped,
    Global,
}

impl Permission {
    /// Catalogue complet, dans l'ordre de la section 4 (ordre figé : il alimente les golden tests).
    pub const ALL: [Permission; 23] = [
        Permission::ApplicationsRead,
        Permission::ApplicationsOperate,
        Permission::AdminPipelines,
        Permission::ExecutionsRead,
        Permission::ExecutionsOperate,
        Permission::BackupsRead,
        Permission::BackupsOperate,
        Permission::AdminTraefik,
        Permission::DiagramRead,
        Permission::KeycloakRead,
        Permission::KeycloakOperate,
        Permission::KeycloakAdmin,
        Permission::ClustersRead,
        Permission::ClustersOperate,
        Permission::CoolifyLinksRead,
        Permission::CoolifyLinksWrite,
        Permission::ConfirmationsRead,
        Permission::ConfirmationsWrite,
        Permission::DockerImagesRead,
        Permission::DockerImagesOperate,
        Permission::CronsRead,
        Permission::CronsOperate,
        Permission::AccessManage,
    ];

    pub fn as_str(self) -> &'static str {
        match self {
            Permission::ApplicationsRead => "applications.read",
            Permission::ApplicationsOperate => "applications.operate",
            Permission::AdminPipelines => "admin.pipelines",
            Permission::ExecutionsRead => "executions.read",
            Permission::ExecutionsOperate => "executions.operate",
            Permission::BackupsRead => "backups.read",
            Permission::BackupsOperate => "backups.operate",
            Permission::AdminTraefik => "admin.traefik",
            Permission::DiagramRead => "diagram.read",
            Permission::KeycloakRead => "keycloak.read",
            Permission::KeycloakOperate => "keycloak.operate",
            Permission::KeycloakAdmin => "keycloak.admin",
            Permission::ClustersRead => "clusters.read",
            Permission::ClustersOperate => "clusters.operate",
            Permission::CoolifyLinksRead => "coolify-links.read",
            Permission::CoolifyLinksWrite => "coolify-links.write",
            Permission::ConfirmationsRead => "confirmations.read",
            Permission::ConfirmationsWrite => "confirmations.write",
            Permission::DockerImagesRead => "docker-images.read",
            Permission::DockerImagesOperate => "docker-images.operate",
            Permission::CronsRead => "crons.read",
            Permission::CronsOperate => "crons.operate",
            Permission::AccessManage => "access.manage",
        }
    }

    /// Description destinée à l'administration (rôle Keycloak, interface de gestion des accès).
    pub fn description(self) -> &'static str {
        match self {
            Permission::ApplicationsRead => "Consulter les applications du périmètre",
            Permission::ApplicationsOperate => "Opérer les applications du périmètre",
            Permission::AdminPipelines => "Administration globale : pipelines",
            Permission::ExecutionsRead => "Consulter les exécutions du périmètre",
            Permission::ExecutionsOperate => "Opérer sur les exécutions du périmètre",
            Permission::BackupsRead => "Consulter les sauvegardes du périmètre",
            Permission::BackupsOperate => "Opérer les sauvegardes du périmètre",
            Permission::AdminTraefik => "Administration globale : Traefik",
            Permission::DiagramRead => "Consulter le diagramme du périmètre",
            Permission::KeycloakRead => "Consulter les clients Keycloak du périmètre",
            Permission::KeycloakOperate => "Opérer les clients Keycloak du périmètre",
            Permission::KeycloakAdmin => "Administrer les clients Keycloak du périmètre",
            Permission::ClustersRead => "Consulter les clusters du périmètre",
            Permission::ClustersOperate => "Opérer les clusters du périmètre",
            Permission::CoolifyLinksRead => "Consulter les liens Coolify (global)",
            Permission::CoolifyLinksWrite => "Modifier les liens Coolify (global)",
            Permission::ConfirmationsRead => "Consulter les confirmations (global)",
            Permission::ConfirmationsWrite => "Décider des confirmations (global)",
            Permission::DockerImagesRead => "Consulter les images Docker du périmètre",
            Permission::DockerImagesOperate => "Opérer les images Docker du périmètre",
            Permission::CronsRead => "Consulter les crons du périmètre",
            Permission::CronsOperate => "Opérer les crons du périmètre",
            Permission::AccessManage => "Gérer les groupes d'accès et leurs membres (global)",
        }
    }

    pub fn reach(self) -> Reach {
        match self {
            Permission::AdminPipelines
            | Permission::AdminTraefik
            | Permission::CoolifyLinksRead
            | Permission::CoolifyLinksWrite
            | Permission::ConfirmationsRead
            | Permission::ConfirmationsWrite
            | Permission::AccessManage => Reach::Global,
            _ => Reach::Scoped,
        }
    }

    /// Nom technique → permission. Insensible à rien : la correspondance est exacte.
    pub fn parse(name: &str) -> Option<Permission> {
        Permission::ALL.into_iter().find(|p| p.as_str() == name)
    }

    /// Permissions directement impliquées (`operate` ⇒ `read` de la même section ; `admin` ⇒ `operate`).
    fn implied(self) -> &'static [Permission] {
        match self {
            Permission::ApplicationsOperate => &[Permission::ApplicationsRead],
            Permission::ExecutionsOperate => &[Permission::ExecutionsRead],
            Permission::BackupsOperate => &[Permission::BackupsRead],
            Permission::KeycloakOperate => &[Permission::KeycloakRead],
            Permission::KeycloakAdmin => &[Permission::KeycloakOperate],
            Permission::ClustersOperate => &[Permission::ClustersRead],
            Permission::CoolifyLinksWrite => &[Permission::CoolifyLinksRead],
            Permission::ConfirmationsWrite => &[Permission::ConfirmationsRead],
            Permission::DockerImagesOperate => &[Permission::DockerImagesRead],
            Permission::CronsOperate => &[Permission::CronsRead],
            _ => &[],
        }
    }

    /// Fermeture par implication (la permission elle-même comprise).
    pub fn closure(self) -> BTreeSet<Permission> {
        let mut out = BTreeSet::new();
        let mut todo = vec![self];
        while let Some(p) = todo.pop() {
            if out.insert(p) {
                todo.extend_from_slice(p.implied());
            }
        }
        out
    }
}

impl fmt::Display for Permission {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Fermeture par implication d'un ensemble de permissions.
pub fn expand(perms: impl IntoIterator<Item = Permission>) -> BTreeSet<Permission> {
    perms.into_iter().flat_map(Permission::closure).collect()
}

/// Profil générique (§6.1). Un profil n'accorde aucun périmètre à lui seul.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Profile {
    Reader,
    Operator,
}

impl Profile {
    pub const ALL: [Profile; 2] = [Profile::Reader, Profile::Operator];

    pub fn label(self) -> &'static str {
        match self {
            Profile::Reader => "Lecteur",
            Profile::Operator => "Opérateur",
        }
    }

    /// Identifiant technique stable (utilisé pour reconnaître les groupes génériques).
    pub fn key(self) -> &'static str {
        match self {
            Profile::Reader => "lecteur",
            Profile::Operator => "operateur",
        }
    }

    pub fn from_key(key: &str) -> Option<Profile> {
        Profile::ALL.into_iter().find(|p| p.key() == key)
    }

    /// Permissions du profil, implications comprises. Jamais de droit global ; pas d'écriture Keycloak.
    pub fn permissions(self) -> BTreeSet<Permission> {
        let reads = Permission::ALL
            .into_iter()
            .filter(|p| p.reach() == Reach::Scoped && p.as_str().ends_with(".read"));
        let mut set: BTreeSet<Permission> = reads.collect();
        if self == Profile::Operator {
            set.extend(expand([
                Permission::ApplicationsOperate,
                Permission::ExecutionsOperate,
                Permission::BackupsOperate,
                Permission::CronsOperate,
                Permission::DockerImagesOperate,
                Permission::ClustersOperate,
            ]));
        }
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_unique_and_roundtrip() {
        let names: BTreeSet<_> = Permission::ALL.iter().map(|p| p.as_str()).collect();
        assert_eq!(names.len(), Permission::ALL.len());
        for p in Permission::ALL {
            assert_eq!(Permission::parse(p.as_str()), Some(p));
            assert!(!p.description().is_empty());
        }
        assert_eq!(Permission::parse("Applications.Read"), None);
        assert_eq!(Permission::parse("applications.read "), None);
        assert_eq!(Permission::parse(""), None);
    }

    #[test]
    fn operate_implies_read_and_admin_implies_both() {
        let c = Permission::KeycloakAdmin.closure();
        assert!(c.contains(&Permission::KeycloakOperate) && c.contains(&Permission::KeycloakRead));
        let c = Permission::BackupsOperate.closure();
        assert!(c.contains(&Permission::BackupsRead));
        // Pas d'implication croisée entre sections ni descendante.
        assert!(!c.contains(&Permission::ApplicationsRead));
        assert!(!Permission::BackupsRead
            .closure()
            .contains(&Permission::BackupsOperate));
    }

    #[test]
    fn reader_has_only_scoped_reads() {
        let r = Profile::Reader.permissions();
        assert!(r.iter().all(|p| p.reach() == Reach::Scoped));
        assert!(r.iter().all(|p| p.as_str().ends_with(".read")));
        assert!(r.contains(&Permission::DiagramRead) && r.contains(&Permission::KeycloakRead));
        assert!(!r.contains(&Permission::BackupsOperate));
    }

    #[test]
    fn operator_adds_common_actions_only() {
        let o = Profile::Operator.permissions();
        assert!(Profile::Reader.permissions().is_subset(&o));
        for p in [
            Permission::ApplicationsOperate,
            Permission::ExecutionsOperate,
            Permission::BackupsOperate,
            Permission::CronsOperate,
            Permission::DockerImagesOperate,
            Permission::ClustersOperate,
        ] {
            assert!(o.contains(&p), "{p}");
        }
        for p in [Permission::KeycloakOperate, Permission::KeycloakAdmin] {
            assert!(!o.contains(&p), "{p}");
        }
        assert!(o.iter().all(|p| p.reach() == Reach::Scoped));
        assert!(!o.contains(&Permission::AccessManage));
    }

    #[test]
    fn global_permissions_are_the_expected_ones() {
        let g: Vec<_> = Permission::ALL
            .into_iter()
            .filter(|p| p.reach() == Reach::Global)
            .map(Permission::as_str)
            .collect();
        assert_eq!(
            g,
            [
                "admin.pipelines",
                "admin.traefik",
                "coolify-links.read",
                "coolify-links.write",
                "confirmations.read",
                "confirmations.write",
                "access.manage"
            ]
        );
    }

    #[test]
    fn profile_keys_roundtrip() {
        for p in Profile::ALL {
            assert_eq!(Profile::from_key(p.key()), Some(p));
        }
        assert_eq!(Profile::from_key("admin"), None);
    }
}
