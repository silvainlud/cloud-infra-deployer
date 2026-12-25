use thiserror::Error;

#[derive(Debug, Error)]
pub enum AppError {
    #[error("introuvable : {0}")]
    NotFound(String),
    #[error("conflit : {0}")]
    Conflict(String),
    #[error("dépôt cloud-infra : {0}")]
    Repo(String),
    #[error("stockage : {0}")]
    Store(String),
    #[error("{0}")]
    Other(String),
}
