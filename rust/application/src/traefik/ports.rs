//! Surface Coolify utilisée par la synchronisation Traefik (services éphémères et proxy d'un serveur).

use crate::deploy::CoolifyError;
use async_trait::async_trait;

/// Service à créer ; tout est fixé par la gateway (rien ne vient d'un client HTTP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CreateService {
    pub name: String,
    pub project_uuid: String,
    pub environment: String,
    pub server_uuid: String,
    /// YAML brut (encodé en base64 par l'adaptateur).
    pub compose: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceInfo {
    pub uuid: String,
    pub name: String,
    pub status: String,
}

/// Configuration en base et état du proxy d'un serveur.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxyState {
    pub kind: String,
    pub status: String,
    /// Vide si le jeton n'a pas le droit `read:sensitive`.
    pub configuration: String,
}

#[async_trait]
pub trait TraefikCoolify: Send + Sync {
    /// Crée et déploie immédiatement un service Docker Compose ; renvoie son uuid.
    async fn create_service(&self, s: CreateService) -> Result<String, CoolifyError>;
    /// Dernières lignes du sous-service `sub`.
    async fn service_logs(&self, uuid: &str, sub: &str, lines: u32)
        -> Result<String, CoolifyError>;
    /// Supprime le service, ses volumes et ses configurations (jamais le dossier hôte monté en bind).
    async fn delete_service(&self, uuid: &str) -> Result<(), CoolifyError>;
    async fn list_services(&self) -> Result<Vec<ServiceInfo>, CoolifyError>;
    async fn read_proxy(&self, server: &str) -> Result<ProxyState, CoolifyError>;
    async fn write_proxy_configuration(
        &self,
        server: &str,
        compose: &str,
    ) -> Result<(), CoolifyError>;
    async fn restart_proxy(&self, server: &str) -> Result<(), CoolifyError>;
}
