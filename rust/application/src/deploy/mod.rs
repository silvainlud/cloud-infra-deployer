//! Proxy de déploiement : cas d'usage `POST /v1/deployments`, lecture et rollback.

mod application_pipeline;
pub mod diagnostic;
pub mod fakes;
pub mod github_pipelines;
pub mod ports;
mod service;

pub use application_pipeline::{DeployApplicationPipeline, DEPLOY_APPLICATION};
pub use diagnostic::diagnose_resource;
pub use ports::{
    AuditEntry, CoolifyDeployer, CoolifyDeployment, CoolifyError, DeployStateStore, Journal,
    RequestMeta, TokenError, TokenVerifier,
};
pub use service::{
    ApplicationView, Created, DeployError, DeploymentService, DeploymentView, ServiceOptions,
    ServiceParts, MANUAL_REPOSITORY,
};
