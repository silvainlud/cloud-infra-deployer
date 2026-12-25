use crate::AppError;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_domain::confirmations::Decision;
use serde::Serialize;

/// Fichier du dépôt cloud-infra (chemin relatif à la racine).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceFile {
    pub path: String,
    pub content: String,
}

/// Lecture seule des fichiers qui peuvent porter des éléments à confirmer.
#[async_trait]
pub trait ConfigSource: Send + Sync {
    async fn files(&self) -> Result<Vec<SourceFile>, AppError>;
}

/// Décision du brouillon.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredDecision {
    pub item_id: String,
    pub file: String,
    pub decision: Decision,
    pub decided_by: String,
    pub decided_at: DateTime<Utc>,
    /// Pull request qui porte déjà cette décision.
    pub pr_url: Option<String>,
}

/// Brouillon des décisions (SQLite en production).
pub trait DraftStore: Send + Sync {
    fn list(&self) -> Result<Vec<StoredDecision>, AppError>;
    /// `None` remet l'élément « en attente » (la décision est supprimée). Remplace une décision déjà proposée.
    fn set(
        &self,
        item_id: &str,
        file: &str,
        decision: Option<Decision>,
        by: &str,
        at: DateTime<Utc>,
    ) -> Result<(), AppError>;
    /// Rattache les décisions à la pull request qui les propose.
    fn mark_proposed(&self, item_ids: &[String], pr_url: &str) -> Result<(), AppError>;
}

/// Modification d'un fichier : contenu complet avant (lu) et après.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileChange {
    pub path: String,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposal {
    /// Branche à créer (jamais la branche de base).
    pub branch: String,
    pub title: String,
    pub body: String,
    pub commit_message: String,
    pub changes: Vec<FileChange>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProposedPullRequest {
    pub url: String,
    pub number: u64,
    pub branch: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PublishError {
    /// Jeton ou dépôt non configuré.
    Unavailable(String),
    /// Le dépôt distant ne correspond plus à ce que l'interface a lu : rien n'a été créé.
    Diverged(String),
    /// Refus ou panne de l'hébergeur.
    Remote(String),
}

impl std::fmt::Display for PublishError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PublishError::Unavailable(m) | PublishError::Diverged(m) | PublishError::Remote(m) => {
                f.write_str(m)
            }
        }
    }
}

/// Ce que l'interface peut dire du publieur, sans jamais exposer le jeton.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PublisherStatus {
    pub disponible: bool,
    pub raison: Option<String>,
    pub depot: String,
    pub base: String,
}

/// Seule voie d'écriture vers cloud-infra : une pull request.
#[async_trait]
pub trait PullRequestPublisher: Send + Sync {
    fn status(&self) -> PublisherStatus;
    async fn propose(&self, proposal: &Proposal) -> Result<ProposedPullRequest, PublishError>;
}
