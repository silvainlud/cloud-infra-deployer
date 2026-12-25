//! Proxy de déploiement : liste blanche `ressources.yaml`, autorisation des jetons GitHub, état des déploiements.
//!
//! Tout est pur : l'heure et les observations de Coolify arrivent en paramètres.

pub mod authz;
pub mod claims;
pub mod ratelimit;
pub mod record;
pub mod resources;

pub use authz::{authorize, Denied};
pub use claims::Claims;
pub use ratelimit::RateLimiter;
pub use record::{
    apply_coolify_state, evaluate_health, DeployState, DeployStatus, Observation, Record,
    Termination, HEALTHY,
};
pub use resources::{ConfigError, Resource, ResourcesConfig, ServerRef, Variable, DEFAULT_REFS};
