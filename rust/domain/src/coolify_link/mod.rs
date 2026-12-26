//! Conformité des `.coolify.yaml` : lien stack ↔ ressource Coolify, vérification contre ce que Coolify déclare et correction proposée.
//! Pur : aucune E/S (les fichiers et l'inventaire Coolify sont lus ailleurs, la correction est un texte à proposer, jamais écrit ici).

mod analyse;
mod doc;

pub use analyse::{
    analyse, choices, propose_choice, team_label, Anomaly, Candidate, Choice, LinkFile, LinkState,
    Proposition, StackInput, StackReport,
};
pub use doc::{render, render_preserving, LinkDoc, Named, Res};

use crate::CoolifyKind;
use serde::Serialize;
use std::collections::BTreeMap;

/// Ressource Coolify avec ce qu'il faut pour contrôler un lien (lecture seule côté Coolify).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Observed {
    pub team: String,
    pub uuid: String,
    pub name: String,
    pub kind: CoolifyKind,
    /// Base Directory (applications Git). `None` pour un service ou une base.
    pub base_directory: Option<String>,
    pub compose_location: Option<String>,
    pub server: Option<String>,
    pub project: Option<Named>,
    pub environment: Option<Named>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ObservedInventory {
    pub resources: Vec<Observed>,
    /// Équipe → raison (équipe non configurée, jeton refusé, réseau…).
    pub unreachable: BTreeMap<String, String>,
}
