//! Menu « Conformité » : deux pages au brouillon, au suivi et à la pull request distincts. Ici, la page des liaisons `.coolify.yaml`
//! (suivi `GET /api/conformite/coolify/suivi`, pipeline `liens-coolify-pull-request`) ; les confirmations ont les leurs
//! (`GET /api/confirmations/suivi`, pipeline `confirmations-pull-request`).
//!
//! Lecture : tout compte autorisé. Écrire le brouillon et proposer : rôle opérateur et en-tête `X-Requested-With: deployer`.
//! cloud-infra n'est jamais écrit sur disque : seule la pull request (branche `conformite/…`) le modifie. Coolify n'est lu qu'en lecture.

use crate::routes::{require_header, ApiError, Shared};
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, put};
use axum::{Json, Router};
use deployer_application::compliance::{ChangeSource, ComplianceService, LinksService, Portee};
use deployer_application::{AppError, CoolifyReader, InfraRepo, SystemClock};
use deployer_domain::access::Permission;
use deployer_domain::Action;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/conformite/coolify/suivi", get(tracking))
        .route("/api/conformite/coolify", get(coolify_overview))
        .route("/api/conformite/coolify/local", get(coolify_local))
        .route("/api/conformite/coolify/etape", get(coolify_step))
        .route("/api/conformite/coolify/ressources", get(coolify_resources))
        .route("/api/conformite/coolify/apercu", get(coolify_preview))
        .route("/api/conformite/coolify/brouillon", put(coolify_draft))
}

pub struct Compliance {
    /// Suivi et pull request des liaisons `.coolify.yaml` seules.
    pub tracking: Arc<ComplianceService>,
    /// Suivi des confirmations seules (leur pull request passe par `ConfirmationService`).
    pub confirmations_tracking: Option<Arc<ComplianceService>>,
    pub links: Arc<LinksService>,
}

/// Assemble les sources (confirmations existantes + liaisons `.coolify.yaml`) derrière le même publieur GitHub.
pub fn build(
    repo: Arc<dyn InfraRepo>,
    coolify: Arc<dyn CoolifyReader>,
    db: deployer_adapters::SqliteDb,
    confirmations: Option<Arc<deployer_application::confirmations::ConfirmationService>>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Compliance {
    let links = Arc::new(LinksService::new(
        repo,
        coolify,
        Arc::new(deployer_adapters::SqliteLinkDraftStore::new(db)),
        Arc::new(SystemClock),
    ));
    let publisher = Arc::new(crate::confirmations_api::build_publisher(env));
    let confirmations_tracking = confirmations.map(|c| {
        let source: Arc<dyn ChangeSource> = c;
        Arc::new(ComplianceService::new(
            Portee {
                branche: "confirmations",
                titre: "Confirmations",
                vide: "aucune décision au brouillon : confirmez ou infirmez au moins un élément",
            },
            vec![source],
            publisher.clone(),
            Arc::new(SystemClock),
        ))
    });
    Compliance {
        tracking: Arc::new(ComplianceService::new(
            Portee {
                branche: "liens-coolify",
                titre: "Liens Coolify",
                vide: "aucune liaison au brouillon : ajoutez au moins une stack",
            },
            vec![links.clone()],
            publisher,
            Arc::new(SystemClock),
        )),
        confirmations_tracking,
        links,
    }
}

fn inactive() -> ApiError {
    ApiError(
        StatusCode::NOT_FOUND,
        "conformite_inactive",
        "le menu Conformité n'est pas configuré".into(),
    )
}

fn actor(s: &crate::auth::Session) -> String {
    if s.identity.name.is_empty() {
        s.identity.subject.clone()
    } else {
        s.identity.name.clone()
    }
}

fn app_err(e: AppError) -> ApiError {
    match e {
        AppError::NotFound(m) => ApiError(StatusCode::NOT_FOUND, "introuvable", m),
        AppError::Other(m) => ApiError(StatusCode::CONFLICT, "demande_impossible", m),
        other => {
            tracing::error!(error = %other, "conformité : erreur interne");
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "erreur_interne",
                "erreur interne (voir les journaux)".into(),
            )
        }
    }
}

async fn tracking(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::CoolifyLinksRead, Action::View)?;
    let c = st.operations.compliance.as_ref().ok_or_else(inactive)?;
    Ok(Json(json!(c.tracking.tracking().await.map_err(app_err)?)))
}

async fn coolify_overview(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::CoolifyLinksRead, Action::View)?;
    let c = st.operations.compliance.as_ref().ok_or_else(inactive)?;
    Ok(Json(json!(c.links.overview().await.map_err(app_err)?)))
}

/// Chargement progressif, étape 1 : stacks et contrôles locaux, sans appel à Coolify.
async fn coolify_local(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::CoolifyLinksRead, Action::View)?;
    let c = st.operations.compliance.as_ref().ok_or_else(inactive)?;
    Ok(Json(json!(c
        .links
        .overview_local()
        .await
        .map_err(app_err)?)))
}

#[derive(Deserialize)]
struct StepQuery {
    /// Équipe à lire ; absente : les stacks sans fichier (toutes les équipes).
    equipe: Option<String>,
}

/// Chargement progressif, étape 2 : cartes d'une équipe complétées avec Coolify.
async fn coolify_step(
    State(st): State<Shared>,
    a: crate::access::Access,
    Query(q): Query<StepQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::CoolifyLinksRead, Action::View)?;
    let c = st.operations.compliance.as_ref().ok_or_else(inactive)?;
    Ok(Json(json!(c
        .links
        .overview_step(q.equipe.as_deref())
        .await
        .map_err(app_err)?)))
}

/// Ressources Coolify de toutes les équipes configurées, pour la liste de choix (jetons jamais exposés).
async fn coolify_resources(
    State(st): State<Shared>,
    a: crate::access::Access,
    Query(q): Query<StepQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::CoolifyLinksRead, Action::View)?;
    let c = st.operations.compliance.as_ref().ok_or_else(inactive)?;
    let (ressources, equipes_illisibles) = c
        .links
        .resources(q.equipe.as_deref())
        .await
        .map_err(app_err)?;
    Ok(Json(
        json!({"ressources": ressources, "equipes_illisibles": equipes_illisibles}),
    ))
}

#[derive(Deserialize)]
struct PreviewQuery {
    stack: String,
    equipe: String,
    uuid: String,
}

/// Fichier que produirait le choix d'une ressource (lecture seule : rien n'est enregistré).
async fn coolify_preview(
    State(st): State<Shared>,
    a: crate::access::Access,
    Query(q): Query<PreviewQuery>,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::CoolifyLinksRead, Action::View)?;
    let c = st.operations.compliance.as_ref().ok_or_else(inactive)?;
    Ok(Json(json!(c
        .links
        .preview(&q.stack, &q.equipe, &q.uuid)
        .await
        .map_err(app_err)?)))
}

#[derive(Deserialize)]
struct Choice {
    equipe: String,
    uuid: String,
}

#[derive(Deserialize)]
struct DraftBody {
    stack: String,
    /// Ressource choisie à la main dans la liste ; absente : la correction que l'analyse propose.
    #[serde(default)]
    ressource: Option<Choice>,
    /// `ajouter` (la correction proposée) ou `retirer`.
    action: String,
}

async fn coolify_draft(
    State(st): State<Shared>,
    a: crate::access::Access,
    headers: HeaderMap,
    Json(body): Json<DraftBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_header(&headers)?;
    a.require_global(Permission::CoolifyLinksWrite, Action::ProposeChanges)?;
    let who = actor(&a.session);
    let c = st.operations.compliance.as_ref().ok_or_else(inactive)?;
    match body.action.as_str() {
        "ajouter" => {
            let choix = body
                .ressource
                .as_ref()
                .map(|r| (r.equipe.as_str(), r.uuid.as_str()));
            c.links.draft_add(&body.stack, &who, choix).await
        }
        "retirer" => c.links.draft_remove(&body.stack).await,
        _ => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "demande_invalide",
                "action attendue : ajouter ou retirer".into(),
            ))
        }
    }
    .map_err(app_err)?;
    tracing::info!(acteur = %who, stack = %body.stack, action = %body.action, "conformité : brouillon .coolify.yaml modifié");
    Ok(Json(json!({"ok": true})))
}
