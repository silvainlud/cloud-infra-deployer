pub mod duration;
pub mod edit;
pub mod history;
pub mod references;
pub mod scan;
pub mod versions;
pub mod view;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerImageUpdatePolicy {
    #[default]
    Major,
    Minor,
    Patch,
    None,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageUpdateStatus {
    /// Recherche de versions pas encore disponible.
    Pending,
    UpdateAvailable,
    UpToDate,
    PolicyBlocked,
    PolicyDisabled,
    /// Registre autre que Docker Hub : exclu tant qu'aucun jeton ou configuration n'est prévu pour lui.
    RegistryExcluded,
    NotComparable,
    RegistryUnavailable,
    /// `latest` : à jour par convention, sans preuve qu'une version immuable soit à jour.
    LatestByConvention,
    /// Une version autorisée par la règle existe mais est trop récente (âge minimal).
    AgeBlocked,
    /// Tag piloté par une variable sans valeur exploitable.
    VariableUnresolved,
}

/// Origine de l'âge minimal applicable à une image.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MinAgeSource {
    /// Valeur intégrée (2 jours), sans réglage dans `docker-images.yaml`.
    BuiltIn,
    /// `defaults.min_age`.
    Default,
    /// `images.<image>.min_age`.
    Image,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerImageDeclaration {
    pub stack: String,
    pub service: String,
    /// Fichier Compose relatif à la racine du dépôt (`src/data2/immich/compose.yaml`).
    pub file: String,
    /// Âge minimal de publication d'un tag avant suggestion, en secondes (0 : pas d'attente).
    pub min_age_seconds: i64,
    pub min_age_source: MinAgeSource,
    /// Scan de vulnérabilités activé pour cette image (`scan`, vrai par défaut).
    pub scan: bool,
    pub reference: String,
    pub repository: String,
    pub current_tag: Option<String>,
    /// Expression de variable occupant le tag (`${VERSION}`), sinon `None`.
    pub tag_expression: Option<String>,
    /// Digest déclaré (`image@sha256:…`), sinon `None`.
    pub digest: Option<String>,
    pub update_policy: DockerImageUpdatePolicy,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerImage {
    pub stack: String,
    pub service: String,
    pub reference: String,
    pub repository: String,
    pub current_tag: Option<String>,
    pub latest_tag: Option<String>,
    pub suggested_tag: Option<String>,
    pub update_policy: DockerImageUpdatePolicy,
    pub status: ImageUpdateStatus,
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerImageInventory {
    pub generated_at: DateTime<Utc>,
    pub images: Vec<DockerImage>,
}
