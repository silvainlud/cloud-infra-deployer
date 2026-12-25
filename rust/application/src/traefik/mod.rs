//! Synchronisation Traefik : un service Coolify éphémère par serveur exécute `traefik-writer`, et le compose du proxy peut être
//! remplacé avec contrôle de santé et retour arrière automatique.

pub mod manager;
pub mod ports;
mod proxy_update;

pub use manager::{
    LotCible, Operation, ProxyOutcome, ProxyRequest, SyncRequest, TargetResult, TraefikError,
    TraefikManager, STATE_FAILED, STATE_RUNNING, STATE_SUCCEEDED,
};
pub use ports::{CreateService, ProxyState, ServiceInfo, TraefikCoolify};
