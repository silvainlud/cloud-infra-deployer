//! Synchronisation de la configuration dynamique de Traefik : lots de fichiers, configuration `traefik.yaml`, compose du service
//! éphémère, validation du compose du proxy. Aucun accès disque ni réseau.

pub mod batch;
pub mod config;
pub mod exposition;
pub mod proxy;

pub use batch::*;
pub use config::*;
pub use proxy::*;
