//! Ports sortants : ce dont les cas d'usage ont besoin, implémentés par les adaptateurs.

use crate::AppError;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_domain::{Catalog, CoolifyInventory, NetworkDiagram, Run};

/// Lecture seule du dépôt cloud-infra.
#[async_trait]
pub trait InfraRepo: Send + Sync {
    async fn catalog(&self) -> Result<Catalog, AppError>;
    async fn diagram(&self) -> Result<NetworkDiagram, AppError>;
}

/// Lecture seule de l'API Coolify, par équipe (nom du couple `COOLIFY_<NOM>_*`).
/// Ne renvoie jamais d'erreur globale : une équipe illisible est consignée dans `unreachable`.
#[async_trait]
pub trait CoolifyReader: Send + Sync {
    async fn inventory(&self, teams: &[String]) -> CoolifyInventory;
}

#[async_trait]
pub trait RunStore: Send + Sync {
    async fn save(&self, run: &Run) -> Result<(), AppError>;
    async fn get(&self, id: &str) -> Result<Option<Run>, AppError>;
    /// Les plus récents d'abord.
    async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError>;
}

pub trait Clock: Send + Sync {
    fn now(&self) -> DateTime<Utc>;
}

pub struct SystemClock;
impl Clock for SystemClock {
    fn now(&self) -> DateTime<Utc> {
        Utc::now()
    }
}
