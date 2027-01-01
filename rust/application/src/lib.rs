//! Couche application : ports (traits) et cas d'usage. Dépend du domaine, jamais des adaptateurs.

pub mod access;
pub mod access_admin;
pub mod access_sync;
pub mod backups;
pub mod cluster;
pub mod compliance;
pub mod confirmations;
pub mod crons;
pub mod deploy;
pub mod depot;
pub mod domaines;
pub mod error;
pub mod images;
pub mod keycloak;
pub mod logos;
pub mod operations;
pub mod pipelines;
pub mod ports;
pub mod runs;
pub mod task_pipelines;
pub mod traefik;
pub mod views;

pub use error::AppError;
pub use images::DockerImageRegistry;
pub use pipelines::{
    ConsistencyPipeline, Pipeline, PipelineRegistry, RunContext, StepOutcome, StepTimer,
};
pub use ports::{Clock, CoolifyReader, InfraRepo, RepoSync, RunStore, SystemClock};
pub use runs::{RunPage, RunQuery, RunService, RunSort, RunVisibility, TaskError};
pub use views::{DiagramView, QueryService};
