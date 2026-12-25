//! Point d'entrée unique des actions d'exécution : `POST /api/tasks`.
//!
//! Chaîne : répartiteur (choisit la pipeline) → validation des entrées → ligne d'exécution en base → réponse `202` avec l'identifiant
//! → exécution asynchrone. Tout se relit ensuite avec `GET /api/tasks/{id}` (traces, avertissements, rapport, étapes) et
//! `GET /api/tasks/{id}/result` (résultat, `202` tant que la tâche n'est pas finie). Seules les actions purement d'interface
//! (décider une confirmation, éditer un brouillon) restent des appels directs.

use crate::auth::Session;
use crate::routes::{require_header, ApiError, Authed, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_application::TaskError;
use deployer_domain::{Action, RunStatus, Trigger};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/tasks", get(list).post(submit))
        .route("/api/tasks/{id}", get(read))
        .route("/api/tasks/{id}/result", get(result))
        // Anciennes routes des runs, conservées pour le front existant : mêmes données, même modèle.
        .route("/api/pipelines/{id}/runs", post(launch_legacy))
        .route("/api/runs", get(list))
        .route("/api/runs/{id}", get(read))
}

/// Nom affiché de l'auteur d'une action (nom, sinon identifiant du compte).
pub(crate) fn actor_of(s: &Session) -> String {
    if s.identity.name.is_empty() {
        s.identity.subject.clone()
    } else {
        s.identity.name.clone()
    }
}

/// Droit de lancer une tâche : rôle opérateur.
pub(crate) fn require_operator(s: &Session) -> Result<String, ApiError> {
    if !s.role.is_some_and(|r| r.allows(Action::LaunchPipeline)) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "role_insuffisant",
            "le rôle opérateur est requis pour lancer une tâche".into(),
        ));
    }
    Ok(actor_of(s))
}

/// Refus avant exécution : 404 pipeline inconnue, 422 entrées invalides, 409 déjà en cours ou non lançable.
pub(crate) fn task_error(e: TaskError) -> Response {
    match e {
        TaskError::Unknown(p) => ApiError(
            StatusCode::NOT_FOUND,
            "pipeline_inconnue",
            format!("pipeline {p} inconnue"),
        )
        .into_response(),
        TaskError::NotLaunchable(_) => {
            ApiError(StatusCode::CONFLICT, "non_lancable", e.to_string()).into_response()
        }
        TaskError::Busy(_) => {
            ApiError(StatusCode::CONFLICT, "deja_en_cours", e.to_string()).into_response()
        }
        TaskError::Invalid(problems) => (
            StatusCode::UNPROCESSABLE_ENTITY,
            Json(json!({
                "code": "entrees_invalides",
                "message": format!("entrées invalides : {}", problems.join(" ; ")),
                "erreurs": problems,
            })),
        )
            .into_response(),
        TaskError::Store(m) => {
            tracing::error!(erreur = %m, "tâche : enregistrement impossible");
            ApiError(
                StatusCode::INTERNAL_SERVER_ERROR,
                "erreur_interne",
                "erreur interne (voir les journaux)".into(),
            )
            .into_response()
        }
    }
}

fn accepted(pipeline: &str, id: &str) -> Response {
    let url = format!("/api/tasks/{id}");
    let mut r = (
        StatusCode::ACCEPTED,
        Json(json!({"id": id, "pipeline": pipeline, "statut": "running", "url": url, "resultat": format!("{url}/result")})),
    )
        .into_response();
    if let Ok(v) = HeaderValue::from_str(&url) {
        r.headers_mut().insert(header::LOCATION, v);
    }
    r
}

#[derive(Deserialize)]
struct TaskBody {
    pipeline: String,
    #[serde(default)]
    params: Value,
}

async fn submit(
    State(st): State<Shared>,
    Authed(s): Authed,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    require_header(&headers)?;
    let actor = require_operator(&s)?;
    let req: TaskBody = serde_json::from_slice(&body).map_err(|e| {
        ApiError(
            StatusCode::BAD_REQUEST,
            "demande_invalide",
            format!("corps JSON invalide (attendu {{\"pipeline\": …, \"params\": …}}) : {e}"),
        )
    })?;
    tracing::info!(pipeline = %req.pipeline, acteur = %actor, "tâche demandée");
    let trigger = Trigger {
        kind: "manual".into(),
        actor,
    };
    Ok(
        match st.runs.submit(&req.pipeline, trigger, req.params).await {
            Ok(id) => accepted(&req.pipeline, &id),
            Err(e) => task_error(e),
        },
    )
}

/// `POST /api/pipelines/{id}/runs` : ancienne forme de la soumission, sans entrées.
async fn launch_legacy(
    State(st): State<Shared>,
    Authed(s): Authed,
    Path(id): Path<String>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    require_header(&headers)?;
    let actor = require_operator(&s)?;
    tracing::info!(pipeline = %id, acteur = %actor, "lancement manuel");
    let trigger = Trigger {
        kind: "manual".into(),
        actor,
    };
    Ok(match st.runs.submit(&id, trigger, Value::Null).await {
        Ok(run) => (StatusCode::ACCEPTED, Json(json!({"id": run}))).into_response(),
        Err(e) => task_error(e),
    })
}

#[derive(Deserialize)]
struct ListQuery {
    limit: Option<usize>,
    pipeline: Option<String>,
    statut: Option<String>,
}

async fn list(
    State(st): State<Shared>,
    _a: Authed,
    Query(q): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    let limit = q.limit.unwrap_or(50).min(200);
    // Filtrer après lecture : on lit large pour que le filtre ne vide pas la page.
    let wide = if q.pipeline.is_some() || q.statut.is_some() {
        200
    } else {
        limit
    };
    let light: Vec<_> = st
        .runs
        .list(wide)
        .await?
        .into_iter()
        .filter(|r| q.pipeline.as_deref().is_none_or(|p| r.pipeline == p))
        .filter(|r| {
            q.statut
                .as_deref()
                .is_none_or(|s| json!(r.status).as_str() == Some(s))
        })
        .take(limit)
        // Liste : sans les traces détaillées, pour rester légère.
        .map(|r| {
            json!({"id": r.id, "pipeline": r.pipeline, "trigger": r.trigger, "status": r.status, "started_at": r.started_at,
                   "finished_at": r.finished_at, "summary": r.report.as_ref().map(|x| x.summary.clone())})
        })
        .collect();
    Ok(Json(json!(light)))
}

/// Exécution complète : entrées, traces (info, avertissements, erreurs), rapport, étapes (le workflow) et constats.
async fn read(
    State(st): State<Shared>,
    _a: Authed,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    let mut run = json!(st.runs.get(&id).await?);
    if let Some(l) = &st.operations.links {
        l.enrich(&mut run);
    }
    Ok(Json(run))
}

/// Résultat d'une tâche : `202` tant qu'elle tourne, `200` une fois finie (réussie ou échouée : voir `statut`).
async fn result(
    State(st): State<Shared>,
    _a: Authed,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let run = st.runs.get(&id).await?;
    let finished = run.status != RunStatus::Running;
    let (summary, result, findings) = match &run.report {
        Some(r) => (Some(r.summary.clone()), r.result.clone(), json!(r.findings)),
        None => (None, Value::Null, json!([])),
    };
    let body = json!({
        "id": run.id,
        "pipeline": run.pipeline,
        "statut": run.status,
        "termine": finished,
        "debut": run.started_at,
        "fin": run.finished_at,
        "resume": summary,
        "resultat": result,
        "constats": findings,
        "url": format!("/api/tasks/{}", run.id),
    });
    let code = if finished {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    Ok((code, Json(body)).into_response())
}

/// Pour les routes historiques qui répondaient d'un seul coup : soumet la tâche, attend sa fin (au plus une minute) et rend son
/// résultat structuré ; un refus attendu (`report.result.erreur`) devient l'erreur HTTP d'origine. La tâche reste tracée comme les autres.
pub(crate) async fn run_and_wait(
    st: &Shared,
    pipeline: &str,
    actor: String,
) -> Result<Value, Response> {
    let trigger = Trigger {
        kind: "manual".into(),
        actor,
    };
    let id = st
        .runs
        .submit(pipeline, trigger, Value::Null)
        .await
        .map_err(task_error)?;
    let run = st
        .runs
        .wait_finished(&id, std::time::Duration::from_secs(60))
        .await
        .map_err(|e| ApiError::from(e).into_response())?;
    let result = deployer_application::task_pipelines::result_of(&run).clone();
    match run.status {
        RunStatus::Succeeded => Ok(result),
        RunStatus::Running => Err((
            StatusCode::ACCEPTED,
            Json(
                json!({"id": run.id, "statut": "running", "url": format!("/api/tasks/{}", run.id)}),
            ),
        )
            .into_response()),
        RunStatus::Failed => {
            let e = &result["erreur"];
            let status = e["statut"]
                .as_u64()
                .and_then(|n| StatusCode::from_u16(n as u16).ok())
                .unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
            let code = e["code"].as_str().unwrap_or("tache_echouee").to_string();
            let msg = e["message"]
                .as_str()
                .map(str::to_string)
                .unwrap_or_else(|| {
                    run.report
                        .as_ref()
                        .map_or_else(|| "la tâche a échoué".into(), |r| r.summary.clone())
                });
            Err((
                status,
                Json(json!({"code": code, "message": msg, "id": run.id})),
            )
                .into_response())
        }
    }
}
