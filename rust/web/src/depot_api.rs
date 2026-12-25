//! Fraîcheur du clone cloud-infra lu par le service : révision, âge, alerte « données périmées », synchronisation immédiate.
//!
//! Lecture : tout compte autorisé. Synchroniser : rôle opérateur et en-tête `X-Requested-With: deployer` ; l'action est journalisée
//! avec l'acteur et l'origine de la cible, jamais l'adresse complète (elle peut porter un jeton).

use crate::routes::{require_header, ApiError, Authed, Shared};
use axum::body::Bytes;
use axum::extract::State;
use axum::http::{HeaderMap, StatusCode};
use axum::response::IntoResponse;
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_application::depot::{parse_max_age, DepotService};
use deployer_application::{task_pipelines, InfraRepo, RepoSync, RunService, TaskError};
use deployer_domain::{Action, Trigger};
use serde_json::json;
use std::sync::Arc;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/depot", get(state))
        .route("/api/depot/synchroniser", post(sync_now))
        .route("/api/depot/webhook", post(webhook))
}

/// Mode de synchronisation choisi par l'environnement : `git fetch` intégré (`DEPLOYER_REPO_GIT_URL`, recommandé), sinon webhook
/// d'un relais externe (`DEPLOY_GITSYNC_URL`, ancien sidecar), sinon aucune. Le second résultat est le dépôt à lire (`<CLOUD_INFRA_DIR>/current`).
pub fn build_sync(
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<(Arc<dyn RepoSync>, Option<std::path::PathBuf>), String> {
    if let Some(cfg) = deployer_adapters::GitCloneConfig::from_env(env)? {
        let current = cfg.current();
        return Ok((
            Arc::new(deployer_adapters::GitCloneSync::new(cfg)),
            Some(current),
        ));
    }
    Ok((
        Arc::new(deployer_adapters::HttpGitSync::new(
            env("DEPLOY_GITSYNC_URL").as_deref(),
        )),
        None,
    ))
}

/// Variables : `DEPLOYER_REPO_MAX_AGE` (défaut 15m), `DEPLOYER_REPO_WEBHOOK_SECRET` (active `/api/depot/webhook`) et celles de [`build_sync`].
pub fn build_service(
    repo: Arc<dyn InfraRepo>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Arc<DepotService>, String> {
    let (sync, _) = build_sync(env)?;
    build_service_with(repo, sync, env)
}

pub fn build_service_with(
    repo: Arc<dyn InfraRepo>,
    sync: Arc<dyn RepoSync>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Arc<DepotService>, String> {
    let max_age = parse_max_age(env("DEPLOYER_REPO_MAX_AGE").as_deref())?;
    Ok(Arc::new(
        DepotService::new(repo, sync, max_age)
            .with_webhook_secret(env("DEPLOYER_REPO_WEBHOOK_SECRET")),
    ))
}

/// Minuteur de secours : `DEPLOYER_REPO_SYNC_INTERVAL` (défaut 15m, `0` pour le couper). Le webhook et le bouton restent les moyens normaux.
/// Sans synchronisation configurée, rien n'est lancé. Chaque passage soumet la tâche `depot-synchronisation` au répartiteur : il a donc
/// son exécution, ses traces et son rapport dans l'historique, comme toute autre action.
pub fn spawn_fallback_timer(
    svc: Arc<DepotService>,
    runs: Arc<RunService>,
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<bool, String> {
    let raw = env("DEPLOYER_REPO_SYNC_INTERVAL");
    if raw.as_deref().map(str::trim) == Some("0") {
        return Ok(false);
    }
    let every = parse_max_age(raw.as_deref())
        .map_err(|e| e.replace("DEPLOYER_REPO_MAX_AGE", "DEPLOYER_REPO_SYNC_INTERVAL"))?
        .to_std()
        .unwrap_or(std::time::Duration::from_secs(900));
    if svc.sync_unavailable().is_some() {
        return Ok(false);
    }
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(every);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        tick.tick().await; // la synchronisation initiale est faite au démarrage
        loop {
            tick.tick().await;
            submit_sync(&runs, "timer", "minuteur de secours").await;
        }
    });
    Ok(true)
}

/// Soumet la synchronisation du clone au répartiteur. Une synchronisation déjà en cours suffit (idempotente) : ce n'est pas une erreur.
async fn submit_sync(runs: &Arc<RunService>, kind: &str, actor: &str) {
    let trigger = Trigger {
        kind: kind.into(),
        actor: actor.into(),
    };
    match runs
        .submit(task_pipelines::DEPOT_SYNC, trigger, serde_json::Value::Null)
        .await
    {
        Ok(id) => tracing::info!(tache = %id, origine = %actor, "dépôt : synchronisation soumise"),
        Err(TaskError::Busy(_)) => {
            tracing::debug!(origine = %actor, "dépôt : synchronisation déjà en cours")
        }
        Err(e) => {
            tracing::warn!(erreur = %e, origine = %actor, "dépôt : synchronisation non soumise")
        }
    }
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
) -> Result<axum::response::Response, ApiError> {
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
    service(&st)?;
    // Passe par la tâche `depot-synchronisation` (tracée dans l'historique) ; la route attend son résultat.
    Ok(
        match crate::tasks_api::run_and_wait(
            &st,
            deployer_application::task_pipelines::DEPOT_SYNC,
            who.clone(),
        )
        .await
        {
            Ok(r) => {
                tracing::info!(acteur = %who, sha = ?r["sha"], change = ?r["modifie"], "dépôt : synchronisation immédiate demandée");
                Json(json!({"ok": true, "revision": r["sha"], "change": r["modifie"]}))
                    .into_response()
            }
            Err(resp) => resp,
        },
    )
}

/// Webhook GitHub `push` : signature HMAC-SHA256 obligatoire (`DEPLOYER_REPO_WEBHOOK_SECRET`), pas de session. Répond tout de suite (202) et
/// synchronise en arrière-plan ; la synchronisation est idempotente, un push sur une autre branche ne coûte qu'un fetch sans effet.
async fn webhook(
    State(st): State<Shared>,
    headers: HeaderMap,
    body: Bytes,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    let svc = st.operations.depot.clone();
    let Some((_, secret)) = svc
        .as_ref()
        .and_then(|s| s.webhook_secret().map(|k| (s.clone(), k.to_string())))
    else {
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "webhook_inactif",
            "le webhook n'est pas configuré (aucune signature n'est acceptée)".into(),
        ));
    };
    let sig = headers
        .get("x-hub-signature-256")
        .and_then(|v| v.to_str().ok());
    if !deployer_adapters::webhook_signature::verify(&secret, &body, sig) {
        tracing::warn!("dépôt : webhook refusé (signature invalide)");
        return Err(ApiError(
            StatusCode::UNAUTHORIZED,
            "signature_invalide",
            "signature absente ou invalide".into(),
        ));
    }
    match headers.get("x-github-event").and_then(|v| v.to_str().ok()) {
        Some("ping") => Ok((StatusCode::OK, Json(json!({"ok": true, "pong": true})))),
        Some("push") => {
            // Tâche tracée (historique, journaux, rapport) ; la réponse 202 n'attend pas sa fin.
            let runs = st.runs.clone();
            tokio::spawn(async move { submit_sync(&runs, "github", "webhook GitHub").await });
            Ok((StatusCode::ACCEPTED, Json(json!({"ok": true}))))
        }
        _ => Ok((StatusCode::OK, Json(json!({"ok": true, "ignore": true})))),
    }
}
