//! Adaptateur entrant HTTP : API JSON, session OIDC, fichiers statiques du front.

pub mod access;
pub mod access_api;
pub mod access_boot;
pub mod auth;
pub mod backups_ui;
pub mod cli;
pub mod cli_backups;
pub mod cli_clusters;
pub mod cli_crons;
pub mod cli_keycloak;
pub mod cluster_api;
pub mod compliance_api;
pub mod config;
pub mod confirmations_api;
pub mod depot_api;
pub mod docs;
pub mod dotenv_local;
pub mod endpoints;
pub mod gateway;
pub mod gateway_config;
pub mod icones;
pub mod images_api;
pub mod keycloak_api;
pub mod read_scope;
pub mod routes;
pub mod run_links;
pub mod self_probe;
pub mod status;
pub mod tasks_api;
pub mod traefik_repo;
pub mod urls;

pub use auth::{AccessModel, AuthMode, Sessions};
pub use config::Config;
pub use gateway::{gateway_router, GatewayState};
pub use routes::{router, AppState};
