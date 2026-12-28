//! Cas d'usage de consultation (diagramme, catalogue, dernier rapport).

use crate::ports::{DockerImageRegistry, InfraRepo};
use crate::runs::RunService;
use crate::AppError;
use chrono::Utc;
use deployer_domain::{
    Catalog, DockerImage, DockerImageInventory, DockerImageUpdatePolicy, Finding,
    ImageUpdateStatus, NetworkDiagram, Report,
};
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
    image_registry: Option<Arc<dyn DockerImageRegistry>>,
}

impl QueryService {
    pub fn new(repo: Arc<dyn InfraRepo>, runs: Arc<RunService>) -> Self {
        Self {
            repo,
            runs,
            image_registry: None,
        }
    }

    pub fn with_image_registry(mut self, registry: Arc<dyn DockerImageRegistry>) -> Self {
        self.image_registry = Some(registry);
        self
    }

    pub async fn docker_images(&self) -> Result<DockerImageInventory, AppError> {
        let declarations = self.repo.docker_images().await?;
        let mut registry_results = std::collections::BTreeMap::new();
        if let Some(registry) = &self.image_registry {
            let repositories: std::collections::BTreeSet<_> = declarations
                .iter()
                .filter(|image| {
                    !image.reference.contains('$')
                        && !image.reference.contains('@')
                        && image.update_policy != DockerImageUpdatePolicy::None
                })
                .map(|image| image.repository.clone())
                .collect();
            let mut tasks = tokio::task::JoinSet::new();
            for repository in repositories {
                let registry = registry.clone();
                tasks.spawn(async move {
                    let result = registry.tags(&repository).await;
                    (repository, result)
                });
            }
            while let Some(result) = tasks.join_next().await {
                let (repository, tags) = result
                    .map_err(|e| AppError::Other(format!("lecture des tags interrompue : {e}")))?;
                registry_results.insert(repository, tags);
            }
        }
        let mut images = Vec::with_capacity(declarations.len());
        for declaration in declarations {
            let (latest_tag, suggested_tag, status, detail) = match self.image_registry.as_ref() {
                None => (
                    None,
                    None,
                    ImageUpdateStatus::RegistryUnavailable,
                    Some("consultation des registres non configurée".into()),
                ),
                Some(_) if declaration.reference.contains('$') => (
                    None,
                    None,
                    ImageUpdateStatus::NotComparable,
                    Some("référence contenant une variable Compose".into()),
                ),
                Some(_) if declaration.reference.contains('@') => (
                    None,
                    None,
                    ImageUpdateStatus::NotComparable,
                    Some("référence par digest, comparaison des tags impossible".into()),
                ),
                Some(_) if declaration.update_policy == DockerImageUpdatePolicy::None => (
                    None,
                    None,
                    ImageUpdateStatus::PolicyDisabled,
                    Some("vérification désactivée par la règle".into()),
                ),
                Some(_) => match registry_results.get(&declaration.repository) {
                    Some(Err(error)) => (
                        None,
                        None,
                        ImageUpdateStatus::RegistryUnavailable,
                        Some(error.clone()),
                    ),
                    Some(Ok(tags)) => compare_tags(
                        declaration.current_tag.as_deref(),
                        declaration.update_policy,
                        &tags,
                    ),
                    None => (
                        None,
                        None,
                        ImageUpdateStatus::RegistryUnavailable,
                        Some("résultat de consultation du registre manquant".into()),
                    ),
                },
            };
            images.push(DockerImage {
                stack: declaration.stack,
                service: declaration.service,
                reference: declaration.reference,
                repository: declaration.repository,
                current_tag: declaration.current_tag,
                latest_tag,
                suggested_tag,
                update_policy: declaration.update_policy,
                status,
                detail,
            });
        }
        Ok(DockerImageInventory {
            generated_at: Utc::now(),
            images,
        })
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Version(u64, u64, u64);

#[derive(Debug, Clone, PartialEq, Eq)]
struct TagVersion {
    version: Version,
    suffix: Option<String>,
}

fn parse_remote_tag(raw: &str) -> Option<TagVersion> {
    let raw = raw.strip_prefix('v').unwrap_or(raw);
    let (numeric, suffix) = match raw.split_once('-') {
        Some((numeric, suffix)) if !suffix.is_empty() => (numeric, Some(suffix.to_string())),
        Some(_) => return None,
        None => (raw, None),
    };
    let parts: Vec<_> = numeric.split('.').collect();
    if parts.len() != 3
        || parts
            .iter()
            .any(|part| part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(TagVersion {
        version: Version(
            parts[0].parse().ok()?,
            parts[1].parse().ok()?,
            parts[2].parse().ok()?,
        ),
        suffix,
    })
}

fn compare_tags(
    current: Option<&str>,
    policy: DockerImageUpdatePolicy,
    tags: &[String],
) -> (
    Option<String>,
    Option<String>,
    ImageUpdateStatus,
    Option<String>,
) {
    let Some(current_tag) = current.and_then(parse_remote_tag) else {
        return (
            None,
            None,
            ImageUpdateStatus::NotComparable,
            Some("tag actuel non compatible avec une version numérique (ex. 1.2.3)".into()),
        );
    };
    let versions: Vec<_> = tags
        .iter()
        .filter_map(|tag| {
            parse_remote_tag(tag)
                .filter(|parsed| parsed.suffix == current_tag.suffix)
                .map(|parsed| (parsed.version, tag))
        })
        .collect();
    let no_comparable_tags = versions.is_empty();
    let ignored_tags = tags
        .iter()
        .any(|tag| parse_remote_tag(tag).is_none_or(|parsed| parsed.suffix != current_tag.suffix));
    let latest_available = versions
        .iter()
        .max_by_key(|(version, _)| *version)
        .map(|(version, tag)| (*version, (*tag).clone()));
    let newer: Vec<_> = versions
        .into_iter()
        .filter(|(version, _)| *version > current_tag.version)
        .collect();
    let latest_allowed = newer
        .iter()
        .filter(|(version, _)| match policy {
            DockerImageUpdatePolicy::Major => true,
            DockerImageUpdatePolicy::Minor => version.0 == current_tag.version.0,
            DockerImageUpdatePolicy::Patch => {
                version.0 == current_tag.version.0 && version.1 == current_tag.version.1
            }
            DockerImageUpdatePolicy::None => false,
        })
        .max_by_key(|(version, _)| *version);
    if let Some((_, tag)) = latest_allowed {
        return (
            latest_available.as_ref().map(|(_, latest)| latest.clone()),
            Some((*tag).clone()),
            ImageUpdateStatus::UpdateAvailable,
            ignored_tags.then(|| "tags hors format X.Y.Z ignorés".into()),
        );
    }
    if !newer.is_empty() {
        return (
            latest_available.as_ref().map(|(_, latest)| latest.clone()),
            None,
            ImageUpdateStatus::PolicyBlocked,
            Some("des versions plus récentes existent, mais dépassent la règle configurée".into()),
        );
    }
    if no_comparable_tags {
        return (
            None,
            None,
            ImageUpdateStatus::NotComparable,
            Some(match current_tag.suffix {
                Some(suffix) => format!(
                    "le registre ne publie aucun tag X.Y.Z-{suffix} correspondant à la variante Compose"
                ),
                None => "le registre ne publie aucun tag au format X.Y.Z correspondant à la variante Compose".into(),
            }),
        );
    }
    (
        latest_available.map(|(_, latest)| latest),
        None,
        ImageUpdateStatus::UpToDate,
        ignored_tags.then(|| "tags hors format X.Y.Z ignorés".into()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limite_les_suggestions_a_la_regle_configuree() {
        let tags = ["15.7.1", "16.4.0", "15.7.2"].map(str::to_string).to_vec();
        assert_eq!(
            compare_tags(Some("15.7.0"), DockerImageUpdatePolicy::Minor, &tags),
            (
                Some("16.4.0".into()),
                Some("15.7.2".into()),
                ImageUpdateStatus::UpdateAvailable,
                None
            )
        );
        assert_eq!(
            compare_tags(
                Some("15.7.0"),
                DockerImageUpdatePolicy::Patch,
                &["15.8.0".to_string(), "16.4.0".to_string()]
            ),
            (
                Some("16.4.0".into()),
                None,
                ImageUpdateStatus::PolicyBlocked,
                Some(
                    "des versions plus récentes existent, mais dépassent la règle configurée"
                        .into()
                )
            )
        );
    }

    #[test]
    fn rejette_les_tags_non_comparables() {
        assert_eq!(
            compare_tags(
                Some("latest"),
                DockerImageUpdatePolicy::Major,
                &["1.2.3".to_string()]
            )
            .2,
            ImageUpdateStatus::NotComparable
        );
    }

    #[test]
    fn ignore_les_tags_opaques_si_des_versions_numeriques_sont_disponibles() {
        assert_eq!(
            compare_tags(
                Some("v2.0.0"),
                DockerImageUpdatePolicy::Major,
                &[
                    "v2.0.0".to_string(),
                    "v3.0.0".to_string(),
                    "latest".to_string()
                ]
            ),
            (
                Some("v3.0.0".into()),
                Some("v3.0.0".into()),
                ImageUpdateStatus::UpdateAvailable,
                Some("tags hors format X.Y.Z ignorés".into())
            )
        );
    }

    #[test]
    fn expose_le_tag_courant_comme_plus_recent_quand_il_ny_a_pas_de_mise_a_jour() {
        assert_eq!(
            compare_tags(
                Some("v3.0.0"),
                DockerImageUpdatePolicy::Minor,
                &["v2.0.0".to_string(), "v3.0.0".to_string()]
            ),
            (
                Some("v3.0.0".into()),
                None,
                ImageUpdateStatus::UpToDate,
                None
            )
        );
    }

    #[test]
    fn ne_garde_que_les_tags_distants_en_trois_composants_numeriques() {
        let tags = [
            "1.2".to_string(),
            "1.2.4-alpine".to_string(),
            "v1.2.5".to_string(),
            "1.2.6".to_string(),
            "latest".to_string(),
        ];
        assert_eq!(
            compare_tags(Some("1.2.3"), DockerImageUpdatePolicy::Major, &tags),
            (
                Some("1.2.6".into()),
                Some("1.2.6".into()),
                ImageUpdateStatus::UpdateAvailable,
                Some("tags hors format X.Y.Z ignorés".into())
            )
        );
    }

    #[test]
    fn compare_uniquement_la_variante_de_tag_declaree_dans_compose() {
        let tags = [
            "1.2.5".to_string(),
            "1.2.6".to_string(),
            "1.2.7-alpine".to_string(),
            "1.2.8-alpine".to_string(),
            "1.2.9-bookworm".to_string(),
        ];
        assert_eq!(
            compare_tags(Some("1.2.3-alpine"), DockerImageUpdatePolicy::Major, &tags),
            (
                Some("1.2.8-alpine".into()),
                Some("1.2.8-alpine".into()),
                ImageUpdateStatus::UpdateAvailable,
                Some("tags hors format X.Y.Z ignorés".into())
            )
        );
        assert_eq!(
            compare_tags(Some("1.2.3"), DockerImageUpdatePolicy::Major, &tags),
            (
                Some("1.2.6".into()),
                Some("1.2.6".into()),
                ImageUpdateStatus::UpdateAvailable,
                Some("tags hors format X.Y.Z ignorés".into())
            )
        );
    }

    #[test]
    fn signale_quand_le_registre_ne_publie_pas_la_variante_compose() {
        assert_eq!(
            compare_tags(
                Some("1.2.3-alpine"),
                DockerImageUpdatePolicy::Major,
                &["1.2.4".to_string(), "1.2.5-bookworm".to_string()]
            ),
            (
                None,
                None,
                ImageUpdateStatus::NotComparable,
                Some("le registre ne publie aucun tag X.Y.Z-alpine correspondant à la variante Compose".into())
            )
        );
    }
}
