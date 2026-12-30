//! Ports de l'inventaire des images : cache non durable, registres, worker d'analyse, variables.

use async_trait::async_trait;
use deployer_domain::docker_images::scan::{SbomOutcome, ScanReport, ScanTarget};
use deployer_domain::docker_images::view::{RepositoryTags, ResolvedImage};
use std::time::Duration;

/// Cache clé/valeur **non durable** (Redis) : sa perte ne perd aucune donnée de référence.
#[async_trait]
pub trait ImageCache: Send + Sync {
    /// `memory` ou `redis` : affiché pour que le cache de processus ne soit pas pris pour le cache partagé.
    fn kind(&self) -> &'static str;
    async fn get(&self, key: &str) -> Result<Option<String>, String>;
    async fn set(&self, key: &str, value: &str, ttl: Duration) -> Result<(), String>;
    /// Verrou court d'exclusion entre instances (`SET NX PX`). `true` si obtenu.
    async fn try_lock(&self, key: &str, owner: &str, ttl: Duration) -> Result<bool, String>;
    async fn unlock(&self, key: &str, owner: &str) -> Result<(), String>;
}

/// Consultation anonyme des registres, en lecture seule.
#[async_trait]
pub trait DockerImageRegistry: Send + Sync {
    /// Tags du dépôt avec leur date de publication lorsque le registre l'expose.
    async fn tags(&self, repository: &str) -> Result<RepositoryTags, String>;
    /// Digest du manifeste de la plateforme pour un tag ou un digest. Une plateforme absente ou non identifiable est une erreur.
    async fn resolve(
        &self,
        repository: &str,
        reference: &str,
        platform: &str,
    ) -> Result<ResolvedImage, String>;
}

/// Appels du worker Trivy (API HTTP authentifiée) : un SBOM d'abord, l'image en repli.
#[async_trait]
pub trait ImageScanner: Send + Sync {
    async fn scan_sbom(&self, target: &ScanTarget) -> Result<SbomOutcome, String>;
    async fn scan_image(&self, target: &ScanTarget) -> Result<ScanReport, String>;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VariableLookup {
    Value(String),
    /// Présente, mais Coolify ne renvoie pas la valeur (masquée, sensible, affichée une fois).
    Masked,
    Absent,
    Unavailable(String),
}

/// Application déployée par le deployer (`ressources.yaml`) dont la variable porte le tag.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManagedApplication {
    pub alias: String,
}

#[async_trait]
pub trait ImageVariables: Send + Sync {
    /// Applications du deployer dont la variable de version porte ce nom.
    async fn managed_applications(&self, variable: &str)
        -> Result<Vec<ManagedApplication>, String>;
    /// Valeur courante de la variable d'une application du deployer, lue dans Coolify.
    async fn managed_value(&self, application: &str, variable: &str) -> VariableLookup;
    /// Valeur de la variable dans le contexte Coolify de la ressource de la stack (jamais les variables partagées).
    async fn resource_value(&self, stack: &str, variable: &str) -> VariableLookup;
}

/// Historique Git d'un service dans un fichier Compose (lecture seule).
#[async_trait]
pub trait ImageHistory: Send + Sync {
    /// Les limites (clone superficiel, historique inaccessible) sont rapportées dans `limits`, jamais des erreurs.
    async fn history(
        &self,
        file: &str,
        service: &str,
    ) -> deployer_domain::docker_images::history::HistoryReport;
}

/// Lecture d'un fichier du dépôt (chemin relatif à la racine), pour l'assistant de pull request.
#[async_trait]
pub trait ImageFiles: Send + Sync {
    async fn read(&self, path: &str) -> Result<Option<String>, String>;
}
