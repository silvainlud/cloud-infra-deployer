//! Gestion des clients Keycloak (étapes 1 et 2 de `docs/rust/KEYCLOAK-CLIENTS.md`) : inventaire en lecture seule, classification,
//! liens client → ressource déduits du dépôt. Aucune écriture dans Keycloak à ce stade : le port ne sait que lire.

mod drafts;
mod fake;
mod pipelines;
mod ports;
mod service;

pub use drafts::KeycloakLinkDrafts;
pub use fake::{FakeConfigSource, FakeKeycloak};
pub use pipelines::{
    KeycloakLinkPipeline, KeycloakLinkPrPipeline, KeycloakLinkRemovePipeline, KeycloakPlanPipeline,
    KeycloakReadPipeline,
};
pub use ports::{
    ConfigSource, KeycloakConfig, KeycloakError, KeycloakReader, Lien, StackDeclaration,
};
pub use service::{KeycloakService, LienError, LienPrepare};
