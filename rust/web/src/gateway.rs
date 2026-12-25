//! Écoute exposée à GitHub (port `DEPLOY_LISTEN`) : la même API de tâches que l'interface, authentifiée par le jeton OIDC de
//! GitHub Actions au lieu de la session Keycloak. Un workflow soumet une tâche (`POST /api/tasks`), puis relit son état
//! (`GET /api/tasks/{id}`) et son résultat (`GET /api/tasks/{id}/result`). Il ne voit que les tâches qu'il a lancées : celles de son
//! dépôt. Il ne peut lancer que les pipelines réservées aux workflows (déploiement, sauvegardes, Traefik, crons), et chacune
//! vérifie la liste blanche de la ressource visée avant toute exécution.

use crate::tasks_api::{accepted, result_response, task_error, TaskBody};
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use deployer_application::deploy::{DeployError, DeploymentService, RequestMeta};
use deployer_application::RunService;
use deployer_domain::deploy::Claims;
use deployer_domain::Run;
use serde_json::json;
use std::sync::Arc;

/// Taille maximale d'une demande de tâche : le plus gros plan (sauvegardes, lot Traefik) tient dans 512 Kio.
const MAX_BODY: usize = 768 << 10;

/// Routes de l'écoute GitHub ; `openapi.json` doit les documenter (voir le test de couverture dans `docs`).
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/healthz"),
    ("GET", "/api/pipelines"),
    ("POST", "/api/tasks"),
    ("GET", "/api/tasks/{id}"),
    ("GET", "/api/tasks/{id}/result"),
];

#[derive(Clone)]
pub struct GatewayState {
    /// Vérifie le jeton OIDC de GitHub Actions, tient le journal d'audit et la limitation de débit.
    pub service: Arc<DeploymentService>,
    /// Le répartiteur de tâches, partagé avec l'interface : une seule liste d'exécutions.
    pub runs: Arc<RunService>,
    /// Version publiée, exposée par `/healthz` (confirme un redéploiement automatique). Vide = omise.
    pub version: String,
}

pub fn gateway_router(state: GatewayState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .route("/api/pipelines", get(pipelines))
        .route("/api/tasks", axum::routing::post(submit))
        .route("/api/tasks/{id}", get(read))
        .route("/api/tasks/{id}/result", get(result))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .layer(middleware::from_fn(no_store))
        .with_state(state)
}

async fn no_store(req: axum::extract::Request, next: Next) -> Response {
    let mut resp = next.run(req).await;
    resp.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub(crate) fn auth(h: &HeaderMap) -> Option<&str> {
    h.get(header::AUTHORIZATION).and_then(|v| v.to_str().ok())
}

pub(crate) fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({"code": code, "message": message}))).into_response()
}

/// Statut, code et message d'un échec d'authentification (401 jeton invalide, 503 clés indisponibles).
pub(crate) fn failure(e: DeployError) -> Response {
    match e {
        DeployError::KeysUnavailable | DeployError::CoolifyUnavailable(_) => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_indisponible",
            "vérification du jeton momentanément indisponible",
        ),
        _ => error(
            StatusCode::UNAUTHORIZED,
            "jeton_invalide",
            "jeton absent ou invalide",
        ),
    }
}

fn meta() -> RequestMeta {
    RequestMeta {
        method: "POST",
        path: "/api/tasks".into(),
    }
}

async fn claims(st: &GatewayState, headers: &HeaderMap) -> Result<Claims, Response> {
    st.service
        .authenticate(&meta(), auth(headers))
        .await
        .map_err(failure)
}

/// Une tâche n'est visible que du dépôt qui l'a lancée ; sinon « inconnue », sans distinction.
async fn own_run(st: &GatewayState, cl: &Claims, id: &str) -> Result<Run, Response> {
    let unknown = || error(StatusCode::NOT_FOUND, "introuvable", "tâche inconnue");
    let run = st.runs.get(id).await.map_err(|_| unknown())?;
    if run.trigger.kind == "github" && run.trigger.actor.eq_ignore_ascii_case(&cl.repository) {
        Ok(run)
    } else {
        Err(unknown())
    }
}

async fn healthz(State(st): State<GatewayState>) -> Json<serde_json::Value> {
    if st.version.is_empty() {
        Json(json!({"statut": "ok"}))
    } else {
        Json(json!({"statut": "ok", "version": st.version}))
    }
}

/// Les pipelines que les workflows peuvent lancer, avec leurs entrées.
async fn pipelines(State(st): State<GatewayState>, headers: HeaderMap) -> Response {
    if let Err(r) = claims(&st, &headers).await {
        return r;
    }
    Json(json!(st.runs.github_pipelines())).into_response()
}

async fn submit(State(st): State<GatewayState>, headers: HeaderMap, body: Bytes) -> Response {
    let cl = match claims(&st, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let req: TaskBody = match serde_json::from_slice(&body) {
        Ok(r) => r,
        Err(_) => {
            return error(
                StatusCode::BAD_REQUEST,
                "demande_invalide",
                "corps JSON invalide (attendu {\"pipeline\": …, \"params\": …})",
            )
        }
    };
    match st.runs.submit_github(&req.pipeline, cl, req.params).await {
        Ok(id) => accepted(&req.pipeline, &id),
        Err(e) => task_error(e),
    }
}

async fn read(
    State(st): State<GatewayState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cl = match claims(&st, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match own_run(&st, &cl, &id).await {
        Ok(run) => Json(json!(run)).into_response(),
        Err(r) => r,
    }
}

async fn result(
    State(st): State<GatewayState>,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let cl = match claims(&st, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    match own_run(&st, &cl, &id).await {
        Ok(run) => {
            let own = st.runs.result_for_caller(&run, &cl);
            result_response(&run, own)
        }
        Err(r) => r,
    }
}
