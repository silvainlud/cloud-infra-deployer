//! Adaptateurs : implémentations concrètes des ports de la couche application.

pub mod backup_http;
pub mod coolify_deployer;
pub mod coolify_http;
pub mod databasus_http;
pub mod deploy_state_fs;
pub mod depot_fs;
pub mod github_oidc;
pub mod healthchecks_http;
pub mod journal_tracing;
pub mod oidc;
pub mod repo_fs;
pub mod store_fs;
pub mod zerobyte_http;

pub use coolify_deployer::HttpCoolifyDeployer;
pub use coolify_http::HttpCoolify;
pub use databasus_http::HttpDatabasus;
pub use deploy_state_fs::FsDeployStateStore;
pub use depot_fs::FsDepot;
pub use github_oidc::{GithubOidcVerifier, HttpJwks};
pub use healthchecks_http::{HttpHealthchecks, HttpHealthchecksFactory};
pub use journal_tracing::TracingJournal;
pub use repo_fs::FsInfraRepo;
pub use store_fs::{FsRunStore, MemRunStore};
pub use zerobyte_http::HttpZerobyte;
