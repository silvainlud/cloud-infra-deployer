//! Fraîcheur du clone cloud-infra lu par le service : révision, âge, alerte « données périmées », synchronisation immédiate.
//!
//! Lecture : tout compte autorisé. Synchroniser : rôle opérateur et en-tête `X-Requested-With: deployer` ; l'action est journalisée
//! avec l'acteur et l'origine de la cible, jamais l'adresse complète (elle peut porter un jeton).

use crate::routes::{require_header, ApiError, Authed, Shared};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_application::depot::{parse_max_age, DepotService};
use deployer_application::{InfraRepo, RepoSync};
use deployer_domain::Action;
use serde_json::json;
use std::sync::Arc;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/depot", get(state))
        .route("/api/depot/synchroniser", post(sync_now))
}

/// Variables : `DEPLOYER_REPO_MAX_AGE` (défaut 15m), `DEPLOY_GITSYNC_URL` (webhook interne de synchronisation immédiate).
pub fn build_service(
    repo: Arc<dyn InfraRepo>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Arc<DepotService>, String> {
    let max_age = parse_max_age(env("DEPLOYER_REPO_MAX_AGE").as_deref())?;
    let sync: Arc<dyn RepoSync> = Arc::new(deployer_adapters::HttpGitSync::new(
        env("DEPLOY_GITSYNC_URL").as_deref(),
    ));
    Ok(Arc::new(DepotService::new(repo, sync, max_age)))
}

fn service(st: &Shared) -> Result<&Arc<DepotService>, ApiError> {
    st.operations.depot.as_ref().ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "depot_inactif",
        "la fraîcheur du dépôt n'est pas configurée".into(),
    ))
}

async fn state(State(st): State<Shared>, _a: Authed) -> Result<Json<serde_json::Value>, ApiError> {
    let s = service(&st)?.state(chrono::Utc::now()).await.map_err(|e| {
        tracing::error!(error = %e, "dépôt : lecture de la révision impossible");
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "erreur_interne",
            "erreur interne (voir les journaux)".into(),
        )
    })?;
    Ok(Json(json!(s)))
}

async fn sync_now(
    State(st): State<Shared>,
    Authed(s): Authed,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_header(&headers)?;
    if !s.role.is_some_and(|r| r.allows(Action::ProposeChanges)) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "role_insuffisant",
            "le rôle opérateur (admin) est requis pour synchroniser le dépôt".into(),
        ));
    }
    let who = if s.identity.name.is_empty() {
        s.identity.subject.clone()
    } else {
        s.identity.name.clone()
    };
    let svc = service(&st)?;
    match svc.sync_now().await {
        Ok(()) => {
            tracing::info!(acteur = %who, "dépôt : synchronisation immédiate demandée");
            Ok(Json(json!({"ok": true})))
        }
        Err(m) => {
            tracing::warn!(acteur = %who, erreur = %m, "dépôt : synchronisation immédiate refusée");
            Err(ApiError(
                StatusCode::CONFLICT,
                "synchronisation_impossible",
                m,
            ))
        }
    }
}
