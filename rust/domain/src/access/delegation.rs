//! Règles de délégation de la gestion des accès (DROITS-PERIMETRES.md §6.2, §6.4) : anti-escalade et interdiction de se
//! modifier soi-même. Pur : la décision porte sur des types du domaine, jamais sur des appels Keycloak.
//!
//! Décisions de conception (spec §10, valeur la plus sûre) :
//! - L'interface ne gère que des **groupes périmétrés**. Les groupes de droits globaux (pipelines, Traefik, liens Coolify,
//!   confirmations, gestion des accès) sont administrés directement dans Keycloak : jamais délégués par le deployer.
//! - Créer ou modifier un groupe sur le périmètre `tous` exige que l'acteur le détienne lui-même pour chaque permission.
//! - Un acteur n'accorde que des permissions qu'il détient déjà sur le périmètre cible (anti-escalade).
//! - Aucune modification directe ou indirecte de ses propres accès : pas de modification d'un groupe dont l'acteur est
//!   membre, pas d'ajout ni de retrait de lui-même, pas de suppression d'un tel groupe.

use super::grants::AccessGrants;
use super::permission::{expand, Permission, Reach};
use super::scope::Scope;
use chrono::{DateTime, Utc};
use std::collections::BTreeSet;

/// Un groupe de droits géré par l'interface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedGroup {
    /// Identifiant technique stable (jamais le nom d'affichage).
    pub id: String,
    pub name: String,
    pub scope: Scope,
    pub permissions: BTreeSet<Permission>,
    /// Sujets OIDC des membres.
    pub members: BTreeSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    Create {
        name: String,
        scope: Scope,
        permissions: BTreeSet<Permission>,
    },
    /// Modification du nom, du périmètre ou des permissions (les champs `None` sont inchangés).
    Update {
        id: String,
        name: Option<String>,
        scope: Option<Scope>,
        permissions: Option<BTreeSet<Permission>>,
    },
    Delete {
        id: String,
    },
    AddMember {
        id: String,
        subject: String,
    },
    RemoveMember {
        id: String,
        subject: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    NotAllowed,
    Expired,
    UnknownGroup,
    InvalidName(String),
    DuplicateName,
    /// Permission globale ou `access.manage` : hors du domaine délégué.
    GlobalPermissionNotDelegable(Permission),
    /// L'acteur ne détient pas cette permission sur ce périmètre.
    Escalation {
        permission: Permission,
        scope: String,
    },
    /// Modification de ses propres accès, directe ou par un groupe dont il est membre.
    SelfModification,
    EmptyPermissions,
}

/// Effet d'une modification, à afficher avant confirmation et à auditer.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Effect {
    /// Nombre de membres dont les droits changent.
    pub affected_members: usize,
}

/// Nom d'un groupe périmétré : `Deployer | <périmètre> - <type de droits>` (préfixe et périmètre forcés, type libre).
pub fn validate_scoped_name(raw: &str, scope: &Scope) -> Result<String, Refusal> {
    let n = validate_name(raw)?;
    if super::defaults::scoped_kind(&n, scope.as_str()).is_none() {
        return Err(Refusal::InvalidName(format!(
            "le nom doit suivre « Deployer | {} - <type de droits> »",
            scope.as_str()
        )));
    }
    Ok(n)
}

pub fn validate_name(raw: &str) -> Result<String, Refusal> {
    let n = raw.trim();
    let len = n.chars().count();
    if !(3..=80).contains(&len) || n.chars().any(char::is_control) {
        return Err(Refusal::InvalidName(
            "3 à 80 caractères, sans caractère de contrôle".into(),
        ));
    }
    Ok(n.to_string())
}

fn holds(actor: &AccessGrants, p: Permission, scope: &Scope, now: DateTime<Utc>) -> bool {
    match scope {
        Scope::All => actor.visible(p, now) == super::grants::Visible::AllResolved,
        Scope::Stack(n) => match actor.visible(p, now) {
            super::grants::Visible::AllResolved => true,
            super::grants::Visible::Only(set) => set.contains(n),
        },
    }
}

fn check_grantable(
    actor: &AccessGrants,
    perms: &BTreeSet<Permission>,
    scope: &Scope,
    now: DateTime<Utc>,
) -> Result<(), Refusal> {
    if perms.is_empty() {
        return Err(Refusal::EmptyPermissions);
    }
    for p in perms {
        if p.reach() == Reach::Global {
            return Err(Refusal::GlobalPermissionNotDelegable(*p));
        }
        if !holds(actor, *p, scope, now) {
            return Err(Refusal::Escalation {
                permission: *p,
                scope: scope.as_str().to_string(),
            });
        }
    }
    Ok(())
}

/// Décide d'une modification. `groups` : tous les groupes gérés (pour les doublons de nom et l'appartenance de l'acteur).
pub fn decide(
    actor: &AccessGrants,
    actor_subject: &str,
    groups: &[ManagedGroup],
    change: &Change,
    now: DateTime<Utc>,
) -> Result<Effect, Refusal> {
    if !actor.is_fresh(now) {
        return Err(Refusal::Expired);
    }
    if !actor
        .check_global(Permission::AccessManage, now)
        .is_allowed()
    {
        return Err(Refusal::NotAllowed);
    }
    let find = |id: &str| {
        groups
            .iter()
            .find(|g| g.id == id)
            .ok_or(Refusal::UnknownGroup)
    };
    let name_taken = |name: &str, except: Option<&str>| {
        groups
            .iter()
            .any(|g| Some(g.id.as_str()) != except && g.name.to_lowercase() == name.to_lowercase())
    };
    match change {
        Change::Create {
            name,
            scope,
            permissions,
        } => {
            let name = validate_scoped_name(name, scope)?;
            if name_taken(&name, None) {
                return Err(Refusal::DuplicateName);
            }
            check_grantable(actor, &expand(permissions.iter().copied()), scope, now)?;
            Ok(Effect::default())
        }
        Change::Update {
            id,
            name,
            scope,
            permissions,
        } => {
            let g = find(id)?;
            if g.members.contains(actor_subject) {
                return Err(Refusal::SelfModification);
            }
            let new_scope = scope.clone().unwrap_or_else(|| g.scope.clone());
            // Le nom final suit toujours la convention pour le périmètre final : changer de périmètre exige donc de renommer.
            if name.is_some() || scope.is_some() {
                let n = validate_scoped_name(name.as_deref().unwrap_or(&g.name), &new_scope)?;
                if name_taken(&n, Some(id)) {
                    return Err(Refusal::DuplicateName);
                }
            }
            // Anciens et nouveaux droits doivent tous deux être maîtrisés : on ne retire pas non plus ce qu'on ne détient pas.
            let new_perms = permissions
                .clone()
                .map(expand)
                .unwrap_or_else(|| g.permissions.clone());
            check_grantable(actor, &g.permissions, &g.scope, now)?;
            check_grantable(actor, &new_perms, &new_scope, now)?;
            let rights_change = scope.is_some() || permissions.is_some();
            Ok(Effect {
                affected_members: if rights_change { g.members.len() } else { 0 },
            })
        }
        Change::Delete { id } => {
            let g = find(id)?;
            if g.members.contains(actor_subject) {
                return Err(Refusal::SelfModification);
            }
            check_grantable(actor, &g.permissions, &g.scope, now)?;
            Ok(Effect {
                affected_members: g.members.len(),
            })
        }
        Change::AddMember { id, subject } | Change::RemoveMember { id, subject } => {
            let g = find(id)?;
            if subject == actor_subject || g.members.contains(actor_subject) {
                return Err(Refusal::SelfModification);
            }
            check_grantable(actor, &g.permissions, &g.scope, now)?;
            Ok(Effect {
                affected_members: 1,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::claim::{GrantScope, GroupGrant};
    use chrono::Duration;

    fn now() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }
    fn scope(s: &str) -> Scope {
        Scope::parse(s).unwrap()
    }
    fn perms(p: &[Permission]) -> BTreeSet<Permission> {
        p.iter().copied().collect()
    }
    /// Acteur : `access.manage` + droits donnés par périmètre.
    fn actor(rights: &[(&str, &[Permission])]) -> AccessGrants {
        let mut groups = vec![GroupGrant {
            id: "g".into(),
            name: "g".into(),
            scope: GrantScope::Global,
            permissions: perms(&[Permission::AccessManage]),
        }];
        for (s, p) in rights {
            groups.push(GroupGrant {
                id: s.to_string(),
                name: s.to_string(),
                scope: GrantScope::Scoped(scope(s)),
                permissions: expand(p.iter().copied()),
            });
        }
        AccessGrants::from_groups(&groups, now() + Duration::minutes(5))
    }
    fn group(id: &str, name: &str, s: &str, p: &[Permission], members: &[&str]) -> ManagedGroup {
        ManagedGroup {
            id: id.into(),
            name: format!("Deployer | {s} - {name}"),
            scope: scope(s),
            permissions: expand(p.iter().copied()),
            members: members.iter().map(|m| m.to_string()).collect(),
        }
    }
    fn create(name: &str, s: &str, p: &[Permission]) -> Change {
        Change::Create {
            name: name.into(),
            scope: scope(s),
            permissions: perms(p),
        }
    }

    #[test]
    fn access_manage_is_required_and_not_implied_by_scoped_rights() {
        let a = AccessGrants::from_groups(
            &[GroupGrant {
                id: "x".into(),
                name: "x".into(),
                scope: GrantScope::Scoped(Scope::All),
                permissions: expand([Permission::BackupsOperate]),
            }],
            now() + Duration::minutes(5),
        );
        assert_eq!(
            decide(
                &a,
                "u",
                &[],
                &create(
                    "Deployer | losc - LOSC - Sauvegardes",
                    "losc",
                    &[Permission::BackupsRead]
                ),
                now()
            ),
            Err(Refusal::NotAllowed)
        );
    }

    #[test]
    fn creation_is_limited_to_rights_the_actor_holds_on_that_scope() {
        let a = actor(&[("losc", &[Permission::BackupsOperate])]);
        assert!(decide(
            &a,
            "u",
            &[],
            &create(
                "Deployer | losc - LOSC - Sauvegardes",
                "losc",
                &[Permission::BackupsOperate]
            ),
            now()
        )
        .is_ok());
        assert!(
            decide(
                &a,
                "u",
                &[],
                &create(
                    "Deployer | losc - LOSC - Sauvegardes",
                    "losc",
                    &[Permission::BackupsRead]
                ),
                now()
            )
            .is_ok(),
            "lecture impliquée"
        );
        assert!(matches!(
            decide(
                &a,
                "u",
                &[],
                &create(
                    "Deployer | losc - LOSC - Apps",
                    "losc",
                    &[Permission::ApplicationsRead]
                ),
                now()
            ),
            Err(Refusal::Escalation { .. })
        ));
        assert!(matches!(
            decide(
                &a,
                "u",
                &[],
                &create(
                    "Deployer | rcl - RCL - Sauvegardes",
                    "rcl",
                    &[Permission::BackupsRead]
                ),
                now()
            ),
            Err(Refusal::Escalation { .. })
        ));
        assert!(
            matches!(
                decide(
                    &a,
                    "u",
                    &[],
                    &create(
                        "Deployer | tous - Tous - Sauvegardes",
                        "tous",
                        &[Permission::BackupsRead]
                    ),
                    now()
                ),
                Err(Refusal::Escalation { .. })
            ),
            "`tous` exige de le détenir"
        );
        // l'implication est comptée : accorder `operate` exige de détenir `operate`, pas seulement `read`
        let reader = actor(&[("losc", &[Permission::BackupsRead])]);
        assert!(matches!(
            decide(
                &reader,
                "u",
                &[],
                &create(
                    "Deployer | losc - LOSC - X",
                    "losc",
                    &[Permission::BackupsOperate]
                ),
                now()
            ),
            Err(Refusal::Escalation { .. })
        ));
    }

    #[test]
    fn all_scope_holder_may_delegate_all_scope() {
        let a = actor(&[("tous", &[Permission::BackupsOperate])]);
        assert!(decide(
            &a,
            "u",
            &[],
            &create(
                "Deployer | tous - Tous - Sauvegardes",
                "tous",
                &[Permission::BackupsRead]
            ),
            now()
        )
        .is_ok());
        assert!(decide(
            &a,
            "u",
            &[],
            &create(
                "Deployer | losc - LOSC - Sauvegardes",
                "losc",
                &[Permission::BackupsOperate]
            ),
            now()
        )
        .is_ok());
    }

    #[test]
    fn global_permissions_and_empty_groups_are_not_delegable() {
        let a = actor(&[("tous", &[Permission::BackupsOperate])]);
        for p in [
            Permission::AccessManage,
            Permission::AdminPipelines,
            Permission::CoolifyLinksRead,
        ] {
            assert!(matches!(
                decide(
                    &a,
                    "u",
                    &[],
                    &create("Deployer | losc - Nom valide", "losc", &[p]),
                    now()
                ),
                Err(Refusal::GlobalPermissionNotDelegable(_))
            ));
        }
        assert_eq!(
            decide(
                &a,
                "u",
                &[],
                &create("Deployer | losc - Nom valide", "losc", &[]),
                now()
            ),
            Err(Refusal::EmptyPermissions)
        );
    }

    #[test]
    fn names_are_explicit_and_unique_ignoring_case() {
        let a = actor(&[("tous", &[Permission::BackupsOperate])]);
        let existing = [group(
            "g1",
            "LOSC - Sauvegardes",
            "losc",
            &[Permission::BackupsRead],
            &[],
        )];
        for bad in ["", "  ", "ab", "x\ny\nz", &"n".repeat(81)] {
            assert!(
                matches!(
                    decide(
                        &a,
                        "u",
                        &existing,
                        &create(bad, "losc", &[Permission::BackupsRead]),
                        now()
                    ),
                    Err(Refusal::InvalidName(_))
                ),
                "{bad:?}"
            );
        }
        assert_eq!(
            decide(
                &a,
                "u",
                &existing,
                &create(
                    "Deployer | losc - losc - sauvegardes",
                    "losc",
                    &[Permission::BackupsRead]
                ),
                now()
            ),
            Err(Refusal::DuplicateName)
        );
        assert!(decide(
            &a,
            "u",
            &existing,
            &Change::Update {
                id: "g1".into(),
                name: Some("Deployer | losc - Sauvegardes".into()),
                scope: None,
                permissions: None
            },
            now()
        )
        .is_ok());
    }

    #[test]
    fn nobody_modifies_their_own_accesses_directly_or_through_a_group() {
        let a = actor(&[("tous", &[Permission::BackupsOperate])]);
        let g = group(
            "g1",
            "LOSC - Sauvegardes",
            "losc",
            &[Permission::BackupsRead],
            &["moi", "autre"],
        );
        let gs = [g];
        let upd = Change::Update {
            id: "g1".into(),
            name: None,
            scope: None,
            permissions: Some(perms(&[Permission::BackupsOperate])),
        };
        assert_eq!(
            decide(&a, "moi", &gs, &upd, now()),
            Err(Refusal::SelfModification)
        );
        assert_eq!(
            decide(&a, "moi", &gs, &Change::Delete { id: "g1".into() }, now()),
            Err(Refusal::SelfModification)
        );
        assert_eq!(
            decide(
                &a,
                "moi",
                &gs,
                &Change::AddMember {
                    id: "g1".into(),
                    subject: "x".into()
                },
                now()
            ),
            Err(Refusal::SelfModification)
        );
        let other = [group(
            "g2",
            "RCL - Sauvegardes",
            "rcl",
            &[Permission::BackupsRead],
            &["autre"],
        )];
        assert_eq!(
            decide(
                &a,
                "moi",
                &other,
                &Change::AddMember {
                    id: "g2".into(),
                    subject: "moi".into()
                },
                now()
            ),
            Err(Refusal::SelfModification)
        );
        assert_eq!(
            decide(
                &a,
                "moi",
                &other,
                &Change::RemoveMember {
                    id: "g2".into(),
                    subject: "moi".into()
                },
                now()
            ),
            Err(Refusal::SelfModification)
        );
        assert_eq!(
            decide(
                &a,
                "moi",
                &other,
                &Change::AddMember {
                    id: "g2".into(),
                    subject: "x".into()
                },
                now()
            ),
            Ok(Effect {
                affected_members: 1
            })
        );
    }

    #[test]
    fn rights_changes_report_every_affected_member_and_never_exceed_the_actor() {
        let a = actor(&[("losc", &[Permission::BackupsOperate])]);
        let gs = [group(
            "g1",
            "LOSC - Sauvegardes",
            "losc",
            &[Permission::BackupsRead],
            &["a", "b", "c"],
        )];
        let up = Change::Update {
            id: "g1".into(),
            name: None,
            scope: None,
            permissions: Some(perms(&[Permission::BackupsOperate])),
        };
        assert_eq!(
            decide(&a, "moi", &gs, &up, now()),
            Ok(Effect {
                affected_members: 3
            })
        );
        let rename = Change::Update {
            id: "g1".into(),
            name: Some("Deployer | losc - Nouveau nom".into()),
            scope: None,
            permissions: None,
        };
        assert_eq!(
            decide(&a, "moi", &gs, &rename, now()),
            Ok(Effect {
                affected_members: 0
            })
        );
        let to_rcl = Change::Update {
            id: "g1".into(),
            name: Some("Deployer | rcl - Sauvegardes".into()),
            scope: Some(scope("rcl")),
            permissions: None,
        };
        // changer de périmètre sans renommer est refusé : le nom suivrait l'ancien périmètre
        let to_rcl_unnamed = Change::Update {
            id: "g1".into(),
            name: None,
            scope: Some(scope("rcl")),
            permissions: None,
        };
        assert!(matches!(
            decide(&a, "moi", &gs, &to_rcl_unnamed, now()),
            Err(Refusal::InvalidName(_))
        ));
        assert!(matches!(
            decide(&a, "moi", &gs, &to_rcl, now()),
            Err(Refusal::Escalation { .. })
        ));
        // un groupe que l'acteur ne maîtrise pas ne peut pas être modifié ni supprimé
        let foreign = [group(
            "g9",
            "RCL - Apps",
            "rcl",
            &[Permission::ApplicationsOperate],
            &["z"],
        )];
        assert!(matches!(
            decide(
                &a,
                "moi",
                &foreign,
                &Change::Delete { id: "g9".into() },
                now()
            ),
            Err(Refusal::Escalation { .. })
        ));
        assert_eq!(
            decide(
                &a,
                "moi",
                &gs,
                &Change::Delete {
                    id: "inconnu".into()
                },
                now()
            ),
            Err(Refusal::UnknownGroup)
        );
    }

    #[test]
    fn expired_rights_authorize_nothing() {
        let a = actor(&[("tous", &[Permission::BackupsOperate])]);
        assert_eq!(
            decide(
                &a,
                "u",
                &[],
                &create(
                    "Deployer | losc - Nom valide",
                    "losc",
                    &[Permission::BackupsRead]
                ),
                now() + Duration::minutes(6)
            ),
            Err(Refusal::Expired)
        );
    }
}
