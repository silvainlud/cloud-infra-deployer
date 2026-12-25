//! Éléments « à confirmer » du dépôt cloud-infra : repérage, décisions et modification du texte, sans entrée/sortie.
//!
//! Deux familles d'éléments :
//! - les **flux** de `diagrammes/reseau.yaml` marqués `a_confirmer: true` (traits en pointillés) ;
//! - les **mentions** « à confirmer » du texte (Markdown, compose) : réglages non vérifiables depuis le dépôt.
//!
//! Confirmer retire le marqueur ; infirmer supprime le flux, ou remplace la mention par « infirmé : à corriger » (une personne reprend
//! ensuite la phrase). Le résultat n'est jamais écrit sur disque : il alimente un aperçu et une pull request.

mod diff;
mod edit;
mod scan;

pub use diff::unified_diff;
pub use edit::{apply_decisions, EditError};
pub use scan::{scan_file, FLOWS_FILE};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decision {
    Confirme,
    Infirme,
}

impl Decision {
    pub fn as_str(self) -> &'static str {
        match self {
            Decision::Confirme => "confirme",
            Decision::Infirme => "infirme",
        }
    }
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "confirme" => Some(Decision::Confirme),
            "infirme" => Some(Decision::Infirme),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ItemKind {
    Flux,
    Mention,
}

/// Un élément à confirmer, tel que trouvé dans un fichier. `id` est stable tant que le texte concerné ne change pas
/// (il dérive du contenu, pas du numéro de ligne).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub kind: ItemKind,
    /// Chemin relatif à la racine du dépôt.
    pub file: String,
    /// Ligne (à partir de 1) du marqueur.
    pub line: usize,
    /// Intitulé lisible (flux « de → vers », ou début de la phrase).
    pub title: String,
    /// Texte source concerné (ligne du marqueur, ou résumé du flux).
    pub excerpt: String,
    /// Détail complémentaire : usage et ports d'un flux.
    pub detail: Option<String>,
    /// Rang de la mention dans sa ligne (0 pour un flux).
    #[serde(skip)]
    pub(crate) occurrence: usize,
}

#[cfg(test)]
mod tests;
