//! API de l'onglet « Confirmations » : lire les éléments « à confirmer » de cloud-infra, décider, proposer une pull request.
//!
//! Lecture : tout compte autorisé. Décider et proposer : rôle opérateur (le groupe « admin » de la configuration), comme pour lancer
//! une pipeline. Rien n'est écrit dans le dépôt cloud-infra : seule la pull request, créée via l'API GitHub, le modifie.

use crate::routes::{require_header, ApiError, Authed, Shared};
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use deployer_application::confirmations::{ConfirmationService, ProposeError};
use deployer_application::{AppError, SystemClock};
use deployer_domain::confirmations::Decision;
use deployer_domain::Action;
use serde::Deserialize;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/confirmations", get(overview))
        .route("/api/confirmations/decision", put(decide))
        .route("/api/confirmations/pull-request", post(propose))
}

/// Publieur GitHub commun à la page Confirmations et au menu Conformité (mêmes variables `DEPLOY_GITHUB_*`).
pub fn build_publisher(
    env: &dyn Fn(&str) -> Option<String>,
) -> deployer_adapters::GithubPullRequests {
    let repo = env("DEPLOY_GITHUB_REPO").unwrap_or_else(|| "silvainlud/cloud-infra".into());
    let base = env("DEPLOY_GITHUB_BASE_BRANCH").unwrap_or_else(|| "main".into());
    let api = env("DEPLOY_GITHUB_API_URL")
        .unwrap_or_else(|| deployer_adapters::github_pr::DEFAULT_API.into());
    deployer_adapters::GithubPullRequests::new(&api, &repo, &base, env("DEPLOY_GITHUB_TOKEN"))
}

/// Assemble le service : dépôt lu sur disque, brouillon dans la base partagée, publication via GitHub.
///
/// Variables : `DEPLOY_GITHUB_TOKEN` (jeton fine-grained, Contents et Pull requests en écriture ; absent = bouton désactivé),
/// `DEPLOY_GITHUB_REPO` (`silvainlud/cloud-infra`), `DEPLOY_GITHUB_BASE_BRANCH` (`main`), `DEPLOY_GITHUB_API_URL`.
pub fn build_service(
    infra_dir: &Path,
    db: deployer_adapters::SqliteDb,
    env: &dyn Fn(&str) -> Option<String>,
) -> Arc<ConfirmationService> {
    let publisher = build_publisher(env);
    {
        use deployer_application::confirmations::PullRequestPublisher;
        let st = publisher.status();
        match st.raison {
            None => {
                tracing::info!(depot = %st.depot, base = %st.base, "confirmations : pull requests activées")
            }
            Some(r) => {
                tracing::warn!(raison = %r, "confirmations : proposition de pull request désactivée")
            }
        }
    }
    Arc::new(ConfirmationService::new(
        Arc::new(deployer_adapters::FsConfigSource::new(infra_dir)),
        Arc::new(deployer_adapters::SqliteDraftStore::new(db)),
        Arc::new(publisher),
        Arc::new(SystemClock),
    ))
}

fn service(st: &Shared) -> Result<&Arc<ConfirmationService>, ApiError> {
    st.operations.confirmations.as_ref().ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "confirmations_inactives",
        "l'onglet Confirmations n'est pas configuré".into(),
    ))
}

fn require_admin(s: &crate::auth::Session) -> Result<String, ApiError> {
    if !s.role.is_some_and(|r| r.allows(Action::ProposeChanges)) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "role_insuffisant",
            "le rôle opérateur (admin) est requis pour décider ou proposer une pull request".into(),
        ));
    }
    Ok(if s.identity.name.is_empty() {
        s.identity.subject.clone()
    } else {
        s.identity.name.clone()
    })
}

fn app_err(e: AppError) -> ApiError {
    match e {
        AppError::NotFound(m) => ApiError(StatusCode::NOT_FOUND, "introuvable", m),
        other => {
            tracing::error!(error = %other, "confirmations : erreur interne");
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "erreur_interne",
                "erreur interne (voir les journaux)".into(),
            )
        }
    }
}

/// Éléments, brouillon, aperçu du diff et état de la publication (jamais le jeton).
async fn overview(
    State(st): State<Shared>,
    _a: Authed,
) -> Result<Json<serde_json::Value>, ApiError> {
    let o = service(&st)?.overview().await.map_err(app_err)?;
    Ok(Json(json!(o)))
}

#[derive(Deserialize)]
struct DecisionBody {
    id: String,
    /// `confirme`, `infirme` ou `attente` (retire la décision).
    decision: String,
}

async fn decide(
    State(st): State<Shared>,
    Authed(s): Authed,
    headers: HeaderMap,
    Json(body): Json<DecisionBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_header(&headers)?;
    let who = require_admin(&s)?;
    let decision = match body.decision.as_str() {
        "attente" => None,
        d => Some(Decision::parse(d).ok_or(ApiError(
            StatusCode::BAD_REQUEST,
            "demande_invalide",
            "decision attendue : confirme, infirme ou attente".into(),
        ))?),
    };
    service(&st)?
        .decide(&body.id, decision, &who)
        .await
        .map_err(app_err)?;
    tracing::info!(acteur = %who, element = %body.id, decision = %body.decision, "confirmations : décision enregistrée");
    Ok(Json(json!({"ok": true})))
}

async fn propose(
    State(st): State<Shared>,
    Authed(s): Authed,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    require_header(&headers)?;
    let who = require_admin(&s)?;
    match service(&st)?.propose(&who).await {
        Ok(pr) => {
            tracing::info!(acteur = %who, pr = %pr.url, "confirmations : pull request créée");
            Ok((
                StatusCode::CREATED,
                Json(json!({"url": pr.url, "numero": pr.number, "branche": pr.branch})),
            ))
        }
        Err(ProposeError::Refused(m)) => {
            Err(ApiError(StatusCode::CONFLICT, "proposition_impossible", m))
        }
        Err(ProposeError::Remote(m)) => {
            tracing::warn!(acteur = %who, erreur = %m, "confirmations : GitHub a refusé la proposition");
            Err(ApiError(StatusCode::BAD_GATEWAY, "github_indisponible", m))
        }
        Err(ProposeError::App(e)) => Err(app_err(e)),
    }
}
