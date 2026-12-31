//! Vue partagée des domaines Coolify : diagramme, page Traefik, contrôle de cohérence et sauvegardes lisent la même construction.

use crate::{AppError, CoolifyReader, InfraRepo};
use deployer_domain::domaines::{construire_vue, VueDomaines};
use std::collections::BTreeSet;

/// Équipes Coolify liées par `.coolify.yaml`.
pub fn equipes(catalog: &deployer_domain::Catalog) -> Vec<String> {
    catalog
        .nodes
        .values()
        .filter_map(|n| n.link.as_ref())
        .map(|l| l.coolify.clone())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect()
}

/// Lit Coolify (domaines) et le dépôt (liaisons, labels des compose) et construit les routes. Lecture seule.
pub async fn lire_vue(
    repo: &dyn InfraRepo,
    coolify: &dyn CoolifyReader,
) -> Result<VueDomaines, AppError> {
    let catalog = repo.catalog().await?;
    let composes = repo.routage_compose().await?;
    let inv = coolify.domaines(&equipes(&catalog)).await;
    Ok(construire_vue(&catalog, &inv, &composes))
}
