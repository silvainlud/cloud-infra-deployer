//! Worker Trivy dédié (spec images Docker, section 6.3).
//!
//! * aucune socket Docker : Trivy est lancé en mode `--image-src remote` (les couches viennent du registre) ;
//! * aucune commande ni argument libre : seul un `ScanTarget` strictement validé est accepté, les arguments de Trivy sont fixes ;
//! * appels authentifiés par un jeton porteur comparé en temps constant ;
//! * environnement du processus Trivy vidé : ni jeton du worker ni secret du deployer n'y sont transmis.

mod oci;
mod trivy;

use axum::extract::State;
use axum::http::{header, HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_domain::docker_images::scan::{
    validate_target, SbomOutcome, ScanReport, WorkerScanRequest,
};
use serde_json::json;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SbomTrust {
    /// Aucun SBOM n'est utilisé : la provenance n'est pas vérifiable sans politique de confiance.
    Off,
    /// SBOM rattaché au digest analysé par l'API referrers, contenu vérifié par son digest. Provenance **non** vérifiée.
    SubjectDigest,
}

#[derive(Clone)]
pub struct Config {
    pub listen: String,
    token_hash: [u8; 32],
    pub trivy_bin: PathBuf,
    pub cache_dir: PathBuf,
    pub timeout: Duration,
    pub max_concurrent: usize,
    pub sbom_trust: SbomTrust,
    /// Tests uniquement : base HTTP des registres, à la place de `https://<hôte>`.
    #[doc(hidden)]
    pub registry_base_override: Option<String>,
}

fn hash(value: &str) -> [u8; 32] {
    Sha256::digest(value.as_bytes()).into()
}

fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

impl Config {
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<Self, String> {
        let token = env("TRIVY_WORKER_TOKEN").unwrap_or_default();
        if token.len() < 32 {
            return Err("TRIVY_WORKER_TOKEN absent ou trop court (32 caractères au moins)".into());
        }
        let max_concurrent = match env("TRIVY_WORKER_MAX_CONCURRENT") {
            None => 2,
            Some(raw) => raw
                .parse::<usize>()
                .ok()
                .filter(|n| (1..=16).contains(n))
                .ok_or_else(|| "TRIVY_WORKER_MAX_CONCURRENT : entier de 1 à 16 attendu".to_string())?,
        };
        let timeout = match env("TRIVY_WORKER_TIMEOUT") {
            None => Duration::from_secs(20 * 60),
            Some(raw) => deployer_domain::docker_images::duration::parse_duration(&raw, false)
                .map_err(|e| format!("TRIVY_WORKER_TIMEOUT : {e}"))?
                .to_std()
                .map_err(|_| "TRIVY_WORKER_TIMEOUT non représentable".to_string())?,
        };
        let sbom_trust = match env("TRIVY_WORKER_SBOM_TRUST").as_deref() {
            None | Some("off") => SbomTrust::Off,
            Some("subject-digest") => SbomTrust::SubjectDigest,
            Some(other) => {
                return Err(format!(
                    "TRIVY_WORKER_SBOM_TRUST : valeur {other:?} inconnue (off ou subject-digest)"
                ))
            }
        };
        Ok(Self {
            listen: env("TRIVY_WORKER_LISTEN").unwrap_or_else(|| "127.0.0.1:8090".into()),
            token_hash: hash(&token),
            trivy_bin: env("TRIVY_BIN").unwrap_or_else(|| "trivy".into()).into(),
            cache_dir: env("TRIVY_CACHE_DIR")
                .unwrap_or_else(|| "/var/cache/trivy".into())
                .into(),
            timeout,
            max_concurrent,
            sbom_trust,
            registry_base_override: None,
        })
    }

    #[doc(hidden)]
    pub fn for_tests(token: &str, trivy_bin: PathBuf, cache_dir: PathBuf) -> Self {
        Self {
            listen: "127.0.0.1:0".into(),
            token_hash: hash(token),
            trivy_bin,
            cache_dir,
            timeout: Duration::from_secs(30),
            max_concurrent: 2,
            sbom_trust: SbomTrust::Off,
            registry_base_override: None,
        }
    }
}

struct AppState {
    config: Config,
    permits: tokio::sync::Semaphore,
}

pub fn router(config: Config) -> Router {
    let state = Arc::new(AppState {
        permits: tokio::sync::Semaphore::new(config.max_concurrent),
        config,
    });
    Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .route("/v1/sbom-scan", post(sbom_scan))
        .route("/v1/image-scan", post(image_scan))
        .with_state(state)
}

type ApiError = (StatusCode, Json<serde_json::Value>);

fn error(status: StatusCode, message: &str) -> ApiError {
    (status, Json(json!({ "error": message })))
}

fn authorize(state: &AppState, headers: &HeaderMap) -> Result<(), ApiError> {
    let presented = headers
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .unwrap_or_default();
    if constant_time_eq(&hash(presented), &state.config.token_hash) && !presented.is_empty() {
        Ok(())
    } else {
        Err(error(StatusCode::UNAUTHORIZED, "authentification requise"))
    }
}

async fn image_scan(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Result<Json<WorkerScanRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<ScanReport>, ApiError> {
    authorize(&state, &headers)?;
    let Json(request) = body.map_err(|_| error(StatusCode::UNPROCESSABLE_ENTITY, "corps invalide"))?;
    validate_target(&request.target).map_err(|e| error(StatusCode::UNPROCESSABLE_ENTITY, &e))?;
    let _permit = state
        .permits
        .acquire()
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "worker en arrêt"))?;
    trivy::scan_image(&state.config, &request.target)
        .await
        .map(Json)
        .map_err(|e| {
            tracing::warn!(cible = %request.target.cache_key(), erreur = %e, "analyse de l'image en échec");
            error(StatusCode::BAD_GATEWAY, &e)
        })
}

async fn sbom_scan(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    body: Result<Json<WorkerScanRequest>, axum::extract::rejection::JsonRejection>,
) -> Result<Json<SbomOutcome>, ApiError> {
    authorize(&state, &headers)?;
    let Json(request) = body.map_err(|_| error(StatusCode::UNPROCESSABLE_ENTITY, "corps invalide"))?;
    validate_target(&request.target).map_err(|e| error(StatusCode::UNPROCESSABLE_ENTITY, &e))?;
    let _permit = state
        .permits
        .acquire()
        .await
        .map_err(|_| error(StatusCode::SERVICE_UNAVAILABLE, "worker en arrêt"))?;
    trivy::scan_sbom(&state.config, &request.target)
        .await
        .map(Json)
        .map_err(|e| {
            tracing::warn!(cible = %request.target.cache_key(), erreur = %e, "analyse du SBOM en échec");
            error(StatusCode::BAD_GATEWAY, &e)
        })
}
