//! Claim versionné `deployer_acces` (§6.5) : parsing et validation strictes.
//!
//! Contrat v1 :
//! ```json
//! { "version": 1,
//!   "groupes": [ { "id": "grp-1", "groupe": "LOSC - Opérateurs", "perimetre": "losc", "roles": ["applications.read"] },
//!                { "id": "grp-2", "groupe": "Global", "perimetre": null, "roles": ["coolify-links.read"] } ] }
//! ```
//! - `perimetre` est obligatoire : une chaîne (nom de stack principale ou `tous`) pour un groupe de droits périmétrés,
//!   `null` explicite pour un groupe de droits globaux. Son absence invalide le groupe ; elle ne signifie jamais « tous ».
//! - Un groupe périmétré ne porte que des droits périmétrés, un groupe global que des droits globaux : un mélange
//!   invalide le groupe (le droit global ne dépend pas du périmètre, §3.1).
//! - Seule exception, explicite : un groupe **universel** (`"universel": true`, `"perimetre": "tous"`) peut porter des droits
//!   périmétrés **et** globaux. Le marquage vient de l'attribut de groupe `deployer_universel`, jamais d'un attribut absent ;
//!   sans le champ `universel`, la règle ci-dessus s'applique et un mélange invalide le groupe.
//! - Un claim illisible, de version inconnue, ou trop volumineux ne produit aucun droit. Un groupe invalide
//!   (rôle inconnu, périmètre invalide, champ inconnu, identifiant dupliqué) est écarté **en entier** et signalé.

use super::permission::{expand, Permission, Reach};
use super::scope::Scope;
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub const CLAIM_NAME: &str = "deployer_acces";
pub const CLAIM_VERSION: u64 = 1;
const MAX_GROUPS: usize = 64;
const MAX_ROLES: usize = 64;
const MAX_TEXT: usize = 128;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GrantScope {
    Scoped(Scope),
    Global,
}

/// Un groupe validé du claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupGrant {
    pub id: String,
    pub name: String,
    pub scope: GrantScope,
    pub permissions: BTreeSet<Permission>,
}

/// Problème de lecture : message sans valeur sensible (le contenu fautif n'est jamais recopié, sauf l'identifiant du groupe tronqué).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimIssue(pub String);

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClaimError {
    Malformed(&'static str),
    UnknownVersion,
    TooLarge,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ParsedClaim {
    pub groups: Vec<GroupGrant>,
    pub issues: Vec<ClaimIssue>,
}

fn short(s: &str) -> String {
    s.chars().take(40).collect()
}

fn text(v: &Value) -> Option<&str> {
    let s = v.as_str()?;
    (!s.is_empty() && s.len() <= MAX_TEXT && !s.chars().any(char::is_control)).then_some(s)
}

/// Parse la valeur du claim. `Err` : aucun droit ne doit être accordé.
pub fn parse_claim(value: &Value) -> Result<ParsedClaim, ClaimError> {
    let obj = value
        .as_object()
        .ok_or(ClaimError::Malformed("le claim n'est pas un objet"))?;
    match obj.get("version").and_then(Value::as_u64) {
        Some(CLAIM_VERSION) => {}
        Some(_) => return Err(ClaimError::UnknownVersion),
        None => return Err(ClaimError::Malformed("version absente ou invalide")),
    }
    if obj.keys().any(|k| k != "version" && k != "groupes") {
        return Err(ClaimError::Malformed("champ inconnu à la racine"));
    }
    let groups = obj
        .get("groupes")
        .and_then(Value::as_array)
        .ok_or(ClaimError::Malformed("liste de groupes absente"))?;
    if groups.len() > MAX_GROUPS {
        return Err(ClaimError::TooLarge);
    }
    let mut out = ParsedClaim::default();
    let mut seen = BTreeSet::new();
    for (i, g) in groups.iter().enumerate() {
        match parse_group(g) {
            Ok(grant) => {
                if seen.insert(grant.id.clone()) {
                    out.groups.push(grant);
                } else {
                    out.issues.push(ClaimIssue(format!(
                        "groupe #{i} : identifiant dupliqué {}",
                        short(&grant.id)
                    )));
                }
            }
            Err(why) => out
                .issues
                .push(ClaimIssue(format!("groupe #{i} écarté : {why}"))),
        }
    }
    Ok(out)
}

fn parse_group(v: &Value) -> Result<GroupGrant, &'static str> {
    let o = v.as_object().ok_or("n'est pas un objet")?;
    if o.keys().any(|k| {
        !matches!(
            k.as_str(),
            "id" | "groupe" | "perimetre" | "roles" | "universel"
        )
    }) {
        return Err("champ inconnu");
    }
    let id = o
        .get("id")
        .and_then(text)
        .ok_or("identifiant absent ou invalide")?;
    let name = o
        .get("groupe")
        .and_then(text)
        .ok_or("nom absent ou invalide")?;
    let scope = match o.get("perimetre").ok_or("périmètre absent")? {
        Value::Null => GrantScope::Global,
        Value::String(s) => GrantScope::Scoped(Scope::parse(s).ok_or("périmètre invalide")?),
        _ => return Err("périmètre invalide (valeur unique attendue)"),
    };
    let universal = match o.get("universel") {
        None => false,
        Some(Value::Bool(true)) => true,
        Some(_) => return Err("marquage universel invalide"),
    };
    if universal && scope != GrantScope::Scoped(Scope::All) {
        return Err("groupe universel : le périmètre doit être « tous »");
    }
    let roles = o
        .get("roles")
        .and_then(Value::as_array)
        .ok_or("rôles absents")?;
    if roles.len() > MAX_ROLES {
        return Err("trop de rôles");
    }
    let mut perms = Vec::new();
    for r in roles {
        let name = r.as_str().ok_or("rôle illisible")?;
        perms.push(Permission::parse(name).ok_or("rôle inconnu")?);
    }
    let reach_ok = universal
        || perms.iter().all(|p| match scope {
            GrantScope::Global => p.reach() == Reach::Global,
            GrantScope::Scoped(_) => p.reach() == Reach::Scoped,
        });
    if !reach_ok {
        return Err("rôle incompatible avec le type de périmètre");
    }
    Ok(GroupGrant {
        id: id.to_string(),
        name: name.to_string(),
        scope,
        permissions: expand(perms),
    })
}

/// Droits agrégés par périmètre : union par périmètre, **sans produit croisé** entre périmètres.
pub fn aggregate(
    groups: &[GroupGrant],
) -> (BTreeMap<Scope, BTreeSet<Permission>>, BTreeSet<Permission>) {
    let mut scoped: BTreeMap<Scope, BTreeSet<Permission>> = BTreeMap::new();
    let mut global = BTreeSet::new();
    for g in groups {
        match &g.scope {
            GrantScope::Scoped(s) => {
                // Un droit global n'entre dans un groupe périmétré que par le marquage universel (voir `parse_group`).
                for p in &g.permissions {
                    if p.reach() == Reach::Global {
                        global.insert(*p);
                    } else {
                        scoped.entry(s.clone()).or_default().insert(*p);
                    }
                }
            }
            GrantScope::Global => global.extend(g.permissions.iter().copied()),
        }
    }
    (scoped, global)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn one(group: Value) -> Result<ParsedClaim, ClaimError> {
        parse_claim(&json!({"version": 1, "groupes": [group]}))
    }

    #[test]
    fn valid_claim_expands_implications() {
        let c =
            one(json!({"id":"g1","groupe":"LOSC","perimetre":"losc","roles":["backups.operate"]}))
                .unwrap();
        assert!(c.issues.is_empty());
        let g = &c.groups[0];
        assert!(g.permissions.contains(&Permission::BackupsRead));
        assert_eq!(g.scope, GrantScope::Scoped(Scope::parse("losc").unwrap()));
    }

    #[test]
    fn structural_errors_grant_nothing() {
        for v in [
            json!(null),
            json!([]),
            json!("x"),
            json!({"groupes": []}),
            json!({"version": "1", "groupes": []}),
            json!({"version": 1}),
            json!({"version": 1, "groupes": {}}),
            json!({"version": 1, "groupes": [], "extra": 1}),
        ] {
            assert!(
                matches!(parse_claim(&v), Err(ClaimError::Malformed(_))),
                "{v}"
            );
        }
        assert_eq!(
            parse_claim(&json!({"version": 2, "groupes": []})),
            Err(ClaimError::UnknownVersion)
        );
        let many: Vec<Value> = (0..65).map(|i| json!({"id": i.to_string()})).collect();
        assert_eq!(
            parse_claim(&json!({"version": 1, "groupes": many})),
            Err(ClaimError::TooLarge)
        );
    }

    #[test]
    fn invalid_groups_are_dropped_whole_and_reported() {
        let bad = [
            json!({"id":"g","groupe":"x","perimetre":"losc","roles":["nope.read"]}),
            json!({"id":"g","groupe":"x","perimetre":"losc","roles":["applications.read", 3]}),
            json!({"id":"g","groupe":"x","perimetre":"a b","roles":["applications.read"]}),
            json!({"id":"g","groupe":"x","perimetre":"","roles":["applications.read"]}),
            json!({"id":"g","groupe":"x","perimetre":["a","b"],"roles":["applications.read"]}),
            json!({"id":"g","groupe":"x","roles":["applications.read"]}),
            json!({"id":"g","groupe":"x","perimetre":"losc","roles":["applications.read"],"x":1}),
            json!({"groupe":"x","perimetre":"losc","roles":["applications.read"]}),
            json!({"id":"g","perimetre":"losc","roles":["applications.read"]}),
            json!({"id":"g","groupe":"x","perimetre":"losc"}),
            json!({"id":"g","groupe":"x","perimetre":"losc","roles":["access.manage"]}),
            json!({"id":"g","groupe":"x","perimetre":null,"roles":["applications.read"]}),
            json!({"id":"g","groupe":"x","perimetre":"*","roles":["applications.read"]}),
            json!("scalaire"),
        ];
        for b in bad {
            let c = one(b.clone()).unwrap();
            assert!(c.groups.is_empty(), "{b}");
            assert_eq!(c.issues.len(), 1, "{b}");
        }
    }

    #[test]
    fn one_bad_group_does_not_hide_good_ones_but_grants_nothing_itself() {
        let c = parse_claim(&json!({"version":1,"groupes":[
            {"id":"a","groupe":"A","perimetre":"losc","roles":["bogus"]},
            {"id":"b","groupe":"B","perimetre":"rcl","roles":["applications.read"]}]}))
        .unwrap();
        assert_eq!(c.groups.len(), 1);
        assert_eq!(c.groups[0].id, "b");
        let (scoped, _) = aggregate(&c.groups);
        assert!(!scoped.contains_key(&Scope::parse("losc").unwrap()));
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let g = json!({"id":"a","groupe":"A","perimetre":"losc","roles":["applications.read"]});
        let c = parse_claim(&json!({"version":1,"groupes":[g.clone(), g]})).unwrap();
        assert_eq!(c.groups.len(), 1);
        assert_eq!(c.issues.len(), 1);
    }

    #[test]
    fn global_group_needs_explicit_null_and_global_roles() {
        let c =
            one(json!({"id":"g","groupe":"G","perimetre":null,"roles":["coolify-links.write"]}))
                .unwrap();
        let (scoped, global) = aggregate(&c.groups);
        assert!(scoped.is_empty());
        assert!(global.contains(&Permission::CoolifyLinksRead));
    }

    #[test]
    fn no_cross_product_between_scopes() {
        let c = parse_claim(&json!({"version":1,"groupes":[
            {"id":"a","groupe":"A","perimetre":"losc","roles":["applications.operate"]},
            {"id":"b","groupe":"B","perimetre":"autre","roles":["applications.read"]}]}))
        .unwrap();
        let (scoped, _) = aggregate(&c.groups);
        let autre = &scoped[&Scope::parse("autre").unwrap()];
        assert!(autre.contains(&Permission::ApplicationsRead));
        assert!(!autre.contains(&Permission::ApplicationsOperate));
    }

    /// Contrat avec le mapper Java (`keycloak-extension`) : sa sortie de référence doit être lue sans aucun problème.
    #[test]
    fn the_keycloak_mapper_reference_output_is_accepted() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("testdata/acces/claim-mapper-v1.json");
        let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let c = parse_claim(&v).unwrap();
        assert!(c.issues.is_empty(), "{:?}", c.issues);
        assert_eq!(c.groups.len(), 3);
        let (scoped, global) = aggregate(&c.groups);
        assert!(scoped[&Scope::parse("losc").unwrap()].contains(&Permission::ApplicationsOperate));
        assert!(!scoped[&Scope::parse("rcl").unwrap()].contains(&Permission::ApplicationsOperate));
        assert!(global.contains(&Permission::CoolifyLinksWrite));
    }

    #[test]
    fn long_or_control_text_is_invalid() {
        let long = "x".repeat(129);
        assert!(
            one(json!({"id":long,"groupe":"A","perimetre":"a","roles":[]}))
                .unwrap()
                .groups
                .is_empty()
        );
        assert!(
            one(json!({"id":"a","groupe":"A\n","perimetre":"a","roles":[]}))
                .unwrap()
                .groups
                .is_empty()
        );
        // un groupe sans rôle est valide mais n'accorde rien
        assert_eq!(
            one(json!({"id":"a","groupe":"A","perimetre":"a","roles":[]}))
                .unwrap()
                .groups
                .len(),
            1
        );
    }

    #[test]
    fn universal_group_may_mix_scoped_and_global_rights_only_when_marked() {
        let c = one(
            json!({"id":"u","groupe":"Deployer | Administrator","perimetre":"tous","universel":true,
            "roles":["applications.operate","access.manage","admin.traefik"]}),
        )
        .unwrap();
        assert!(c.issues.is_empty(), "{:?}", c.issues);
        let (scoped, global) = aggregate(&c.groups);
        assert!(scoped[&Scope::All].contains(&Permission::ApplicationsRead));
        assert!(!scoped[&Scope::All].contains(&Permission::AccessManage));
        assert!(
            global.contains(&Permission::AccessManage)
                && global.contains(&Permission::AdminTraefik)
        );
        // sans le marquage, le mélange invalide le groupe en entier
        let c = one(json!({"id":"u","groupe":"x","perimetre":"tous",
            "roles":["applications.read","access.manage"]}))
        .unwrap();
        assert!(c.groups.is_empty() && c.issues.len() == 1);
    }

    #[test]
    fn universal_marking_is_strict() {
        for g in [
            json!({"id":"u","groupe":"x","perimetre":"losc","universel":true,"roles":["applications.read"]}),
            json!({"id":"u","groupe":"x","perimetre":null,"universel":true,"roles":["access.manage"]}),
            json!({"id":"u","groupe":"x","perimetre":"tous","universel":"true","roles":["applications.read"]}),
            json!({"id":"u","groupe":"x","perimetre":"tous","universel":false,"roles":["access.manage"]}),
            json!({"id":"u","groupe":"x","universel":true,"roles":["applications.read"]}),
        ] {
            let c = one(g.clone()).unwrap();
            assert!(c.groups.is_empty(), "{g}");
        }
    }
}
