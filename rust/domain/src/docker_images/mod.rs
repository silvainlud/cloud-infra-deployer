pub mod duration;
pub mod versions;

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockerImageUpdatePolicy {
    Major,
    Minor,
    Patch,
    None,
}

impl Default for DockerImageUpdatePolicy {
    fn default() -> Self {
        Self::Major
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ImageUpdateStatus {
    UpdateAvailable,
    UpToDate,
    PolicyBlocked,
    PolicyDisabled,
    NotComparable,
    RegistryUnavailable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DockerImageDeclaration {
    pub stack: String,
    pub service: String,
    pub reference: String,
    pub repository: String,
    pub current_tag: Option<String>,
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
