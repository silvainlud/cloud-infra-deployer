//! Adaptateurs : implémentations concrètes des ports de la couche application.

pub mod coolify_http;
pub mod oidc;
pub mod repo_fs;
pub mod store_fs;

pub use coolify_http::HttpCoolify;
pub use repo_fs::FsInfraRepo;
pub use store_fs::{FsRunStore, MemRunStore};
