//! Cas d'usage de consultation (diagramme, catalogue, dernier rapport).

use crate::ports::InfraRepo;
use crate::runs::RunService;
use crate::AppError;
use deployer_domain::{Catalog, Finding, NetworkDiagram, Report};
use serde::Serialize;
use std::sync::Arc;

#[derive(Debug, Serialize)]
pub struct DiagramView {
    pub diagram: NetworkDiagram,
    pub catalog: Catalog,
    /// Constats du dernier rapport de cohérence, pour surligner le diagramme.
    pub findings: Vec<Finding>,
    pub findings_run: Option<String>,
}

pub struct QueryService {
    repo: Arc<dyn InfraRepo>,
    runs: Arc<RunService>,
}

impl QueryService {
    pub fn new(repo: Arc<dyn InfraRepo>, runs: Arc<RunService>) -> Self {
        Self { repo, runs }
    }

    /// Catalogue des stacks, pour la résolution des périmètres.
    pub async fn catalog(&self) -> Result<Catalog, AppError> {
        self.repo.catalog().await
    }

    pub async fn diagram(&self) -> Result<DiagramView, AppError> {
        let diagram = self.repo.diagram().await?;
        let catalog = self.repo.catalog().await?;
        let last = self
            .runs
            .list(50)
            .await?
            .into_iter()
            .find(|r| r.pipeline == "verification-coherence" && r.report.is_some());
        let (findings, findings_run) = match last {
            Some(r) => (
                r.report
                    .map(|Report { findings, .. }| findings)
                    .unwrap_or_default(),
                Some(r.id),
            ),
            None => (vec![], None),
        };
        Ok(DiagramView {
            diagram,
            catalog,
            findings,
            findings_run,
        })
    }
}
