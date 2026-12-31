//! Droits par section et par périmètre (docs/rust/DROITS-PERIMETRES.md).
//!
//! Domaine pur : catalogue, profils, périmètres, claim `deployer_acces` et règle de décision. Aucun rôle unique
//! `viewer`/`operator` ici : voir `identity` pour l'ancien modèle, retiré à la bascule.

pub mod catalog;
pub mod claim;
pub mod defaults;
pub mod delegation;
pub mod diagram;
pub mod grants;
pub mod navigation;
pub mod permission;
pub mod preview;
pub mod resolve;
pub mod scope;

pub use claim::{
    parse_claim, ClaimError, ClaimIssue, GrantScope, GroupGrant, ParsedClaim, CLAIM_NAME,
    CLAIM_VERSION,
};
pub use grants::{AccessGrants, Decision, DenyReason, ReadAccess, Visible};
pub use permission::{expand, Permission, Profile, Reach};
pub use resolve::{visible_paths, Failure, Resolver};
pub use scope::{Impact, Scope, StackName, ALL_KEYWORD};
