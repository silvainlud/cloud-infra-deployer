//! Historique Git de la référence d'une image : types affichés par la fiche de détail.

use chrono::{DateTime, Utc};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HistoryChange {
    Added,
    Changed,
    Removed,
}

/// Commit où la référence du service a changé. La date est celle du commit, jamais une preuve de déploiement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct HistoryEntry {
    pub commit: String,
    pub date: DateTime<Utc>,
    pub author: String,
    pub subject: String,
    pub change: HistoryChange,
    pub before: Option<String>,
    pub after: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Default)]
pub struct HistoryReport {
    pub entries: Vec<HistoryEntry>,
    /// Limites rencontrées : clone superficiel, fichier renommé, historique inaccessible…
    pub limits: Vec<String>,
}
