//! Instantané de droits d'un utilisateur et règle de décision (§3.3, §7).
//!
//! Décision pour une action périmétrée : instantané non expiré ET permission affectée sur **chaque** périmètre de
//! l'impact résolu ET garde-fous propres à l'action (hors de ce module). Impact non résolu ou vide : refus.

use super::claim::{aggregate, parse_claim, ClaimError, GroupGrant, ParsedClaim};
use super::permission::{Permission, Reach};
use super::scope::{Impact, Scope, StackName};
use chrono::{DateTime, Utc};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DenyReason {
    /// Instantané expiré : aucun droit ne survit à l'échéance du jeton.
    Expired,
    MissingPermission,
    /// Impact absent, vide ou non résolu : jamais autorisé, même avec `tous`.
    Unresolved,
    /// Écriture dont l'impact dépasse les périmètres autorisés.
    ImpactExceedsRights,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    Allowed,
    Denied(DenyReason),
}

impl Decision {
    pub fn is_allowed(self) -> bool {
        self == Decision::Allowed
    }
}

/// Accès en lecture à une ressource, selon son impact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReadAccess {
    Denied(DenyReason),
    /// Tous les périmètres de la ressource sont autorisés.
    Full,
    /// Seule une partie l'est : l'appelant ne doit montrer qu'une vue limitée à ces stacks, ou masquer la ressource
    /// s'il ne sait pas produire une telle vue sans révéler les autres.
    Partial(BTreeSet<StackName>),
}

/// Étendue visible d'une section périmétrée, pour filtrer avant compteurs et pagination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Visible {
    /// `tous` : toute ressource **résolue**.
    AllResolved,
    Only(BTreeSet<StackName>),
}

impl Visible {
    pub fn is_empty(&self) -> bool {
        matches!(self, Visible::Only(s) if s.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AccessGrants {
    scoped: BTreeMap<Scope, BTreeSet<Permission>>,
    global: BTreeSet<Permission>,
    valid_until: DateTime<Utc>,
}

impl AccessGrants {
    /// Instantané vide : n'autorise rien (seule la documentation, qui n'a pas de permission, reste ouverte).
    pub fn none(valid_until: DateTime<Utc>) -> AccessGrants {
        AccessGrants {
            scoped: BTreeMap::new(),
            global: BTreeSet::new(),
            valid_until,
        }
    }

    pub fn from_groups(groups: &[GroupGrant], valid_until: DateTime<Utc>) -> AccessGrants {
        let (scoped, global) = aggregate(groups);
        AccessGrants {
            scoped,
            global,
            valid_until,
        }
    }

    /// Construit l'instantané depuis la valeur du claim. Erreur de claim : aucun droit, jamais de repli permissif.
    pub fn from_claim(
        value: Option<&Value>,
        valid_until: DateTime<Utc>,
    ) -> (AccessGrants, Result<ParsedClaim, ClaimError>) {
        let Some(v) = value else {
            return (
                AccessGrants::none(valid_until),
                Err(ClaimError::Malformed("claim absent")),
            );
        };
        match parse_claim(v) {
            Ok(p) => (AccessGrants::from_groups(&p.groups, valid_until), Ok(p)),
            Err(e) => (AccessGrants::none(valid_until), Err(e)),
        }
    }

    pub fn valid_until(&self) -> DateTime<Utc> {
        self.valid_until
    }

    pub fn is_fresh(&self, now: DateTime<Utc>) -> bool {
        now < self.valid_until
    }

    /// Périmètres explicitement nommés (hors `tous`) portant au moins un droit.
    pub fn scopes(&self) -> impl Iterator<Item = &Scope> {
        self.scoped.keys()
    }

    pub fn globals(&self) -> &BTreeSet<Permission> {
        &self.global
    }

    fn scope_has(&self, scope: &Scope, p: Permission) -> bool {
        self.scoped.get(scope).is_some_and(|s| s.contains(&p))
            || self.scoped.get(&Scope::All).is_some_and(|s| s.contains(&p))
    }

    /// Droit global (liens Coolify, confirmations, pipelines, Traefik, gestion des accès).
    pub fn check_global(&self, p: Permission, now: DateTime<Utc>) -> Decision {
        if !self.is_fresh(now) {
            return Decision::Denied(DenyReason::Expired);
        }
        if p.reach() != Reach::Global || !self.global.contains(&p) {
            return Decision::Denied(DenyReason::MissingPermission);
        }
        Decision::Allowed
    }

    /// Fonctionnalité périmétrée accessible au moins sur un périmètre (ou `tous`) : sert à distinguer 403 (aucune
    /// permission) de 404/filtrage (permission, mais pas sur cet objet).
    pub fn has_feature(&self, p: Permission, now: DateTime<Utc>) -> bool {
        self.is_fresh(now)
            && p.reach() == Reach::Scoped
            && self.scoped.values().any(|s| s.contains(&p))
    }

    /// Écriture (ou toute action) : la permission doit être affectée sur **chaque** stack de l'impact.
    pub fn check_scoped(&self, p: Permission, impact: &Impact, now: DateTime<Utc>) -> Decision {
        if !self.is_fresh(now) {
            return Decision::Denied(DenyReason::Expired);
        }
        if p.reach() != Reach::Scoped {
            return Decision::Denied(DenyReason::MissingPermission);
        }
        let Some(stacks) = impact.stacks() else {
            return Decision::Denied(DenyReason::Unresolved);
        };
        let allowed = stacks
            .iter()
            .filter(|s| self.scope_has(&Scope::Stack((*s).clone()), p))
            .count();
        match allowed {
            n if n == stacks.len() => Decision::Allowed,
            0 => Decision::Denied(DenyReason::MissingPermission),
            _ => Decision::Denied(DenyReason::ImpactExceedsRights),
        }
    }

    /// Lecture d'une ressource : une intersection non vide donne au mieux une vue partielle.
    pub fn read_access(&self, p: Permission, impact: &Impact, now: DateTime<Utc>) -> ReadAccess {
        if !self.is_fresh(now) {
            return ReadAccess::Denied(DenyReason::Expired);
        }
        if p.reach() != Reach::Scoped {
            return ReadAccess::Denied(DenyReason::MissingPermission);
        }
        let Some(stacks) = impact.stacks() else {
            return ReadAccess::Denied(DenyReason::Unresolved);
        };
        let allowed: BTreeSet<StackName> = stacks
            .iter()
            .filter(|s| self.scope_has(&Scope::Stack((*s).clone()), p))
            .cloned()
            .collect();
        if allowed.is_empty() {
            ReadAccess::Denied(DenyReason::MissingPermission)
        } else if allowed.len() == stacks.len() {
            ReadAccess::Full
        } else {
            ReadAccess::Partial(allowed)
        }
    }

    /// Étendue visible pour une permission de lecture périmétrée (filtrage des listes). Instantané expiré : rien.
    pub fn visible(&self, p: Permission, now: DateTime<Utc>) -> Visible {
        if !self.is_fresh(now) || p.reach() != Reach::Scoped {
            return Visible::Only(BTreeSet::new());
        }
        if self.scoped.get(&Scope::All).is_some_and(|s| s.contains(&p)) {
            return Visible::AllResolved;
        }
        Visible::Only(
            self.scoped
                .iter()
                .filter_map(|(sc, perms)| match sc {
                    Scope::Stack(n) if perms.contains(&p) => Some(n.clone()),
                    _ => None,
                })
                .collect(),
        )
    }

    /// Une ressource d'impact `impact` est-elle listée pour l'utilisateur ? Intersection non vide, non résolu exclu.
    pub fn lists(&self, p: Permission, impact: &Impact, now: DateTime<Utc>) -> bool {
        !matches!(self.read_access(p, impact, now), ReadAccess::Denied(_))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::access::claim::GrantScope;
    use chrono::Duration;

    fn n(s: &str) -> StackName {
        StackName::parse(s).unwrap()
    }
    fn imp(names: &[&str]) -> Impact {
        Impact::of(names.iter().map(|s| n(s)))
    }
    fn grp(id: &str, scope: &str, perms: &[Permission]) -> GroupGrant {
        GroupGrant {
            id: id.into(),
            name: id.into(),
            scope: if scope == "-" {
                GrantScope::Global
            } else {
                GrantScope::Scoped(Scope::parse(scope).unwrap())
            },
            permissions: crate::access::permission::expand(perms.iter().copied()),
        }
    }
    fn t0() -> DateTime<Utc> {
        DateTime::parse_from_rfc3339("2026-01-01T00:00:00Z")
            .unwrap()
            .with_timezone(&Utc)
    }
    fn grants(groups: &[GroupGrant]) -> AccessGrants {
        AccessGrants::from_groups(groups, t0() + Duration::minutes(5))
    }

    #[test]
    fn operator_on_losc_reader_on_autre_has_no_cross_product() {
        let g = grants(&[
            grp("a", "losc", &[Permission::ApplicationsOperate]),
            grp("b", "autre", &[Permission::ApplicationsRead]),
        ]);
        let now = t0();
        assert!(g
            .check_scoped(Permission::ApplicationsOperate, &imp(&["losc"]), now)
            .is_allowed());
        assert!(!g
            .check_scoped(Permission::ApplicationsOperate, &imp(&["autre"]), now)
            .is_allowed());
        assert!(g
            .check_scoped(Permission::ApplicationsRead, &imp(&["autre"]), now)
            .is_allowed());
        // l'action sur un impact couvrant les deux est refusée
        assert_eq!(
            g.check_scoped(
                Permission::ApplicationsOperate,
                &imp(&["losc", "autre"]),
                now
            ),
            Decision::Denied(DenyReason::ImpactExceedsRights)
        );
    }

    #[test]
    fn unresolved_or_empty_impact_is_always_denied_even_with_all() {
        let g = grants(&[grp("a", "tous", &[Permission::BackupsOperate])]);
        assert_eq!(
            g.check_scoped(Permission::BackupsOperate, &Impact::Unresolved, t0()),
            Decision::Denied(DenyReason::Unresolved)
        );
        assert_eq!(
            g.check_scoped(Permission::BackupsOperate, &Impact::of([]), t0()),
            Decision::Denied(DenyReason::Unresolved)
        );
        assert_eq!(
            g.read_access(Permission::BackupsRead, &Impact::Unresolved, t0()),
            ReadAccess::Denied(DenyReason::Unresolved)
        );
        assert!(!g.lists(Permission::BackupsRead, &Impact::Unresolved, t0()));
        assert!(g
            .check_scoped(Permission::BackupsOperate, &imp(&["x"]), t0())
            .is_allowed());
    }

    #[test]
    fn no_grants_means_nothing_never_all() {
        let g = AccessGrants::none(t0() + Duration::minutes(5));
        assert_eq!(
            g.visible(Permission::ApplicationsRead, t0()),
            Visible::Only(BTreeSet::new())
        );
        assert!(g.visible(Permission::ApplicationsRead, t0()).is_empty());
        assert!(!g.has_feature(Permission::ApplicationsRead, t0()));
        assert!(!g
            .check_scoped(Permission::ApplicationsRead, &imp(&["a"]), t0())
            .is_allowed());
        assert!(!g.check_global(Permission::AccessManage, t0()).is_allowed());
        // groupe valide sans rôle : n'ouvre rien
        let g = grants(&[grp("a", "losc", &[])]);
        assert!(!g.has_feature(Permission::ApplicationsRead, t0()));
    }

    #[test]
    fn expiry_denies_everything() {
        let g = grants(&[
            grp("a", "tous", &[Permission::ApplicationsOperate]),
            grp("g", "-", &[Permission::AccessManage]),
        ]);
        let late = t0() + Duration::minutes(5);
        assert!(g
            .check_scoped(Permission::ApplicationsRead, &imp(&["a"]), t0())
            .is_allowed());
        assert_eq!(
            g.check_scoped(Permission::ApplicationsRead, &imp(&["a"]), late),
            Decision::Denied(DenyReason::Expired)
        );
        assert_eq!(
            g.check_global(Permission::AccessManage, late),
            Decision::Denied(DenyReason::Expired)
        );
        assert!(!g.has_feature(Permission::ApplicationsRead, late));
        assert!(g.visible(Permission::ApplicationsRead, late).is_empty());
        assert_eq!(
            g.read_access(Permission::ApplicationsRead, &imp(&["a"]), late),
            ReadAccess::Denied(DenyReason::Expired)
        );
    }

    #[test]
    fn shared_resource_read_is_partial_and_write_needs_all() {
        let g = grants(&[grp("a", "losc", &[Permission::ApplicationsOperate])]);
        let shared = imp(&["losc", "rcl"]);
        assert_eq!(
            g.read_access(Permission::ApplicationsRead, &shared, t0()),
            ReadAccess::Partial(BTreeSet::from([n("losc")]))
        );
        assert!(!g
            .check_scoped(Permission::ApplicationsOperate, &shared, t0())
            .is_allowed());
        assert_eq!(
            g.read_access(Permission::ApplicationsRead, &imp(&["rcl"]), t0()),
            ReadAccess::Denied(DenyReason::MissingPermission)
        );
        assert_eq!(
            g.read_access(Permission::ApplicationsRead, &imp(&["losc"]), t0()),
            ReadAccess::Full
        );
    }

    #[test]
    fn global_permission_does_not_open_scoped_data() {
        let g = grants(&[grp(
            "g",
            "-",
            &[Permission::AdminPipelines, Permission::CoolifyLinksWrite],
        )]);
        assert!(g
            .check_global(Permission::CoolifyLinksRead, t0())
            .is_allowed());
        assert!(g
            .check_global(Permission::AdminPipelines, t0())
            .is_allowed());
        assert!(!g.check_global(Permission::AdminTraefik, t0()).is_allowed());
        assert!(!g.has_feature(Permission::ApplicationsRead, t0()));
        assert!(!g
            .check_scoped(Permission::ApplicationsRead, &imp(&["a"]), t0())
            .is_allowed());
        // un droit périmétré n'est pas global et inversement
        assert!(!g
            .check_global(Permission::ApplicationsRead, t0())
            .is_allowed());
        assert!(!g
            .check_scoped(Permission::AdminPipelines, &imp(&["a"]), t0())
            .is_allowed());
    }

    #[test]
    fn visible_is_exact_set_or_all() {
        let g = grants(&[
            grp("a", "losc", &[Permission::DiagramRead]),
            grp("b", "rcl", &[Permission::ApplicationsRead]),
        ]);
        assert_eq!(
            g.visible(Permission::DiagramRead, t0()),
            Visible::Only(BTreeSet::from([n("losc")]))
        );
        let g = grants(&[grp("a", "tous", &[Permission::DiagramRead])]);
        assert_eq!(
            g.visible(Permission::DiagramRead, t0()),
            Visible::AllResolved
        );
        assert!(g.has_feature(Permission::DiagramRead, t0()));
    }

    #[test]
    fn similar_names_are_not_the_same_scope() {
        let g = grants(&[grp("a", "losc", &[Permission::ApplicationsRead])]);
        for other in ["losc-site", "los", "LOSC", "losc2"] {
            assert!(
                !g.check_scoped(Permission::ApplicationsRead, &imp(&[other]), t0())
                    .is_allowed(),
                "{other}"
            );
        }
    }

    #[test]
    fn from_claim_failures_grant_nothing() {
        let vu = t0() + Duration::minutes(5);
        for v in [
            None,
            Some(&serde_json::json!("x")),
            Some(&serde_json::json!({"version": 9, "groupes": []})),
        ] {
            let (g, r) = AccessGrants::from_claim(v, vu);
            assert!(r.is_err());
            assert_eq!(g, AccessGrants::none(vu));
        }
        let v = serde_json::json!({"version":1,"groupes":[{"id":"a","groupe":"A","perimetre":"losc","roles":["applications.read"]}]});
        let (g, r) = AccessGrants::from_claim(Some(&v), vu);
        assert!(r.unwrap().issues.is_empty());
        assert!(g
            .check_scoped(Permission::ApplicationsRead, &imp(&["losc"]), t0())
            .is_allowed());
    }
}
