//! Proxy de déploiement : cas d'usage `POST /v1/deployments`, lecture et rollback.

pub mod diagnostic;
pub mod fakes;
pub mod ports;
mod service;

pub use diagnostic::diagnose_resource;
pub use ports::{
    AuditEntry, CoolifyDeployer, CoolifyDeployment, CoolifyError, DeployStateStore, Journal,
    RequestMeta, TokenError, TokenVerifier,
};
pub use service::{
    Created, DeployError, DeploymentService, DeploymentView, ServiceOptions, ServiceParts,
};
