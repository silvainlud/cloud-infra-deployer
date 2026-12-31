//! Point d'entrée unique des actions d'exécution : `POST /api/tasks`.
//!
//! Chaîne : répartiteur (choisit la pipeline) → admission et validation des entrées → ligne d'exécution en base → réponse `202` avec
//! l'identifiant → exécution asynchrone. Tout se relit ensuite avec `GET /api/tasks/{id}` (traces, avertissements, rapport, étapes) et
//! `GET /api/tasks/{id}/result` (résultat, `202` tant que la tâche n'est pas finie). Les mêmes routes sont servies aux workflows
//! GitHub sur l'écoute exposée (voir `gateway`), avec le jeton OIDC de GitHub au lieu de la session. Seules les actions purement
//! d'interface (décider une confirmation, éditer un brouillon) et les entrées d'événements externes (webhook GitHub) restent
//! des appels directs.

use crate::auth::{cookie_value, Session, StepUpAction, COOKIE};
use crate::routes::{require_header, ApiError, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use deployer_application::{RunQuery, RunSort, TaskError};
use deployer_domain::access::Permission;
use deployer_domain::{Action, RunStatus, Trigger};
use serde::Deserialize;
use serde_json::{json, Value};

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/tasks", get(list).post(submit))
        .route("/api/tasks/{id}", get(read))
        .route("/api/tasks/{id}/result", get(result))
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
        TaskError::Conflict(_) => {
            ApiError(StatusCode::CONFLICT, "en_conflit", e.to_string()).into_response()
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
        TaskError::Forbidden(m) => {
            ApiError(StatusCode::FORBIDDEN, "non_autorise", m).into_response()
        }
        TaskError::RateLimited(retry) => {
            let mut r = ApiError(
                StatusCode::TOO_MANY_REQUESTS,
                "trop_de_requetes",
                "limite de débit atteinte".into(),
            )
            .into_response();
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(retry));
            r
        }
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

pub(crate) fn accepted(pipeline: &str, id: &str) -> Response {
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
pub(crate) struct TaskBody {
    pub(crate) pipeline: String,
    #[serde(default)]
    pub(crate) params: Value,
    #[serde(default)]
    pub(crate) step_up: Option<String>,
}

/// Les mêmes contrôles sont nécessaires avant la préparation et juste avant l'admission.
pub(crate) async fn authorize_task(
    st: &Shared,
    s: &Session,
    headers: &HeaderMap,
    req: &TaskBody,
) -> Result<String, ApiError> {
    // Une pipeline de lecture de l'état courant est ouverte au rôle lecteur ; toute autre demande le rôle opérateur.
    let actor = if let Some(need) = deployer_domain::keycloak::requirement(&req.pipeline) {
        // Pipelines Keycloak : droits propres (groupes dédiés), distincts du rôle opérateur historique.
        crate::keycloak_api::authorize(st, s, need)?;
        crate::keycloak_api::exiger_reauth(st, headers, &req.pipeline)?;
        actor_of(s)
    } else if let Some(need) = deployer_domain::cluster::exigence(&req.pipeline) {
        // Pipelines de clusters : administrateur du cluster, mode d'écriture, ré-authentification, confirmation forte.
        crate::cluster_api::admettre(st, s, headers, &req.pipeline, &req.params, need).await?;
        actor_of(s)
    } else if st.runs.open_to_viewers(&req.pipeline)
        && s.role.is_some_and(|r| r.allows(Action::View))
    {
        actor_of(s)
    } else {
        require_operator(s)?
    };
    Ok(actor)
}

async fn submit(
    State(st): State<Shared>,
    a: crate::access::Access,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    require_header(&headers)?;
    let mut req: TaskBody = serde_json::from_slice(&body).map_err(|e| {
        ApiError(
            StatusCode::BAD_REQUEST,
            "demande_invalide",
            format!("corps JSON invalide (attendu {{\"pipeline\": …, \"params\": …}}) : {e}"),
        )
    })?;
    let s = a.session.clone();
    let perimetres = a.model() == crate::auth::AccessModel::Perimetres;
    // Droits par périmètre : classement, impact résolu et permission sur chaque stack touchée ; sinon rôle historique.
    let impact = if perimetres {
        if let Some(need) = deployer_domain::cluster::exigence(&req.pipeline) {
            crate::cluster_api::admettre_perimetres(
                &st,
                &a,
                &headers,
                &req.pipeline,
                &req.params,
                need,
            )
            .await?
        } else {
            crate::access::admit_pipeline(&st, &a, &req.pipeline, &req.params).await?
        }
    } else {
        None
    };
    if perimetres && req.pipeline == deployer_application::deploy::READ_APPLICATIONS {
        // Portée fixée par le serveur (la valeur éventuelle du client est écrasée).
        let (aliases, _) = crate::access::readable_application_aliases(&st, &a).await?;
        if !req.params.is_object() {
            req.params = json!({});
        }
        req.params["alias_autorises"] = json!(aliases);
    }
    if perimetres && req.pipeline == deployer_application::images::PIPELINE_ANALYSE {
        // Portée fixée par le serveur : dossiers de stack couverts par `docker-images.operate`.
        let paths = crate::access::visible_paths(&st, &a, Permission::DockerImagesOperate)
            .await?
            .unwrap_or_default();
        if !req.params.is_object() {
            req.params = json!({});
        }
        req.params["chemins_autorises"] = json!(paths);
    }
    let actor = if perimetres {
        // Garde-fou conservé : adoption et suppression Keycloak exigent une connexion récente, quel que soit le modèle de droits.
        crate::keycloak_api::exiger_reauth(&st, &headers, &req.pipeline)?;
        actor_of(&s)
    } else {
        authorize_task(&st, &s, &headers, &req).await?
    };
    let critique = req.pipeline == deployer_domain::keycloak::PIPELINE_APPLICATION
        || (req.pipeline == deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE
            && req.params.get("apercu").and_then(Value::as_bool) != Some(true));
    let snapshot = if critique {
        // Vérifier le mot réellement soumis avant de comparer l'action liée à l'intention.
        if let Err(e) = st.runs.preparer_action_step_up(&req.pipeline, &req.params) {
            return Ok(task_error(e));
        }
        let params = match st
            .runs
            .preparer_intention_step_up(&req.pipeline, &req.params)
        {
            Ok(params) => params,
            Err(e) => return Ok(task_error(e)),
        };
        let session_id = cookie_value(
            headers.get(header::COOKIE).and_then(|v| v.to_str().ok()),
            COOKIE,
        )
        .ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "non_authentifie",
            "Connexion requise.".into(),
        ))?;
        let id = req.step_up.as_deref().ok_or(ApiError(
            StatusCode::FORBIDDEN,
            "step_up_requis",
            "Une validation Keycloak propre à cette action est requise.".into(),
        ))?;
        let action = st.sessions.step_up_action(&session_id, id).ok_or(ApiError(
            StatusCode::FORBIDDEN,
            "step_up_invalide",
            "Validation expirée, déjà utilisée ou inconnue ; recommencez.".into(),
        ))?;
        let snapshot = snapshot_action(&st, &req.pipeline, &params).await?;
        // L'instantané actualisé a pu modifier les droits et les confirmations.
        if perimetres {
            crate::routes::authorize_intention(&st, &a, &headers, &req).await?;
        } else {
            authorize_task(&st, &s, &headers, &req).await?;
        }
        authorize_snapshot(&st, &a, &s, &req.pipeline, &snapshot).await?;
        let expected = StepUpAction {
            pipeline: req.pipeline.clone(),
            params,
            snapshot,
        };
        if action != expected {
            return Err(ApiError(
                StatusCode::CONFLICT,
                "action_modifiee",
                "L'action ou sa configuration a changé ; recommencez la validation.".into(),
            ));
        }
        let used = st
            .sessions
            .consume_step_up_for(&session_id, id, &expected)
            .ok_or(ApiError(
                StatusCode::FORBIDDEN,
                "step_up_invalide",
                "Validation expirée ou déjà utilisée ; recommencez.".into(),
            ))?;
        if req.pipeline == deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE {
            Some(serde_json::from_value(used.snapshot).map_err(|e| {
                tracing::error!(error = %e, "instantané step-up invalide");
                ApiError(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "erreur_interne",
                    "Instantané invalide.".into(),
                )
            })?)
        } else {
            None
        }
    } else {
        None
    };
    tracing::info!(pipeline = %req.pipeline, acteur = %actor, "tâche demandée");
    let trigger = Trigger {
        kind: "manual".into(),
        actor,
    };
    Ok(
        match if let Some(snapshot) = snapshot {
            st.runs
                .submit_cluster_scoped(trigger, req.params, snapshot, impact)
                .await
        } else if perimetres {
            st.runs
                .submit_scoped(&req.pipeline, trigger, req.params, impact)
                .await
        } else {
            st.runs.submit(&req.pipeline, trigger, req.params).await
        } {
            Ok(id) => accepted(&req.pipeline, &id),
            Err(e) => task_error(e),
        },
    )
}

pub(crate) async fn authorize_snapshot(
    st: &Shared,
    a: &crate::access::Access,
    session: &Session,
    pipeline: &str,
    snapshot: &Value,
) -> Result<(), ApiError> {
    if pipeline == deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE {
        let snapshot: deployer_application::cluster::SnapshotRedemarrage =
            serde_json::from_value(snapshot.clone()).map_err(|e| {
                tracing::error!(error = %e, "instantané step-up invalide");
                ApiError(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "erreur_interne",
                    "Instantané invalide.".into(),
                )
            })?;
        let cw = st.operations.clusters.as_ref().ok_or(ApiError(
            StatusCode::NOT_FOUND,
            "clusters_inactif",
            "Les clusters ne sont pas configurés.".into(),
        ))?;
        if a.model() == crate::auth::AccessModel::Perimetres {
            // Modèle périmétré : `clusters.operate` sur toutes les stacks de la définition préparée (pas de groupes de la définition).
            let impact = crate::cluster_api::impact_du_cluster(st, snapshot.definition()).await?;
            a.require_action(
                deployer_domain::access::Permission::ClustersOperate,
                &impact,
                deployer_domain::Action::LaunchPipeline,
            )?;
        } else if !cw.peut_lancer(st, session, snapshot.definition()) {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "role_cluster_insuffisant",
                "Vous ne disposez pas des droits pour la définition préparée.".into(),
            ));
        }
    }
    Ok(())
}

pub(crate) async fn snapshot_action(
    st: &Shared,
    pipeline: &str,
    params: &Value,
) -> Result<Value, ApiError> {
    if pipeline != deployer_domain::cluster::PIPELINE_CLUSTER_REDEMARRAGE {
        return Ok(Value::Null);
    }
    let cw = st.operations.clusters.as_ref().ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "clusters_inactif",
        "Les clusters ne sont pas configurés.".into(),
    ))?;
    let nom = params
        .get("cluster")
        .and_then(Value::as_str)
        .ok_or(ApiError(
            StatusCode::UNPROCESSABLE_ENTITY,
            "entrees_invalides",
            "Nom du cluster manquant.".into(),
        ))?;
    let snapshot = cw
        .service
        .snapshot_redemarrage(nom)
        .await
        .map_err(ApiError::from)?;
    serde_json::to_value(snapshot).map_err(|e| {
        tracing::error!(error = %e, "sérialisation de l'instantané impossible");
        ApiError(
            StatusCode::INTERNAL_SERVER_ERROR,
            "erreur_interne",
            "Instantané indisponible.".into(),
        )
    })
}

/// Critères de `GET /api/tasks` (voir openapi.json). Les listes sont séparées par des virgules.
#[derive(Deserialize)]
struct ListQuery {
    /// Type de tâche (id de pipeline), un ou plusieurs.
    pipeline: Option<String>,
    /// Types de tâche écartés, séparés par des virgules.
    exclure: Option<String>,
    /// `running`, `succeeded`, `failed`, `interrupted`, un ou plusieurs.
    statut: Option<String>,
    /// Alias de ressources.yaml (entrée `ressource` de la tâche).
    ressource: Option<String>,
    /// Origine : `manual`, `github`, `webhook`…
    origine: Option<String>,
    acteur: Option<String>,
    /// Tâches enfants de la tâche indiquée (son identifiant).
    parent: Option<String>,
    /// `oui` : inclut les tâches enfants dans la liste (masquées par défaut, sauf filtre explicite par type de tâche).
    enfants: Option<String>,
    /// Recherche texte (sans casse) : identifiant, type, auteur, ressource, résumé.
    q: Option<String>,
    /// Début de la tâche, RFC 3339 : `depuis` inclus, `avant` exclu.
    depuis: Option<String>,
    avant: Option<String>,
    /// `debut` (défaut), `fin`, `pipeline` ou `statut`.
    tri: Option<String>,
    /// `desc` (défaut) ou `asc`.
    ordre: Option<String>,
    limit: Option<usize>,
    offset: Option<usize>,
    /// `resultat` : joint le résultat de chaque tâche (plus lourd).
    avec: Option<String>,
}

fn bad_filter(m: String) -> ApiError {
    ApiError(StatusCode::BAD_REQUEST, "filtre_invalide", m)
}

fn csv(v: &Option<String>) -> Vec<String> {
    v.as_deref()
        .map(|s| {
            s.split(',')
                .map(|x| x.trim().to_string())
                .filter(|x| !x.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

fn instant(
    name: &str,
    v: &Option<String>,
) -> Result<Option<chrono::DateTime<chrono::Utc>>, ApiError> {
    v.as_deref()
        .map(|s| {
            chrono::DateTime::parse_from_rfc3339(s)
                .map(|d| d.with_timezone(&chrono::Utc))
                .map_err(|_| {
                    bad_filter(format!(
                        "{name} : date RFC 3339 attendue (ex. 2026-12-25T00:00:00Z)"
                    ))
                })
        })
        .transpose()
}

impl ListQuery {
    fn parse(&self) -> Result<(RunQuery, bool), ApiError> {
        let statuses = csv(&self.statut)
            .into_iter()
            .map(|s| match s.as_str() {
                "running" => Ok(RunStatus::Running),
                "succeeded" => Ok(RunStatus::Succeeded),
                "failed" => Ok(RunStatus::Failed),
                "interrupted" => Ok(RunStatus::Interrupted),
                x => Err(bad_filter(format!(
                    "statut : {x} inconnu (running, succeeded, failed, interrupted)"
                ))),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let sort = match self.tri.as_deref().unwrap_or("debut") {
            "debut" => RunSort::Start,
            "fin" => RunSort::End,
            "pipeline" => RunSort::Pipeline,
            "statut" => RunSort::Status,
            x => {
                return Err(bad_filter(format!(
                    "tri : {x} inconnu (debut, fin, pipeline, statut)"
                )))
            }
        };
        let ascending = match self.ordre.as_deref().unwrap_or("desc") {
            "desc" => false,
            "asc" => true,
            x => return Err(bad_filter(format!("ordre : {x} inconnu (asc, desc)"))),
        };
        let with_result = match self.avec.as_deref() {
            None | Some("") => false,
            Some("resultat") => true,
            Some(x) => return Err(bad_filter(format!("avec : {x} inconnu (resultat)"))),
        };
        let non_empty = |v: &Option<String>| v.clone().filter(|s| !s.is_empty());
        Ok((
            RunQuery {
                pipelines: csv(&self.pipeline),
                exclude_pipelines: csv(&self.exclure),
                statuses,
                resource: non_empty(&self.ressource),
                origin: non_empty(&self.origine),
                actor: non_empty(&self.acteur),
                parent: non_empty(&self.parent),
                include_children: self.enfants.as_deref() == Some("oui")
                    || !csv(&self.pipeline).is_empty(),
                text: non_empty(&self.q),
                since: instant("depuis", &self.depuis)?,
                until: instant("avant", &self.avant)?,
                sort,
                ascending,
                limit: self.limit.unwrap_or(50).clamp(1, 200),
                offset: self.offset.unwrap_or(0),
                visibility: None,
            },
            with_result,
        ))
    }
}

/// Recherche de tâches : filtres, tri et pagination. Sans le résultat ni les traces (légère) ; `avec=resultat` joint le résultat.
async fn list(
    State(st): State<Shared>,
    a: crate::access::Access,
    Query(q): Query<ListQuery>,
) -> Result<Json<Value>, ApiError> {
    a.require_feature(Permission::ExecutionsRead, Action::View)?;
    let (mut query, with_result) = q.parse()?;
    // Filtré avant le total et la pagination : aucune tâche hors périmètre n'est comptée.
    query.visibility = a.run_visibility();
    let page = st.runs.search(&query).await?;
    let items: Vec<Value> = page
        .items
        .iter()
        .map(|r| {
            let mut v = json!({"id": r.id, "pipeline": r.pipeline, "trigger": r.trigger, "status": r.status, "started_at": r.started_at,
                   "finished_at": r.finished_at, "parent_id": r.parent_id, "summary": r.report.as_ref().map(|x| x.summary.clone()), "params": r.params});
            if with_result {
                v["resultat"] = r.report.as_ref().map_or(Value::Null, |x| x.result.clone());
            }
            v
        })
        .collect();
    let mut items = items;
    if with_result {
        for (v, r) in items.iter_mut().zip(page.items.iter()) {
            crate::read_scope::restrict(&st, &a, &r.pipeline, &mut v["resultat"]).await?;
        }
    }
    Ok(Json(
        json!({"total": page.total, "limit": query.limit, "offset": query.offset, "taches": items}),
    ))
}

/// Tâche lue par identifiant : hors périmètre, elle est indiscernable d'une tâche inexistante (404).
async fn visible_run(
    st: &Shared,
    a: &crate::access::Access,
    id: &str,
) -> Result<deployer_domain::Run, ApiError> {
    let run = st.runs.get(id).await?;
    if a.run_visibility().is_some_and(|v| !v.admits(&run)) {
        return Err(ApiError(
            StatusCode::NOT_FOUND,
            "introuvable",
            format!("run {id} introuvable"),
        ));
    }
    Ok(run)
}

/// Exécution complète : entrées, traces (info, avertissements, erreurs), rapport, étapes (le workflow) et constats.
async fn read(
    State(st): State<Shared>,
    a: crate::access::Access,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    a.require_feature(Permission::ExecutionsRead, Action::View)?;
    let run = visible_run(&st, &a, &id).await?;
    let pipeline = run.pipeline.clone();
    let mut run = json!(run);
    if let Some(r) = run.pointer_mut("/report/result") {
        crate::read_scope::restrict(&st, &a, &pipeline, r).await?;
    }
    if let Some(l) = &st.operations.links {
        l.enrich(&mut run);
    }
    Ok(Json(run))
}

/// Résultat d'une tâche : `202` tant qu'elle tourne, `200` une fois finie (réussie ou échouée : voir `statut`).
async fn result(
    State(st): State<Shared>,
    a: crate::access::Access,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    a.require_feature(Permission::ExecutionsRead, Action::View)?;
    let mut run = visible_run(&st, &a, &id).await?;
    if let Some(report) = run.report.as_mut() {
        crate::read_scope::restrict(&st, &a, &run.pipeline, &mut report.result).await?;
    }
    Ok(result_response(&run, None))
}

/// Corps et statut du résultat d'une tâche. `own` remplace le résultat enregistré quand l'appelant a droit à davantage (voir
/// `Pipeline::result_for_caller`).
pub(crate) fn result_response(run: &deployer_domain::Run, own: Option<Value>) -> Response {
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
        "reprise": run.resume,
        "debut": run.started_at,
        "fin": run.finished_at,
        "resume": summary,
        "resultat": own.unwrap_or(result),
        "constats": findings,
        "url": format!("/api/tasks/{}", run.id),
    });
    let code = if finished {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    (code, Json(body)).into_response()
}
