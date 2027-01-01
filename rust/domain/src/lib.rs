//! Domaine du deployer : types et règles pures, sans entrée/sortie.
//!
//! Rien ici ne dépend d'un framework web, d'un client HTTP ni du système de fichiers.

pub mod access;
pub mod backups;
pub mod cluster;
pub mod confirmations;
pub mod consistency;
pub mod coolify_link;
pub mod crons;
pub mod deploy;
pub mod diagram;
pub mod docker_images;
pub mod domaines;
pub mod finding;
pub mod identity;
pub mod keycloak;
pub mod logos;
pub mod run;
pub mod stack;
pub mod traefik;

pub use consistency::{check_consistency, ConsistencyInput};
pub use diagram::{Flow, NetworkDiagram, Port, Storage, Via};
pub use docker_images::{
    DockerImage, DockerImageDeclaration, DockerImageInventory, DockerImageUpdatePolicy,
    ImageUpdateStatus, MinAgeSource,
};
pub use finding::{Finding, Severity};
pub use identity::{sanitize_picture, Action, Identity, Policy, Role};
pub use run::{
    InputSpec, Level, PipelineSpec, Report, Resume, Run, RunStatus, StepElement, StepReport,
    StepStatus, TraceEvent, Trigger, RESUME_REDEPLOY, RESUME_STEP_TRIGGERED,
};
pub use stack::{
    Catalog, CoolifyInventory, CoolifyKind, CoolifyLink, CoolifyLinkEntry, CoolifyResource,
    Endpoint, Node,
};
