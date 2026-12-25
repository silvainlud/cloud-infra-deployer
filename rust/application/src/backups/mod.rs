//! Synchronisation des sauvegardes : ports (Healthchecks, Databasus, Zerobyte, lecture des variables Coolify), faux en mémoire et
//! cas d'usage de réconciliation (idempotent, simulation par défaut).

pub mod databasus;
pub mod error;
pub mod fake_zerobyte;
pub mod fakes;
pub mod healthchecks;
pub mod manager;
pub mod overview;
pub mod sync;
pub mod variables;
pub mod zerobyte;

pub use databasus::DatabasusPort;
pub use error::BackupError;
pub use healthchecks::{
    resolve_channels, Channel, Check, HealthchecksFactory, HealthchecksPort, Spec, TAG_CRONS,
    TAG_MANAGED, WORD_FAILURE, WORD_SUCCESS,
};
pub use manager::{BackupManager, DepsFactory, LaunchError, Operation, SyncRequest};
pub use sync::{
    action, missing_secrets, synchronize, Element, EnvFn, Origin, ProjectInfo, Report, SinkHandle,
    StepSink, SyncDeps, SyncOptions,
};
pub use variables::{VarError, VarValue, VariableReader};
