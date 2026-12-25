//! Crons surveillés par Healthchecks que déclare un dépôt applicatif (`.cloud-infra/crons.yaml`) : schéma strict, validation, plan
//! résolu sans secret envoyé à la gateway, valeurs à écrire dans les fichiers de destination, édition minimale de ces fichiers.
//! Aucun accès disque : les vérifications de fichiers passent par `DestinationCheck`.

pub mod editor;
pub mod expression;
pub mod file;
pub mod paths;
pub mod plan;
pub mod targets;
pub mod validate;

pub use editor::apply_writes;
pub use expression::{parse_duration, validate_expression};
pub use file::{CronsFile, Defaults, Destination, FileCron};
pub use paths::{
    segments_yaml, validate_file_path, validate_path, YamlSegment, FORMAT_DOTENV,
    FORMAT_PROPERTIES, FORMAT_YAML, MAX_DESTINATION_BYTES,
};
pub use plan::{
    slug, validate_timezone, Plan, PlanCron, GRACE_MAX, GRACE_MIN, MAX_CRONS, PERIOD_MAX,
    PERIOD_MIN, SOURCE_TAG_PREFIX, TAG_MARK,
};
pub use targets::{targets, value_for, Target, Write};
pub use validate::{validate, DestinationCheck, Diagnostic, Options, Validation};
