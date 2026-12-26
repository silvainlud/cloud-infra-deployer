//! Proxy de déploiement : cas d'usage `POST /v1/deployments`, lecture et rollback.

mod application_pipeline;
pub mod diagnostic;
pub mod fakes;
pub mod github_pipelines;
pub mod ports;
mod resume;
mod service;

pub use application_pipeline::{
    DeployApplicationPipeline, ReadApplicationsPipeline, UnlockPipeline, DEPLOY_APPLICATION,
    READ_APPLICATIONS, UNLOCK,
};
pub use diagnostic::diagnose_resource;
pub use ports::{
    AuditEntry, Checkpoint, CoolifyDeployer, CoolifyDeployment, CoolifyError, DeployStateStore,
    Journal, RequestMeta, SelfIdentity, SelfProbe, TokenError, TokenVerifier,
};
pub use resume::follow_after_restart;
pub use service::{
    ApplicationView, Created, DeployError, DeploymentService, DeploymentView, LockView,
    ServiceOptions, ServiceParts, MANUAL_REPOSITORY,
};
