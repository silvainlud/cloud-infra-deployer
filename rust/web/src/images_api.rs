//! Page Images Docker : montage du service d'inventaire, des pipelines d'analyse et de la lecture de l'inventaire.
//!
//! Configuration (variables d'environnement du deployer) :
//! * `DEPLOYER_DOCKER_IMAGES_AUTO` : `1` rétablit l'analyse périodique en mode local (`DEPLOYER_AUTH_DEV=1`), où elle est coupée ;
//! * `DEPLOYER_DOCKER_IMAGES_INTERVAL` : fréquence commune des recherches et analyses (`30m`, `24h`, `2d`), 24 h par défaut ;
//!   une valeur invalide arrête le démarrage au lieu d'être remplacée ;
//! * `DEPLOYER_DOCKER_IMAGES_SCAN_CONCURRENCY` : pipelines enfants simultanées, 2 par défaut ;
//! * `DEPLOYER_DOCKER_IMAGES_PLATFORM` : plateforme analysée, `linux/amd64` par défaut ;
//! * `DEPLOYER_REDIS_URL` : cache Redis non durable (sinon cache mémoire du processus, perdu à chaque redémarrage) ;
//! * `DEPLOYER_DOCKERHUB_USERNAME` et `DEPLOYER_DOCKERHUB_TOKEN` : compte Docker Hub (jeton d'accès en lecture seule) qui relève la limite de
//!   requêtes anonymes ;
//! * `DEPLOYER_GHCR_TOKEN` : jeton de lecture de ghcr.io (droit `read:packages`) ; sans lui, les images ghcr.io sont exclues ;
//! * `DEPLOYER_TRIVY_WORKER_URL`, `DEPLOYER_TRIVY_WORKER_TOKEN`, `DEPLOYER_TRIVY_WORKER_ALLOW_HTTP` : worker Trivy.

use crate::access::{visible_paths, Access};
use crate::routes::{require_header, ApiError, Shared};
use async_trait::async_trait;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_adapters::{CoolifyEnvs, HttpDockerImageRegistry, HttpTrivyWorker, RedisImageCache};
use deployer_application::deploy::DeploymentService;
use deployer_application::images::WizardRequest;
use deployer_application::images::{
    parse_scan_concurrency, ChildRunsHandle, ImageCache, ImageVariables, ImagesAnalysePipeline,
    ImagesConfig, ImagesScanPipeline, ImagesService, ManagedApplication, MemoryImageCache,
    RunServiceChildren, VariableLookup, PIPELINE_ANALYSE,
};
use deployer_application::{InfraRepo, PipelineRegistry, RunService, SystemClock};
use deployer_domain::access::{Impact, Permission};
use deployer_domain::docker_images::duration::refresh_interval;
use deployer_domain::{Action, Trigger};
use serde::Deserialize;
use serde_json::json;
use std::collections::BTreeSet;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub struct ImagesRuntime {
    pub service: Arc<ImagesService>,
    pub interval: chrono::Duration,
    pub children: ChildRunsHandle,
    pub concurrency: usize,
}

/// L'inventaire ne doit jamais attendre longtemps une source externe : au-delà, la variable est « indisponible ».
const LOOKUP_TIMEOUT: Duration = Duration::from_secs(5);

/// Variables de tags : applications du deployer (`ressources.yaml`) puis variables de la ressource Coolify.
struct WebImageVariables {
    deployments: Arc<OnceLock<Arc<DeploymentService>>>,
    envs: CoolifyEnvs,
}

#[async_trait]
impl ImageVariables for WebImageVariables {
    async fn managed_applications(
        &self,
        variable: &str,
    ) -> Result<Vec<ManagedApplication>, String> {
        Ok(self
            .deployments
            .get()
            .map(|d| d.aliases_for_variable(variable))
            .unwrap_or_default()
            .into_iter()
            .map(|alias| ManagedApplication { alias })
            .collect())
    }

    async fn managed_value(&self, application: &str, _variable: &str) -> VariableLookup {
        let Some(deployments) = self.deployments.get() else {
            return VariableLookup::Unavailable("déploiements non configurés".into());
        };
        match tokio::time::timeout(LOOKUP_TIMEOUT, deployments.current_value(application)).await {
            Ok(Ok(Some(value))) => VariableLookup::Value(value),
            Ok(Ok(None)) => VariableLookup::Absent,
            Ok(Err(error)) => VariableLookup::Unavailable(error),
            Err(_) => {
                VariableLookup::Unavailable("délai dépassé en lisant la valeur déployée".into())
            }
        }
    }

    async fn resource_value(&self, stack: &str, variable: &str) -> VariableLookup {
        match tokio::time::timeout(LOOKUP_TIMEOUT, self.envs.resource_value(stack, variable)).await
        {
            Ok(lookup) => lookup,
            Err(_) => VariableLookup::Unavailable("délai dépassé en interrogeant Coolify".into()),
        }
    }
}

/// Doit être appelé avec le service de déploiement dès qu'il existe (il est monté après les pipelines).
#[derive(Clone, Default)]
pub struct DeploymentsHandle(Arc<OnceLock<Arc<DeploymentService>>>);

impl DeploymentsHandle {
    pub fn set(&self, deployments: Arc<DeploymentService>) {
        let _ = self.0.set(deployments);
    }
}

pub struct Built {
    pub runtime: ImagesRuntime,
    pub deployments: DeploymentsHandle,
}

/// Lecture d'une variable d'environnement, partageable entre les adaptateurs.
type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub fn build(
    env: &(dyn Fn(&str) -> Option<String> + Send + Sync),
    env_arc: EnvFn,
    repo: Arc<dyn InfraRepo>,
    infra_dir: &std::path::Path,
) -> Result<Built, String> {
    let interval = refresh_interval(env("DEPLOYER_DOCKER_IMAGES_INTERVAL").as_deref())?;
    let concurrency =
        parse_scan_concurrency(env("DEPLOYER_DOCKER_IMAGES_SCAN_CONCURRENCY").as_deref())?;
    let platform = env("DEPLOYER_DOCKER_IMAGES_PLATFORM").unwrap_or_else(|| "linux/amd64".into());
    if platform.split('/').count() < 2
        || platform.split('/').count() > 3
        || !platform
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_'))
    {
        return Err(format!("DEPLOYER_DOCKER_IMAGES_PLATFORM invalide : os/arch[/variante] attendu, reçu {platform:?}"));
    }
    let cache: Arc<dyn ImageCache> = match env("DEPLOYER_REDIS_URL") {
        Some(url) => {
            tracing::info!("images Docker : cache Redis non durable");
            Arc::new(RedisImageCache::new(&url, "deployer:")?)
        }
        None => {
            tracing::warn!("images Docker : DEPLOYER_REDIS_URL absent, cache mémoire du processus (perdu à chaque redémarrage)");
            Arc::new(MemoryImageCache::new())
        }
    };
    let deployments = DeploymentsHandle::default();
    let variables = Arc::new(WebImageVariables {
        deployments: deployments.0.clone(),
        envs: CoolifyEnvs::new(
            repo.clone(),
            env_arc,
            deployer_adapters::coolify_deployer::DEFAULT_ENVS_PATH,
        ),
    });
    // ghcr.io : consulté seulement avec son jeton dédié (sinon les images ghcr.io restent exclues).
    let ghcr_token = env("DEPLOYER_GHCR_TOKEN").filter(|t| !t.is_empty());
    let dockerhub = env("DEPLOYER_DOCKERHUB_USERNAME")
        .filter(|u| !u.is_empty())
        .zip(env("DEPLOYER_DOCKERHUB_TOKEN").filter(|t| !t.is_empty()));
    if ghcr_token.is_some() {
        tracing::info!(
            "images Docker : jeton ghcr.io configuré, les images ghcr.io sont consultées"
        );
    }
    let mut service = ImagesService::new(
        repo,
        Arc::new(
            HttpDockerImageRegistry::new()
                .with_ghcr_token(ghcr_token.clone())
                .with_dockerhub(dockerhub),
        ),
        cache,
        Arc::new(SystemClock),
        ImagesConfig {
            interval,
            platform,
            registries: ghcr_token.iter().map(|_| "ghcr.io".to_string()).collect(),
        },
    )
    .with_variables(variables);
    let git = Arc::new(deployer_adapters::GitRepoAccess::new(infra_dir));
    service = service.with_history(git.clone()).with_files(git);
    service = service.with_publisher(Arc::new(crate::confirmations_api::build_publisher(env)));
    match (env("DEPLOYER_TRIVY_WORKER_URL"), env("DEPLOYER_TRIVY_WORKER_TOKEN")) {
        (Some(url), Some(token)) => {
            let allow_http = env("DEPLOYER_TRIVY_WORKER_ALLOW_HTTP").is_some_and(|v| v == "true" || v == "1");
            service = service.with_scanner(Arc::new(HttpTrivyWorker::new(&url, &token, allow_http)?));
            tracing::info!("images Docker : worker Trivy configuré");
        }
        (None, None) => tracing::warn!("images Docker : worker Trivy non configuré, aucune analyse de vulnérabilités"),
        _ => return Err("DEPLOYER_TRIVY_WORKER_URL et DEPLOYER_TRIVY_WORKER_TOKEN doivent être définis ensemble".into()),
    }
    Ok(Built {
        runtime: ImagesRuntime {
            service: Arc::new(service),
            interval,
            children: ChildRunsHandle::default(),
            concurrency,
        },
        deployments,
    })
}

pub fn register(pipelines: PipelineRegistry, runtime: &ImagesRuntime) -> PipelineRegistry {
    pipelines
        .with(Arc::new(ImagesAnalysePipeline {
            service: runtime.service.clone(),
            children: runtime.children.clone(),
            concurrency: runtime.concurrency,
        }))
        .with(Arc::new(ImagesScanPipeline {
            service: runtime.service.clone(),
        }))
}

/// Relie les pipelines au répartiteur puis lance l'actualisation périodique : au démarrage puis quand elle est due, sans jamais
/// rejouer en boucle un échec récent. Une exécution déjà en cours n'est pas doublée (clé d'exclusion de la pipeline).
pub fn start(runtime: &ImagesRuntime, runs: Arc<RunService>, auto: bool) {
    runtime
        .children
        .set(Arc::new(RunServiceChildren(runs.clone())));
    if !auto {
        return;
    }
    let service = runtime.service.clone();
    let check = Duration::from_secs(300).min(
        runtime
            .interval
            .to_std()
            .unwrap_or(Duration::from_secs(300)),
    );
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        loop {
            match service.refresh_due().await {
                Ok(true) => {
                    let trigger = Trigger {
                        kind: "schedule".into(),
                        actor: "images-docker".into(),
                    };
                    if let Err(error) = runs
                        .submit(PIPELINE_ANALYSE, trigger, serde_json::Value::Null)
                        .await
                    {
                        tracing::debug!(erreur = %error, "analyse périodique des images non lancée");
                    }
                }
                Ok(false) => {}
                Err(error) => tracing::warn!(erreur = %error, "état des images illisible"),
            }
            tokio::time::sleep(check).await;
        }
    });
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/docker-images", get(inventory))
        .route("/api/docker-images/entree", get(entry))
        .route("/api/docker-images/assistant", get(wizard_entries))
        .route("/api/docker-images/assistant/apercu", post(wizard_preview))
        .route("/api/docker-images/assistant/publier", post(wizard_publish))
}

fn service(st: &Shared) -> Result<Arc<ImagesService>, ApiError> {
    st.operations.images.clone().ok_or_else(|| {
        ApiError(
            axum::http::StatusCode::SERVICE_UNAVAILABLE,
            "images_indisponibles",
            "l'inventaire des images Docker n'est pas monté".into(),
        )
    })
}

/// Chemins de stacks visibles pour la lecture des images (`None` : modèle historique, aucun filtrage). Une utilisation d'image
/// est rattachée à son dossier de stack (`entry.stack`) ; hors périmètre ou non résolue : invisible.
async fn visible_stacks(st: &Shared, a: &Access) -> Result<Option<BTreeSet<String>>, ApiError> {
    a.require_feature(Permission::DockerImagesRead, Action::View)?;
    visible_paths(st, a, Permission::DockerImagesRead).await
}

/// Stack d'une utilisation d'image (`stack/service`) : tout ce qui précède le dernier `/`.
fn stack_of(id: &str) -> &str {
    id.rsplit_once('/').map_or(id, |(stack, _)| stack)
}

/// Inventaire instantané : aucun appel réseau, uniquement le dépôt et le cache. L'interface le relit tant qu'un traitement est en cours.
async fn inventory(
    State(st): State<Shared>,
    a: Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    let visible = visible_stacks(&st, &a).await?;
    let mut view = service(&st)?.view().await.map_err(ApiError::from)?;
    if let Some(v) = &visible {
        view.images.retain(|e| v.contains(&e.stack));
    }
    Ok(Json(json!(view)))
}

#[derive(Deserialize)]
struct EntryQuery {
    id: String,
}

async fn entry(
    State(st): State<Shared>,
    a: Access,
    Query(query): Query<EntryQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    if let Some(v) = visible_stacks(&st, &a).await? {
        if !v.contains(stack_of(&query.id)) {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "introuvable",
                "introuvable".into(),
            ));
        }
    }
    let service = service(&st)?;
    let view = service.view().await.map_err(ApiError::from)?;
    let detail = service.detail(&query.id).await.map_err(ApiError::from)?;
    Ok(Json(json!({
        "generated_at": view.generated_at,
        "interval_seconds": view.interval_seconds,
        "cache": view.cache,
        "entry": detail.entry,
        "history": detail.history,
        "resource": detail.resource,
        "history_notice": detail.history_notice,
    })))
}

async fn wizard_entries(
    State(st): State<Shared>,
    a: Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    let visible = visible_stacks(&st, &a).await?;
    let service = service(&st)?;
    let mut entries = service.wizard_entries().await.map_err(ApiError::from)?;
    if let Some(v) = &visible {
        entries.retain(|e| v.contains(stack_of(&e.id)));
    }
    Ok(Json(json!({ "entries": entries })))
}

/// Droit d'opérer sur **chaque** stack touchée par la demande (modèle périmétré), ou rôle opérateur (historique).
/// Une sélection hors du périmètre en lecture donne 404 ; en lecture sans droit d'action, 403 ; stack non résolue : 404.
async fn require_operator(
    st: &Shared,
    a: &Access,
    request: &WizardRequest,
) -> Result<String, ApiError> {
    let s = &a.session;
    if a.model() == crate::auth::AccessModel::Historique {
        if !s.role.is_some_and(|r| r.allows(Action::ProposeChanges)) {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "role_insuffisant",
                "le rôle opérateur (admin) est requis pour proposer une pull request".into(),
            ));
        }
    } else {
        a.require_feature(Permission::DockerImagesOperate, Action::ProposeChanges)?;
        let catalog = st.queries.catalog().await?;
        let resolver = deployer_domain::access::Resolver::new(&catalog);
        let mut stacks = BTreeSet::new();
        for sel in &request.selections {
            match resolver.node(stack_of(&sel.id)) {
                Ok(name) => {
                    stacks.insert(name);
                }
                Err(f) => {
                    tracing::warn!(reference = %f.reference, motif = %f.reason, "droits : image non résolue");
                    return Err(ApiError(
                        StatusCode::NOT_FOUND,
                        "introuvable",
                        "introuvable".into(),
                    ));
                }
            }
        }
        if stacks.is_empty() {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "demande_invalide",
                "aucune sélection".into(),
            ));
        }
        a.require_impact(
            Permission::DockerImagesOperate,
            &Impact::Stacks(stacks),
            Action::ProposeChanges,
        )?;
    }
    Ok(if s.identity.name.is_empty() {
        s.identity.subject.clone()
    } else {
        s.identity.name.clone()
    })
}

async fn wizard_preview(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
    Json(body): Json<WizardRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_header(&headers)?;
    require_operator(&st, &a, &body).await?;
    Ok(Json(json!(service(&st)?
        .preview(&body)
        .await
        .map_err(ApiError::from)?)))
}

async fn wizard_publish(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
    Json(body): Json<WizardRequest>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_header(&headers)?;
    let who = require_operator(&st, &a, &body).await?;
    let pr = service(&st)?.publish(&body).await.map_err(ApiError::from)?;
    tracing::info!(acteur = %who, pr = pr.number, "images Docker : pull request proposée");
    Ok(Json(json!(pr)))
}
