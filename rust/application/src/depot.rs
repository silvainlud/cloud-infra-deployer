//! Fraîcheur du clone cloud-infra lu par le service (clone git-sync mis à jour régulièrement).

use crate::ports::{InfraRepo, RepoSync};
use crate::AppError;
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::sync::Arc;

/// Révision du clone lu.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RepoRevision {
    pub sha: String,
    pub court: String,
    /// Sujet du commit (absent si le binaire git est indisponible).
    pub sujet: Option<String>,
    /// Date du commit ou, à défaut, de la dernière mise à jour du clone (voir `date_source`).
    pub date: Option<DateTime<Utc>>,
    /// `commit` (date du commit) ou `fichier` (date de modification de HEAD : repli sans git).
    pub date_source: String,
    /// Nom de la cible du lien `current` (worktree git-sync), si le dépôt est servi par un lien.
    pub cible: Option<String>,
}

/// Résultat d'une synchronisation du clone lu.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct SyncOutcome {
    /// Révision lue après la synchronisation (inconnue pour un déclenchement distant : le webhook ne renvoie rien).
    pub sha: Option<String>,
    /// `Some(false)` : le clone était déjà à jour ; `None` : inconnu.
    pub changed: Option<bool>,
}

pub const DEFAULT_MAX_AGE_SECS: i64 = 15 * 60;

#[derive(Debug, Clone, Serialize)]
pub struct DepotState {
    pub revision: Option<RepoRevision>,
    /// Âge de la fraîcheur : temps écoulé depuis la dernière synchronisation réussie du clone (`age_source` = `synchronisation`) ;
    /// à défaut (aucune synchronisation dans ce processus), depuis la date du commit lu (`commit`) ou du fichier HEAD (`fichier`).
    pub age_secondes: Option<i64>,
    /// `synchronisation`, `commit` ou `fichier` : d'où vient `age_secondes`.
    pub age_source: Option<String>,
    /// Dernière synchronisation réussie, même sans nouveau commit.
    pub derniere_synchro: Option<DateTime<Utc>>,
    pub seuil_secondes: i64,
    /// Clone plus vieux que le seuil : les données affichées peuvent être périmées.
    pub perime: bool,
    pub synchro: SyncState,
}

#[derive(Debug, Clone, Serialize)]
pub struct SyncState {
    pub disponible: bool,
    pub raison: Option<String>,
    /// Origine de la cible (jamais le chemin ni les paramètres).
    pub cible: Option<String>,
}

pub struct DepotService {
    repo: Arc<dyn InfraRepo>,
    sync: Arc<dyn RepoSync>,
    max_age: Duration,
    webhook_secret: Option<String>,
}

/// Seuil lu dans `DEPLOYER_REPO_MAX_AGE` : un nombre de secondes, ou un nombre suivi de `s`, `m` ou `h` (`15m`).
pub fn parse_max_age(text: Option<&str>) -> Result<Duration, String> {
    let Some(t) = text.map(str::trim).filter(|t| !t.is_empty()) else {
        return Ok(Duration::seconds(DEFAULT_MAX_AGE_SECS));
    };
    let (num, mult) = match t.chars().last() {
        Some('s') => (&t[..t.len() - 1], 1),
        Some('m') => (&t[..t.len() - 1], 60),
        Some('h') => (&t[..t.len() - 1], 3600),
        _ => (t, 1),
    };
    match num.trim().parse::<i64>() {
        Ok(n) if n > 0 => Ok(Duration::seconds(n * mult)),
        _ => Err(format!(
            "DEPLOYER_REPO_MAX_AGE « {t} » invalide : attendu un nombre de secondes ou 15m, 2h"
        )),
    }
}

impl DepotService {
    pub fn new(repo: Arc<dyn InfraRepo>, sync: Arc<dyn RepoSync>, max_age: Duration) -> Self {
        Self {
            repo,
            sync,
            max_age,
            webhook_secret: None,
        }
    }

    /// Secret partagé du webhook GitHub `push` (signature `X-Hub-Signature-256`) ; sans lui, le webhook est désactivé.
    pub fn with_webhook_secret(mut self, secret: Option<String>) -> Self {
        self.webhook_secret = secret.filter(|s| !s.is_empty());
        self
    }

    /// Raison pour laquelle aucune synchronisation n'est possible (non configurée), sinon `None`.
    pub fn sync_unavailable(&self) -> Option<String> {
        self.sync.unavailable()
    }

    pub fn webhook_secret(&self) -> Option<&str> {
        self.webhook_secret.as_deref()
    }

    pub async fn state(&self, now: DateTime<Utc>) -> Result<DepotState, AppError> {
        let revision = self.repo.revision().await?;
        // La fraîcheur est l'heure de la dernière synchronisation réussie : un dépôt sans commit récent n'est pas périmé pour autant.
        let last = self.sync.last_success();
        let (reference, source) = match (last, revision.as_ref()) {
            (Some(t), _) => (Some(t), Some("synchronisation".to_string())),
            (None, Some(r)) => (r.date, r.date.map(|_| r.date_source.clone())),
            (None, None) => (None, None),
        };
        let age = reference.map(|d| (now - d).num_seconds().max(0));
        Ok(DepotState {
            perime: age.is_some_and(|a| a > self.max_age.num_seconds()),
            age_secondes: age,
            age_source: source,
            derniere_synchro: last,
            seuil_secondes: self.max_age.num_seconds(),
            revision,
            synchro: SyncState {
                disponible: self.sync.unavailable().is_none(),
                raison: self.sync.unavailable(),
                cible: self.sync.target(),
            },
        })
    }

    /// Point d'entrée réutilisable (bouton, tâche, webhook, minuteur) : synchronise le clone lu, ou explique pourquoi c'est impossible.
    pub async fn sync_now(&self) -> Result<SyncOutcome, String> {
        if let Some(r) = self.sync.unavailable() {
            return Err(r);
        }
        self.sync.trigger().await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use async_trait::async_trait;
    use deployer_domain::{Catalog, NetworkDiagram};

    struct Repo(Option<RepoRevision>);
    #[async_trait]
    impl InfraRepo for Repo {
        async fn catalog(&self) -> Result<Catalog, AppError> {
            unreachable!()
        }
        async fn diagram(&self) -> Result<NetworkDiagram, AppError> {
            unreachable!()
        }
        async fn revision(&self) -> Result<Option<RepoRevision>, AppError> {
            Ok(self.0.clone())
        }
    }
    struct Sync(Option<String>, Option<DateTime<Utc>>);
    #[async_trait]
    impl RepoSync for Sync {
        fn last_success(&self) -> Option<DateTime<Utc>> {
            self.1
        }
        fn unavailable(&self) -> Option<String> {
            self.0.clone()
        }
        fn target(&self) -> Option<String> {
            None
        }
        async fn trigger(&self) -> Result<SyncOutcome, String> {
            Ok(SyncOutcome::default())
        }
    }

    fn rev(date: Option<DateTime<Utc>>) -> RepoRevision {
        RepoRevision {
            sha: "a".repeat(40),
            court: "aaaaaaa".into(),
            sujet: Some("feat".into()),
            date,
            date_source: "commit".into(),
            cible: None,
        }
    }

    #[test]
    fn max_age_accepts_units_and_refuses_nonsense() {
        assert_eq!(parse_max_age(None).unwrap(), Duration::minutes(15));
        assert_eq!(parse_max_age(Some("90")).unwrap(), Duration::seconds(90));
        assert_eq!(parse_max_age(Some("2h")).unwrap(), Duration::hours(2));
        assert_eq!(parse_max_age(Some("5m")).unwrap(), Duration::minutes(5));
        assert!(parse_max_age(Some("0")).is_err());
        assert!(parse_max_age(Some("beaucoup")).is_err());
    }

    #[tokio::test]
    async fn a_clone_older_than_the_threshold_is_stale() {
        let now = Utc::now();
        let svc = |d| {
            DepotService::new(
                Arc::new(Repo(Some(rev(Some(d))))),
                Arc::new(Sync(Some("pas configuré".into()), None)),
                Duration::minutes(15),
            )
        };
        let fresh = svc(now - Duration::minutes(3)).state(now).await.unwrap();
        assert!(!fresh.perime && fresh.age_secondes == Some(180));
        let old = svc(now - Duration::minutes(40)).state(now).await.unwrap();
        assert!(old.perime);
        assert!(!old.synchro.disponible);
        assert_eq!(old.synchro.raison.as_deref(), Some("pas configuré"));
    }

    #[tokio::test]
    async fn an_unknown_revision_is_never_reported_stale() {
        let svc = DepotService::new(
            Arc::new(Repo(None)),
            Arc::new(Sync(None, None)),
            Duration::minutes(15),
        );
        let s = svc.state(Utc::now()).await.unwrap();
        assert!(s.revision.is_none() && !s.perime);
        assert!(svc.sync_now().await.is_ok());
    }

    #[tokio::test]
    async fn freshness_follows_the_last_sync_not_the_commit_date() {
        let now = Utc::now();
        let svc = DepotService::new(
            Arc::new(Repo(Some(rev(Some(now - Duration::hours(5)))))),
            Arc::new(Sync(None, Some(now - Duration::minutes(2)))),
            Duration::minutes(15),
        );
        let s = svc.state(now).await.unwrap();
        assert!(!s.perime, "un vieux commit n'est pas un clone périmé");
        assert_eq!(s.age_secondes, Some(120));
        assert_eq!(s.age_source.as_deref(), Some("synchronisation"));
        assert_eq!(s.derniere_synchro, Some(now - Duration::minutes(2)));
        let old = DepotService::new(
            Arc::new(Repo(Some(rev(Some(now))))),
            Arc::new(Sync(None, Some(now - Duration::minutes(40)))),
            Duration::minutes(15),
        );
        assert!(
            old.state(now).await.unwrap().perime,
            "synchro trop ancienne"
        );
    }
}
