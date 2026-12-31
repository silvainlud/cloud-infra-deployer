//! Ports sortants : ce dont les cas d'usage ont besoin, implémentés par les adaptateurs.

use crate::AppError;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_domain::{Catalog, CoolifyInventory, DockerImageDeclaration, NetworkDiagram, Run};

/// Lecture seule du dépôt cloud-infra.
#[async_trait]
pub trait InfraRepo: Send + Sync {
    async fn catalog(&self) -> Result<Catalog, AppError>;
    async fn diagram(&self) -> Result<NetworkDiagram, AppError>;
    /// Références Docker déclarées dans les Compose et règles facultatives du dépôt.
    async fn docker_images(&self) -> Result<Vec<DockerImageDeclaration>, AppError> {
        Ok(vec![])
    }
    /// Révision du clone lu à l'instant de l'appel (le lien `current` de git-sync est résolu à chaque appel). `None` si inconnue.
    async fn revision(&self) -> Result<Option<crate::depot::RepoRevision>, AppError> {
        Ok(None)
    }
    /// Labels de routage Traefik **déclarés** par les compose du dépôt (configuration déclarée, pas l'état déployé).
    async fn routage_compose(
        &self,
    ) -> Result<Vec<deployer_domain::domaines::RoutageCompose>, AppError> {
        Ok(vec![])
    }
    /// Section `domaines` du DNS Headscale du dépôt ; non vérifiable si le fichier est absent ou invalide.
    async fn headscale(&self) -> deployer_domain::domaines::Headscale {
        deployer_domain::domaines::Headscale::NonVerifiable(
            "lecture du dépôt indisponible".to_string(),
        )
    }
    /// Tous les `.coolify.yaml` du dépôt (texte brut, dossier relatif à `src/`), pour la conformité des liaisons.
    async fn link_files(&self) -> Result<Vec<deployer_domain::coolify_link::LinkFile>, AppError> {
        Ok(vec![])
    }
}

/// Synchronise le clone lu avec le dépôt distant (git fetch en lecture seule). Aucun secret ne sort de l'adaptateur.
#[async_trait]
pub trait RepoSync: Send + Sync {
    /// `Some(raison)` quand le déclenchement n'est pas configuré.
    fn unavailable(&self) -> Option<String>;
    /// Origine (schéma, hôte, port) de la cible, sans chemin ni paramètre : affichable et journalisable.
    fn target(&self) -> Option<String>;
    async fn trigger(&self) -> Result<crate::depot::SyncOutcome, String>;
    /// Instant de la dernière synchronisation réussie dans ce processus (même sans nouveau commit) ; `None` si aucune n'a eu lieu.
    fn last_success(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        None
    }
}

/// Lecture seule de l'API Coolify, par équipe (nom du couple `COOLIFY_<NOM>_*`).
/// Ne renvoie jamais d'erreur globale : une équipe illisible est consignée dans `unreachable`.
#[async_trait]
pub trait CoolifyReader: Send + Sync {
    /// Équipes dont l'accès est configuré (jetons côté serveur uniquement) : sert à lister les ressources à lier.
    fn teams(&self) -> Vec<String> {
        vec![]
    }
    async fn inventory(&self, teams: &[String]) -> CoolifyInventory;
    /// Domaines configurés dans Coolify (applications, services Compose et leurs sous-services). Une équipe illisible est consignée
    /// dans `equipes_indisponibles` ; une ressource dont les domaines ne se lisent pas est « non vérifiable », jamais « sans domaine ».
    async fn domaines(&self, teams: &[String]) -> deployer_domain::domaines::InventaireDomaines {
        deployer_domain::domaines::InventaireDomaines {
            ressources: vec![],
            equipes_indisponibles: teams
                .iter()
                .map(|t| {
                    (
                        t.clone(),
                        "lecture des domaines Coolify indisponible".to_string(),
                    )
                })
                .collect(),
            lu_a: chrono::Utc::now().to_rfc3339(),
        }
    }
    /// Ressources avec Base Directory, serveur, projet et environnement (contrôle des `.coolify.yaml`). Lecture seule.
    async fn observed(&self, teams: &[String]) -> deployer_domain::coolify_link::ObservedInventory {
        deployer_domain::coolify_link::ObservedInventory {
            resources: vec![],
            unreachable: teams
                .iter()
                .map(|t| {
                    (
                        t.clone(),
                        "lecture détaillée de Coolify indisponible".to_string(),
                    )
                })
                .collect(),
        }
    }
}

#[async_trait]
pub trait RunStore: Send + Sync {
    async fn save(&self, run: &Run) -> Result<(), AppError>;
    async fn get(&self, id: &str) -> Result<Option<Run>, AppError>;
    /// Les plus récents d'abord.
    async fn list(&self, limit: usize) -> Result<Vec<Run>, AppError>;
    /// Runs « en cours » de CE processus qui portent un point de reprise : à reprendre au démarrage (voir `RunService::resume_pending`).
    async fn resumable(&self) -> Result<Vec<Run>, AppError> {
        Ok(vec![])
    }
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
