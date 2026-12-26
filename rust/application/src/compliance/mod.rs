//! Menu « Conformité » : deux brouillons **distincts**, chacun avec son suivi (compte, aperçu du diff, dernière pull request) et sa
//! propre pull request : les liaisons `.coolify.yaml` et les confirmations. Aucun changement de l'un n'entre dans la PR de l'autre.
//!
//! cloud-infra n'est jamais écrit directement : les sources produisent des `FileChange` (avant/après) et seul le port
//! `PullRequestPublisher` les publie, sur une branche `liens-coolify/…` ou `confirmations/…` (`conformite/…` accepté pour les anciennes).

mod links;
mod tracking;

pub use links::{
    DraftState, LinkDraft, LinkDraftStore, LinksLocal, LinksOverview, LinksService, LinksStep,
    LinksSummary, StackView,
};
pub use tracking::{ComplianceService, FileDiffView, Portee, SourceTracking, Tracking};

use crate::confirmations::{ConfirmationService, FileChange};
use crate::AppError;
use async_trait::async_trait;
use chrono::{DateTime, Utc};

/// Modifications en attente d'une source.
#[derive(Debug, Clone, Default)]
pub struct Pending {
    /// Nombre de changements (décisions, stacks) que la pull request porterait.
    pub nombre: usize,
    /// Identifiants à marquer « proposés » une fois la pull request créée.
    pub ids: Vec<String>,
    pub changes: Vec<FileChange>,
    /// Texte markdown ajouté au corps de la pull request.
    pub notes: String,
    /// Le brouillon ne s'applique plus au dépôt (obsolète) : la source est exclue et l'erreur affichée.
    pub erreur: Option<String>,
}

/// Une source de modifications de cloud-infra.
#[async_trait]
pub trait ChangeSource: Send + Sync {
    fn id(&self) -> &'static str;
    fn libelle(&self) -> &'static str;
    async fn pending(&self) -> Result<Pending, AppError>;
    async fn mark_proposed(&self, ids: &[String], pr_url: &str) -> Result<(), AppError>;
    /// Dernière pull request proposée par cette source (date, lien).
    async fn last_pr(&self) -> Result<Option<(DateTime<Utc>, String)>, AppError>;
}

#[async_trait]
impl ChangeSource for ConfirmationService {
    fn id(&self) -> &'static str {
        "confirmations"
    }
    fn libelle(&self) -> &'static str {
        "Confirmations"
    }
    async fn pending(&self) -> Result<Pending, AppError> {
        ConfirmationService::pending(self).await
    }
    async fn mark_proposed(&self, ids: &[String], pr_url: &str) -> Result<(), AppError> {
        ConfirmationService::mark_proposed(self, ids, pr_url)
    }
    async fn last_pr(&self) -> Result<Option<(DateTime<Utc>, String)>, AppError> {
        ConfirmationService::last_pr(self)
    }
}

#[cfg(test)]
mod tests;
