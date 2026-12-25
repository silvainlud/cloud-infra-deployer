//! Synchronisation des sauvegardes : ports (Healthchecks, Databasus, Zerobyte, lecture des variables Coolify), faux en mémoire et
//! cas d'usage de réconciliation (idempotent, simulation par défaut).

pub mod databasus;
pub mod error;
pub mod fakes;
pub mod healthchecks;

pub use databasus::DatabasusPort;
pub use error::BackupError;
pub use healthchecks::{
    resolve_channels, Channel, Check, HealthchecksFactory, HealthchecksPort, Spec, TAG_CRONS,
    TAG_MANAGED, WORD_FAILURE, WORD_SUCCESS,
};
