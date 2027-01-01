//! Gestion des clients Keycloak (étapes 1 et 2 de `docs/rust/KEYCLOAK-CLIENTS.md`) : inventaire en lecture seule, classification,
//! liens client → ressource déduits du dépôt. Aucune écriture dans Keycloak à ce stade : le port ne sait que lire.

mod drafts;
mod fake;
mod pipelines;
mod ports;
mod service;

pub use drafts::KeycloakLinkDrafts;
pub use fake::{
    FakeConfigSource, FakeCoolifyVariables, FakeKeycloak, FakeSecrets, FakeWriter, MemAudit,
    MemPlanStore,
};
pub use pipelines::{
    KeycloakAdoptionPipeline, KeycloakApplyPipeline, KeycloakInjectionPipeline,
    KeycloakLinkPipeline, KeycloakLinkPrPipeline, KeycloakLinkRemovePipeline, KeycloakPlanPipeline,
    KeycloakReadPipeline, KeycloakResyncPipeline, KeycloakSuppressionPipeline,
    KeycloakSuppressionPreparationPipeline,
};
pub use ports::{
    AuditStore, ConfigSource, Constat, CoolifyVariables, EtatVariable, KeycloakConfig,
    KeycloakError, KeycloakReader, KeycloakSecrets, KeycloakWriter, Lien, LogoKeycloak, PlanStore,
    RessourceCoolify, StackDeclaration,
};
pub use service::{
    ConfirmationSuppression, FicheClient, ImpactSuppression, KeycloakService, LienError,
    LienPrepare, LigneVariable, ResyncApercu, ResyncPrepare,
};
