//! Adaptateur entrant HTTP : API JSON, session OIDC, fichiers statiques du front.

pub mod auth;
pub mod config;
pub mod docs;
pub mod routes;

pub use auth::{AuthMode, Sessions};
pub use config::Config;
pub use routes::{router, AppState};
