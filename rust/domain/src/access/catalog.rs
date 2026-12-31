//! Catalogue des rôles du client Keycloak du deployer et plan de synchronisation (DROITS-PERIMETRES.md §6.4).
//!
//! Le deployer est la source de référence : un rôle absent du catalogue est supprimé du client (avec ses affectations), un rôle
//! manquant est créé, une description différente est mise à jour sans recréer le rôle. Le plan est pur et déterministe ; ce
//! module ne fait aucune entrée/sortie. Une lecture incomplète ou invalide ne produit **jamais** de plan : la suppression
//! fondée sur un inventaire supposé complet est impossible par construction.

use super::permission::Permission;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

/// Version du catalogue : incrémentée à chaque changement de rôles ou de descriptions livré. Une version plus ancienne du
/// deployer ne synchronise pas un client déjà synchronisé par une version plus récente (voir `CatalogMarker`).
pub const CATALOG_VERSION: u32 = 1;
/// Préfixe du rôle marqueur de version, géré comme un rôle du catalogue.
const MARKER_PREFIX: &str = "deployer.catalogue.v";

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct RoleSpec {
    pub name: String,
    pub description: String,
}

/// Rôle lu dans le client Keycloak.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteRole {
    pub name: String,
    pub description: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PlanError {
    /// Inventaire distant incomplet (pagination interrompue, lecture partielle) : aucune suppression ne peut être déduite.
    IncompleteInventory,
    DuplicateRemoteRole(String),
    InvalidCatalog(String),
    /// Le client a déjà été synchronisé par une version plus récente du catalogue : on ne touche à rien.
    NewerCatalog {
        remote: u32,
        local: u32,
    },
    /// Plusieurs marqueurs de version : état incohérent, intervention manuelle.
    AmbiguousMarker,
}

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PlanError::IncompleteInventory => f.write_str("inventaire des rôles incomplet : aucune suppression n'est déduite"),
            PlanError::DuplicateRemoteRole(n) => write!(f, "rôle en double dans le client : {n}"),
            PlanError::InvalidCatalog(m) => write!(f, "catalogue invalide : {m}"),
            PlanError::NewerCatalog { remote, local } => write!(f, "le client est synchronisé par un catalogue plus récent (v{remote} > v{local}) : rien n'est modifié"),
            PlanError::AmbiguousMarker => f.write_str("plusieurs marqueurs de version du catalogue dans le client"),
        }
    }
}

/// Nom du rôle marqueur de la version `v`.
pub fn marker_name(v: u32) -> String {
    format!("{MARKER_PREFIX}{v}")
}

fn marker_version(name: &str) -> Option<u32> {
    name.strip_prefix(MARKER_PREFIX)?.parse().ok()
}

/// Catalogue complet : une entrée par permission, plus le marqueur de version. Ordre déterministe (par nom).
pub fn catalog() -> Vec<RoleSpec> {
    let mut v: Vec<RoleSpec> = Permission::ALL
        .into_iter()
        .map(|p| RoleSpec {
            name: p.as_str().into(),
            description: p.description().into(),
        })
        .collect();
    v.push(RoleSpec {
        name: marker_name(CATALOG_VERSION),
        description: format!(
            "Marqueur de version du catalogue de rôles (v{CATALOG_VERSION}) : ne pas affecter"
        ),
    });
    v.sort();
    v
}

fn valid_name(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 255
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '-' | '_'))
}

pub fn validate_catalog(specs: &[RoleSpec]) -> Result<(), PlanError> {
    let mut seen = BTreeSet::new();
    for s in specs {
        if !valid_name(&s.name) {
            return Err(PlanError::InvalidCatalog(format!(
                "nom invalide : {:?}",
                s.name
            )));
        }
        if s.description.trim().is_empty()
            || s.description.len() > 255
            || s.description.chars().any(char::is_control)
        {
            return Err(PlanError::InvalidCatalog(format!(
                "description invalide pour {}",
                s.name
            )));
        }
        if !seen.insert(s.name.as_str()) {
            return Err(PlanError::InvalidCatalog(format!(
                "nom en double : {}",
                s.name
            )));
        }
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DescriptionChange {
    pub name: String,
    pub from: Option<String>,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SyncPlan {
    pub create: Vec<RoleSpec>,
    pub update_description: Vec<DescriptionChange>,
    /// Rôles absents du catalogue : supprimés avec leurs affectations aux groupes, utilisateurs et composites.
    pub delete: Vec<String>,
    pub unchanged: usize,
}

impl SyncPlan {
    pub fn is_noop(&self) -> bool {
        self.create.is_empty() && self.update_description.is_empty() && self.delete.is_empty()
    }

    /// Rendu texte déterministe, sans secret ni identifiant variable : sert aux golden tests et au journal.
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "creer: {}", self.create.len());
        for r in &self.create {
            let _ = writeln!(out, "  + {} — {}", r.name, r.description);
        }
        let _ = writeln!(out, "description: {}", self.update_description.len());
        for c in &self.update_description {
            let _ = writeln!(
                out,
                "  ~ {} : {:?} -> {:?}",
                c.name,
                c.from.as_deref().unwrap_or(""),
                c.to
            );
        }
        let _ = writeln!(out, "supprimer: {}", self.delete.len());
        for n in &self.delete {
            let _ = writeln!(out, "  - {n} (et ses affectations)");
        }
        let _ = writeln!(out, "inchanges: {}", self.unchanged);
        out
    }
}

/// Plan de synchronisation du client. `complete` : la lecture a parcouru **toutes** les pages sans erreur.
pub fn plan(
    wanted: &[RoleSpec],
    remote: &[RemoteRole],
    complete: bool,
) -> Result<SyncPlan, PlanError> {
    validate_catalog(wanted)?;
    if !complete {
        return Err(PlanError::IncompleteInventory);
    }
    let mut by_name: BTreeMap<&str, &RemoteRole> = BTreeMap::new();
    for r in remote {
        if by_name.insert(r.name.as_str(), r).is_some() {
            return Err(PlanError::DuplicateRemoteRole(r.name.clone()));
        }
    }
    let mut markers = remote.iter().filter_map(|r| marker_version(&r.name));
    let remote_version = markers.next();
    if markers.next().is_some() {
        return Err(PlanError::AmbiguousMarker);
    }
    if let Some(v) = remote_version {
        if v > CATALOG_VERSION {
            return Err(PlanError::NewerCatalog {
                remote: v,
                local: CATALOG_VERSION,
            });
        }
    }
    let wanted_names: BTreeSet<&str> = wanted.iter().map(|s| s.name.as_str()).collect();
    let mut p = SyncPlan::default();
    for w in wanted {
        match by_name.get(w.name.as_str()) {
            None => p.create.push(w.clone()),
            Some(r) if r.description.as_deref() != Some(w.description.as_str()) => {
                p.update_description.push(DescriptionChange {
                    name: w.name.clone(),
                    from: r.description.clone(),
                    to: w.description.clone(),
                })
            }
            Some(_) => p.unchanged += 1,
        }
    }
    p.delete = by_name
        .keys()
        .filter(|n| !wanted_names.contains(*n))
        .map(|n| n.to_string())
        .collect();
    p.create.sort();
    p.update_description.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn remote_of(specs: &[RoleSpec]) -> Vec<RemoteRole> {
        specs
            .iter()
            .map(|s| RemoteRole {
                name: s.name.clone(),
                description: Some(s.description.clone()),
            })
            .collect()
    }

    /// Golden : jamais régénéré automatiquement ; toute différence se relit puis se corrige à la main.
    fn golden(name: &str, actual: &str) {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/acces")
            .join(name);
        let expected = std::fs::read_to_string(&path)
            .unwrap_or_else(|_| panic!("golden absent : {}", path.display()));
        assert_eq!(
            actual, expected,
            "golden {name} différent : relire la différence puis mettre le fichier à jour À LA MAIN (jamais régénéré en CI)"
        );
    }

    fn render_catalog() -> String {
        catalog()
            .iter()
            .map(|r| format!("{} — {}\n", r.name, r.description))
            .collect()
    }

    #[test]
    fn golden_catalog() {
        golden("catalogue.golden", &render_catalog());
    }

    #[test]
    fn catalog_is_valid_and_covers_every_permission() {
        validate_catalog(&catalog()).unwrap();
        let names: BTreeSet<_> = catalog().into_iter().map(|r| r.name).collect();
        for p in Permission::ALL {
            assert!(names.contains(p.as_str()));
        }
        assert!(names.contains(&marker_name(CATALOG_VERSION)));
    }

    #[test]
    fn golden_empty_client() {
        golden(
            "plan-client-vide.golden",
            &plan(&catalog(), &[], true).unwrap().render(),
        );
    }

    #[test]
    fn golden_conforming_client_is_a_noop() {
        let p = plan(&catalog(), &remote_of(&catalog()), true).unwrap();
        assert!(p.is_noop());
        golden("plan-conforme.golden", &p.render());
    }

    #[test]
    fn golden_drifted_client_with_rename() {
        let mut remote = remote_of(&catalog());
        // description modifiée
        remote
            .iter_mut()
            .find(|r| r.name == "backups.read")
            .unwrap()
            .description = Some("ancienne description".into());
        // description absente
        remote
            .iter_mut()
            .find(|r| r.name == "crons.read")
            .unwrap()
            .description = None;
        // renommage = suppression de l'ancien + création du nouveau
        let i = remote
            .iter()
            .position(|r| r.name == "diagram.read")
            .unwrap();
        remote[i].name = "diagramme.read".into();
        // rôle obsolète
        remote.push(RemoteRole {
            name: "applications.legacy".into(),
            description: Some("x".into()),
        });
        let p = plan(&catalog(), &remote, true).unwrap();
        assert_eq!(
            p.delete,
            vec![
                "applications.legacy".to_string(),
                "diagramme.read".to_string()
            ]
        );
        assert_eq!(
            p.create.iter().map(|r| r.name.as_str()).collect::<Vec<_>>(),
            vec!["diagram.read"]
        );
        golden("plan-ecart.golden", &p.render());
    }

    #[test]
    fn neighbouring_roles_are_not_the_catalogs_business_but_foreign_names_in_this_client_are_deleted(
    ) {
        // Le client du deployer ne contient que des rôles du deployer : tout nom hors catalogue est supprimé, et seulement lui.
        let mut remote = remote_of(&catalog());
        remote.push(RemoteRole {
            name: "autre".into(),
            description: None,
        });
        let p = plan(&catalog(), &remote, true).unwrap();
        assert_eq!(p.delete, vec!["autre".to_string()]);
        assert_eq!(p.unchanged, catalog().len());
    }

    #[test]
    fn incomplete_or_invalid_reads_never_produce_a_plan() {
        assert_eq!(
            plan(&catalog(), &remote_of(&catalog()), false),
            Err(PlanError::IncompleteInventory)
        );
        assert_eq!(
            plan(&catalog(), &[], false),
            Err(PlanError::IncompleteInventory),
            "même un client vide : une lecture vide n'est pas fiable"
        );
        let dup = [
            RemoteRole {
                name: "a".into(),
                description: None,
            },
            RemoteRole {
                name: "a".into(),
                description: None,
            },
        ];
        assert_eq!(
            plan(&catalog(), &dup, true),
            Err(PlanError::DuplicateRemoteRole("a".into()))
        );
    }

    #[test]
    fn invalid_catalogs_are_refused() {
        let bad = |s: Vec<RoleSpec>| plan(&s, &[], true);
        let r = |n: &str, d: &str| RoleSpec {
            name: n.into(),
            description: d.into(),
        };
        assert!(matches!(
            bad(vec![r("", "d")]),
            Err(PlanError::InvalidCatalog(_))
        ));
        assert!(matches!(
            bad(vec![r("A", "d")]),
            Err(PlanError::InvalidCatalog(_))
        ));
        assert!(matches!(
            bad(vec![r("a", "")]),
            Err(PlanError::InvalidCatalog(_))
        ));
        assert!(matches!(
            bad(vec![r("a", "x\ny")]),
            Err(PlanError::InvalidCatalog(_))
        ));
        assert!(matches!(
            bad(vec![r("a", "d"), r("a", "e")]),
            Err(PlanError::InvalidCatalog(_))
        ));
        assert!(matches!(
            bad(vec![r("a", &"x".repeat(256))]),
            Err(PlanError::InvalidCatalog(_))
        ));
    }

    #[test]
    fn an_older_deployer_never_erases_a_newer_catalog() {
        let mut remote = remote_of(&catalog());
        remote.retain(|r| marker_version(&r.name).is_none());
        remote.push(RemoteRole {
            name: marker_name(CATALOG_VERSION + 1),
            description: Some("m".into()),
        });
        remote.push(RemoteRole {
            name: "futur.role".into(),
            description: Some("nouveau".into()),
        });
        assert_eq!(
            plan(&catalog(), &remote, true),
            Err(PlanError::NewerCatalog {
                remote: CATALOG_VERSION + 1,
                local: CATALOG_VERSION
            })
        );
        remote.push(RemoteRole {
            name: marker_name(CATALOG_VERSION),
            description: None,
        });
        assert_eq!(
            plan(&catalog(), &remote, true),
            Err(PlanError::AmbiguousMarker)
        );
    }

    #[test]
    fn an_older_marker_is_replaced_by_the_current_one() {
        let mut remote = remote_of(&catalog());
        remote.retain(|r| marker_version(&r.name).is_none());
        if CATALOG_VERSION > 1 {
            remote.push(RemoteRole {
                name: marker_name(CATALOG_VERSION - 1),
                description: None,
            });
            let p = plan(&catalog(), &remote, true).unwrap();
            assert_eq!(p.delete, vec![marker_name(CATALOG_VERSION - 1)]);
            assert!(p
                .create
                .iter()
                .any(|r| r.name == marker_name(CATALOG_VERSION)));
        }
    }
}
