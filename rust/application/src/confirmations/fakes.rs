//! Doubles en mémoire pour les tests (et le développement sans jeton GitHub).

use super::*;
use crate::AppError;
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_domain::confirmations::Decision;
use std::sync::Mutex;

#[derive(Default)]
pub struct FakeConfigSource {
    files: Mutex<Vec<SourceFile>>,
}

impl FakeConfigSource {
    pub fn with(files: &[(&str, &str)]) -> Self {
        let s = Self::default();
        s.set(files);
        s
    }
    pub fn set(&self, files: &[(&str, &str)]) {
        *self.files.lock().unwrap() = files
            .iter()
            .map(|(p, c)| SourceFile {
                path: (*p).into(),
                content: (*c).into(),
            })
            .collect();
    }
}

#[async_trait]
impl ConfigSource for FakeConfigSource {
    async fn files(&self) -> Result<Vec<SourceFile>, AppError> {
        Ok(self.files.lock().unwrap().clone())
    }
}

#[derive(Default)]
pub struct MemDraftStore {
    rows: Mutex<Vec<StoredDecision>>,
}

impl DraftStore for MemDraftStore {
    fn list(&self) -> Result<Vec<StoredDecision>, AppError> {
        Ok(self.rows.lock().unwrap().clone())
    }
    fn set(
        &self,
        item_id: &str,
        file: &str,
        decision: Option<Decision>,
        by: &str,
        at: DateTime<Utc>,
    ) -> Result<(), AppError> {
        let mut g = self.rows.lock().unwrap();
        g.retain(|r| r.item_id != item_id);
        if let Some(decision) = decision {
            g.push(StoredDecision {
                item_id: item_id.into(),
                file: file.into(),
                decision,
                decided_by: by.into(),
                decided_at: at,
                pr_url: None,
            });
        }
        Ok(())
    }
    fn mark_proposed(&self, item_ids: &[String], pr_url: &str) -> Result<(), AppError> {
        for r in self.rows.lock().unwrap().iter_mut() {
            if item_ids.contains(&r.item_id) {
                r.pr_url = Some(pr_url.into());
            }
        }
        Ok(())
    }
}

/// Publieur factice : enregistre les propositions, ne contacte personne.
pub struct FakePullRequests {
    pub available: bool,
    pub fail_with: Mutex<Option<PublishError>>,
    pub proposals: Mutex<Vec<Proposal>>,
}

impl Default for FakePullRequests {
    fn default() -> Self {
        Self {
            available: true,
            fail_with: Mutex::new(None),
            proposals: Mutex::new(vec![]),
        }
    }
}

impl FakePullRequests {
    pub fn unavailable() -> Self {
        Self {
            available: false,
            ..Self::default()
        }
    }
}

#[async_trait]
impl PullRequestPublisher for FakePullRequests {
    fn status(&self) -> PublisherStatus {
        PublisherStatus {
            disponible: self.available,
            raison: (!self.available).then(|| "DEPLOY_GITHUB_TOKEN n'est pas défini".to_string()),
            depot: "silvainlud/cloud-infra".into(),
            base: "main".into(),
        }
    }
    async fn propose(&self, p: &Proposal) -> Result<ProposedPullRequest, PublishError> {
        if !self.available {
            return Err(PublishError::Unavailable("jeton absent".into()));
        }
        if let Some(e) = self.fail_with.lock().unwrap().clone() {
            return Err(e);
        }
        let mut g = self.proposals.lock().unwrap();
        g.push(p.clone());
        let number = g.len() as u64;
        Ok(ProposedPullRequest {
            url: format!("https://github.com/silvainlud/cloud-infra/pull/{number}"),
            number,
            branch: p.branch.clone(),
        })
    }
}
