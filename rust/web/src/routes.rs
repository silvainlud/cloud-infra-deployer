use crate::auth::{cookie_value, AuthMode, Session, Sessions, COOKIE};
use crate::status::StatusService;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_application::{AppError, QueryService, RunService};
use deployer_domain::{Action, Policy};
use serde::Deserialize;
use serde_json::json;
use std::path::PathBuf;
use std::sync::Arc;
use tower_http::services::{ServeDir, ServeFile};

/// Routes de l'interface ; `openapi.json` les documente (sauf le retour de connexion, voir `docs`).
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/healthz"),
    ("GET", "/auth/login"),
    ("GET", "/auth/callback"),
    ("POST", "/auth/logout"),
    ("GET", "/api/me"),
    ("GET", "/api/pipelines"),
    ("POST", "/api/tasks"),
    ("GET", "/api/tasks"),
    ("GET", "/api/tasks/{id}"),
    ("GET", "/api/tasks/{id}/result"),
    ("POST", "/api/pipelines/{id}/runs"),
    ("GET", "/api/runs"),
    ("GET", "/api/runs/{id}"),
    ("GET", "/api/diagram"),
    ("GET", "/api/diagram/status"),
    ("GET", "/api/traefik"),
    ("GET", "/api/crons"),
    ("GET", "/api/applications"),
    ("GET", "/api/sauvegardes"),
    ("POST", "/api/sauvegardes/sync"),
    ("GET", "/api/sauvegardes/sync/{id}"),
    ("GET", "/api/confirmations"),
    ("PUT", "/api/confirmations/decision"),
    ("POST", "/api/confirmations/pull-request"),
    ("GET", "/api/conformite"),
    ("POST", "/api/conformite/pull-request"),
    ("GET", "/api/conformite/coolify"),
    ("PUT", "/api/conformite/coolify/brouillon"),
    ("GET", "/api/depot"),
    ("POST", "/api/depot/synchroniser"),
    ("POST", "/api/depot/webhook"),
];

/// Gestionnaires du proxy de déploiement vus par l'interface (lecture seule) ; vides si le volet n'est pas configuré.
#[derive(Clone, Default)]
pub struct OperationViews {
    pub traefik: Option<Arc<deployer_application::traefik::TraefikManager>>,
    pub crons: Option<Arc<deployer_application::crons::CronsManager>>,
    /// Volet sauvegardes de l'interface (état agrégé et synchronisation lancée comme un run) ; absent sans jobs.yaml configuré.
    pub backups: Option<Arc<deployer_application::backups::overview::BackupsUi>>,
    /// Lecture de la base partagée avec le proxy (mode `ui`) : les opérations Traefik et crons créées par l'autre processus.
    pub reader: Option<Arc<dyn deployer_application::operations::OperationStore>>,
    /// Racine du dépôt cloud-infra : sert la vue en lecture seule de l'onglet Traefik (routes déclarées, `traefik.yaml`).
    pub repo_root: Option<PathBuf>,
    /// Onglet « Confirmations » : éléments « à confirmer » de cloud-infra, brouillon et proposition de pull request.
    pub confirmations: Option<Arc<deployer_application::confirmations::ConfirmationService>>,
    /// Liens vers les ressources (outils, Coolify, dépôt) ajoutés aux éléments des rapports d'exécution.
    pub links: Option<Arc<crate::run_links::RunLinks>>,
    /// Fraîcheur du clone cloud-infra lu (révision, âge, synchronisation immédiate).
    pub depot: Option<Arc<deployer_application::depot::DepotService>>,
    /// Menu « Conformité » : suivi commun, pull request unique, liaisons `.coolify.yaml`.
    pub compliance: Option<Arc<crate::compliance_api::Compliance>>,
    /// Service de déploiement (`ressources.yaml`) : page Applications ; absent sans `DEPLOY_RESSOURCES_FILE`.
    pub deployments: Option<Arc<deployer_application::deploy::DeploymentService>>,
}

pub struct AppState {
    pub runs: Arc<RunService>,
    pub queries: QueryService,
    pub diagram_status: Arc<StatusService>,
    pub auth: AuthMode,
    pub policy: Policy,
    pub sessions: Sessions,
    pub secure_cookies: bool,
    pub version: String,
    pub web_dist: PathBuf,
    pub operations: OperationViews,
}

pub(crate) type Shared = Arc<AppState>;

pub(crate) struct ApiError(
    pub(crate) StatusCode,
    pub(crate) &'static str,
    pub(crate) String,
);

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        (self.0, Json(json!({"code": self.1, "message": self.2}))).into_response()
    }
}

impl From<AppError> for ApiError {
    fn from(e: AppError) -> Self {
        match e {
            AppError::NotFound(m) => ApiError(StatusCode::NOT_FOUND, "introuvable", m),
            AppError::Conflict(m) => ApiError(StatusCode::CONFLICT, "conflit", m),
            other => {
                tracing::error!(error = %other, "erreur interne");
                ApiError(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "erreur_interne",
                    "erreur interne (voir les journaux)".into(),
                )
            }
        }
    }
}

/// Session authentifiée disposant d'un rôle (sinon 401 / 403).
pub(crate) struct Authed(pub(crate) Session);

impl FromRequestParts<Shared> for Authed {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, st: &Shared) -> Result<Self, ApiError> {
        let id = cookie_value(
            parts
                .headers
                .get(header::COOKIE)
                .and_then(|v| v.to_str().ok()),
            COOKIE,
        );
        let s = id.and_then(|i| st.sessions.get(&i)).ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "non_authentifie",
            "connexion requise".into(),
        ))?;
        if s.role.is_none() {
            return Err(ApiError(
                StatusCode::FORBIDDEN,
                "aucun_role",
                "votre compte n'appartient à aucun groupe autorisé".into(),
            ));
        }
        Ok(Authed(s))
    }
}

fn session_cookie(value: &str, max_age: u32, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}"
    ))
    .unwrap()
}

pub fn router(state: AppState) -> Router {
    let index = state.web_dist.join("index.html");
    let statics = ServeDir::new(&state.web_dist).fallback(ServeFile::new(index));
    let st: Shared = Arc::new(state);
    let mut app = Router::new()
        .route("/healthz", get(healthz))
        .route("/auth/login", get(login))
        .route("/auth/callback", get(callback))
        .route("/auth/logout", post(logout))
        .route("/api/me", get(me))
        .route("/api/pipelines", get(pipelines))
        .route("/api/diagram", get(diagram))
        .route("/api/diagram/status", get(diagram_status))
        .route("/api/traefik", get(traefik_view))
        .route("/api/crons", get(crons_view))
        .route("/api/applications", get(applications_view))
        .route("/api/sauvegardes", get(backups_view))
        .route("/api/sauvegardes/sync", post(backups_sync))
        .route("/api/sauvegardes/sync/{id}", get(backups_sync_get))
        .merge(crate::tasks_api::routes())
        .merge(crate::confirmations_api::routes())
        .merge(crate::depot_api::routes())
        .merge(crate::compliance_api::routes());
    // Swagger : uniquement en développement local, jamais derrière OIDC.
    if matches!(st.auth, AuthMode::Dev(_)) {
        app = app.merge(crate::docs::routes());
    }
    app.fallback_service(statics).with_state(st)
}

async fn healthz(State(st): State<Shared>) -> Json<serde_json::Value> {
    Json(json!({"statut": "ok", "version": st.version}))
}

async fn login(State(st): State<Shared>) -> Response {
    match &st.auth {
        AuthMode::Dev(identity) => {
            let role = st
                .policy
                .role_for(identity)
                .or(Some(deployer_domain::Role::Operator));
            let id = st.sessions.create(Session {
                identity: identity.clone(),
                role,
            });
            let mut h = HeaderMap::new();
            h.insert(header::SET_COOKIE, session_cookie(&id, 8 * 3600, false));
            (h, Redirect::to("/")).into_response()
        }
        AuthMode::Oidc(c) => match c.begin().await {
            Ok((url, pending)) => {
                st.sessions.remember_login(pending);
                Redirect::to(&url).into_response()
            }
            Err(e) => {
                tracing::error!(error = %e, "début de connexion OIDC impossible");
                ApiError(
                    StatusCode::BAD_GATEWAY,
                    "oidc_indisponible",
                    "fournisseur d'identité injoignable".into(),
                )
                .into_response()
            }
        },
    }
}

#[derive(Deserialize)]
struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

async fn callback(State(st): State<Shared>, Query(q): Query<CallbackQuery>) -> Response {
    let AuthMode::Oidc(client) = &st.auth else {
        return Redirect::to("/").into_response();
    };
    if let Some(e) = q.error {
        tracing::warn!(error = %e, "connexion refusée par le fournisseur");
        return ApiError(
            StatusCode::FORBIDDEN,
            "connexion_refusee",
            "connexion refusée".into(),
        )
        .into_response();
    }
    let (Some(code), Some(state)) = (q.code, q.state) else {
        return ApiError(
            StatusCode::BAD_REQUEST,
            "requete_invalide",
            "code ou état manquant".into(),
        )
        .into_response();
    };
    let Some(pending) = st.sessions.take_login(&state) else {
        return ApiError(
            StatusCode::BAD_REQUEST,
            "etat_inconnu",
            "connexion expirée ou déjà utilisée : recommencez".into(),
        )
        .into_response();
    };
    match client.complete(&code, &pending).await {
        Ok(identity) => {
            let role = st.policy.role_for(&identity);
            tracing::info!(sujet = %identity.subject, role = ?role, "connexion");
            let id = st.sessions.create(Session { identity, role });
            let mut h = HeaderMap::new();
            h.insert(
                header::SET_COOKIE,
                session_cookie(&id, 8 * 3600, st.secure_cookies),
            );
            (h, Redirect::to("/")).into_response()
        }
        Err(e) => {
            tracing::warn!(error = %e, "connexion OIDC refusée");
            ApiError(
                StatusCode::UNAUTHORIZED,
                "jeton_invalide",
                "connexion refusée".into(),
            )
            .into_response()
        }
    }
}

pub(crate) fn require_header(h: &HeaderMap) -> Result<(), ApiError> {
    // En-tête personnalisé : un formulaire d'un autre site ne peut pas l'envoyer (protection CSRF en plus de SameSite=Lax).
    match h.get("x-requested-with").and_then(|v| v.to_str().ok()) {
        Some("deployer") => Ok(()),
        _ => Err(ApiError(
            StatusCode::BAD_REQUEST,
            "en_tete_manquant",
            "en-tête X-Requested-With: deployer requis".into(),
        )),
    }
}

async fn logout(State(st): State<Shared>, headers: HeaderMap) -> Result<Response, ApiError> {
    require_header(&headers)?;
    if let Some(id) = cookie_value(
        headers.get(header::COOKIE).and_then(|v| v.to_str().ok()),
        COOKIE,
    ) {
        st.sessions.destroy(&id);
    }
    let mut h = HeaderMap::new();
    h.insert(header::SET_COOKIE, session_cookie("", 0, st.secure_cookies));
    Ok((h, Json(json!({"ok": true}))).into_response())
}

async fn me(State(st): State<Shared>, parts: Parts) -> Response {
    let id = cookie_value(
        parts
            .headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok()),
        COOKIE,
    );
    match id.and_then(|i| st.sessions.get(&i)) {
        Some(s) => Json(json!({"identity": s.identity, "role": s.role})).into_response(),
        None => ApiError(
            StatusCode::UNAUTHORIZED,
            "non_authentifie",
            "connexion requise".into(),
        )
        .into_response(),
    }
}

async fn pipelines(State(st): State<Shared>, _a: Authed) -> Json<serde_json::Value> {
    Json(json!(st.runs.pipelines()))
}

async fn diagram(
    State(st): State<Shared>,
    _a: Authed,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!(st.queries.diagram().await?)))
}

/// État Coolify des stacks du diagramme ; Coolify injoignable n'est pas une erreur (voir `unreachable`).
async fn diagram_status(
    State(st): State<Shared>,
    _a: Authed,
) -> Result<Json<serde_json::Value>, ApiError> {
    Ok(Json(json!(st.diagram_status.status().await?)))
}

/// Synchronisations Traefik : verrou et dernières opérations (rapports par cible, sans secret).
async fn traefik_view(State(st): State<Shared>, _a: Authed) -> Json<serde_json::Value> {
    let mut v = match (&st.operations.traefik, &st.operations.reader) {
        (Some(m), _) => json!({
            "actif": true,
            "cibles": m.config().targets.keys().collect::<Vec<_>>(),
            "verrou": m.lock_state(),
            "operations": m.list(),
        }),
        (None, Some(r)) => shared_traefik_view(r.as_ref()),
        (None, None) => json!({"actif": false, "operations": []}),
    };
    // Toujours présents : l'état de la configuration et ce que le dépôt déclare (lecture seule, sans secret).
    let env = |k: &str| std::env::var(k).ok();
    v["configuration"] = crate::traefik_repo::configuration(&env);
    if let Some(root) = &st.operations.repo_root {
        v["depot"] = crate::traefik_repo::depot(root);
    }
    // Comparaison dépôt ↔ déployé : d'après les opérations reçues (noms de fichiers) ; le contenu déployé n'est pas lisible ici.
    v["deploye"] = crate::traefik_repo::deployed(&v["operations"]);
    v["simulation"] = serde_json::json!({
        "disponible": false,
        "raison": "le lot de fichiers est construit par le workflow GitHub et comparé par le proxy à la réception : l'interface ne reçoit ni plan ni simulation avant la synchronisation",
    });
    Json(v)
}

/// Opérations lues dans la base partagée (écrites par le proxy) ; une opération « en_cours » sans signe de vie est présentée interrompue.
fn shared_operations(
    r: &dyn deployer_application::operations::OperationStore,
    kind: &str,
) -> Vec<serde_json::Value> {
    r.load_view(kind, 200)
        .iter()
        .filter_map(|j| serde_json::from_str(j).ok())
        .collect()
}

fn shared_traefik_view(
    r: &dyn deployer_application::operations::OperationStore,
) -> serde_json::Value {
    let ops = shared_operations(r, deployer_application::operations::KIND_TRAEFIK);
    let mut targets = std::collections::BTreeSet::new();
    for o in &ops {
        if let Some(c) = o.get("cibles").and_then(|c| c.as_object()) {
            targets.extend(c.keys().cloned());
        }
    }
    let running = ops
        .iter()
        .find(|o| o.get("etat").and_then(|e| e.as_str()) == Some("en_cours"));
    let lock = match running {
        Some(o) => json!({
            "verrou": true,
            "id": o.get("id"),
            "type": o.get("type"),
            "bail": null,
        }),
        None => json!({"verrou": false}),
    };
    json!({
        "actif": true,
        "source": "base",
        "cibles": targets,
        "verrou": lock,
        "operations": ops,
    })
}

/// Synchronisations de crons : dernières opérations, sans URL de ping (réservées au dépôt appelant).
async fn crons_view(State(st): State<Shared>, _a: Authed) -> Json<serde_json::Value> {
    Json(match (&st.operations.crons, &st.operations.reader) {
        (Some(m), _) => json!({"actif": true, "operations": m.list()}),
        (None, Some(r)) => json!({
            "actif": true,
            "source": "base",
            "operations": shared_operations(r.as_ref(), deployer_application::operations::KIND_CRONS),
        }),
        (None, None) => json!({"actif": false, "operations": []}),
    })
}

/// Applications déployables (ressources de `ressources.yaml`) : valeur courante lue dans Coolify, lien Coolify, dépôts, dernier
/// déploiement lancé depuis l'interface. Le changement de version est la tâche `deploiement-application` (`POST /api/tasks`).
async fn applications_view(State(st): State<Shared>, Authed(s): Authed) -> Json<serde_json::Value> {
    use deployer_application::deploy::DEPLOY_APPLICATION;
    let Some(svc) = &st.operations.deployments else {
        return Json(json!({"actif": false, "peut_deployer": false, "applications": []}));
    };
    let apps = svc.applications().await;
    let runs = st.runs.list(200).await.unwrap_or_default();
    let applications: Vec<serde_json::Value> = apps
        .into_iter()
        .map(|a| {
            let last = runs.iter().find(|r| {
                r.pipeline == DEPLOY_APPLICATION
                    && r.params.get("ressource").and_then(|v| v.as_str()) == Some(a.alias.as_str())
            });
            let coolify_url = st
                .operations
                .links
                .as_ref()
                .and_then(|l| l.coolify.iter().find(|(t, _)| *t == a.coolify))
                .map(|(_, u)| u.clone());
            let depots: Vec<_> = a
                .depots
                .iter()
                .map(|d| json!({"nom": d, "url": format!("https://github.com/{d}")}))
                .collect();
            let mut v = json!(a);
            v["depots"] = json!(depots);
            v["coolify_url"] = json!(coolify_url);
            v["dernier"] = json!(last.map(|r| json!({
                "id": r.id, "statut": r.status, "valeur": r.params.get("valeur"),
                "acteur": r.trigger.actor, "debut": r.started_at, "fin": r.finished_at,
                "resume": r.report.as_ref().map(|x| x.summary.clone()),
            })));
            v
        })
        .collect();
    Json(json!({
        "actif": true,
        "peut_deployer": s.role.is_some_and(|r| r.allows(Action::LaunchPipeline)),
        "applications": applications,
    }))
}

fn backups_off() -> ApiError {
    ApiError(
        StatusCode::NOT_FOUND,
        "sauvegardes_inactives",
        "le volet sauvegardes n'est pas configuré (jobs.yaml du dépôt cloud-infra introuvable)"
            .into(),
    )
}

/// État des sauvegardes (jobs de `jobs.yaml`, état Databasus/Zerobyte, checks Healthchecks, orphelins) ; un outil injoignable donne
/// une entrée `indisponible` et des états inconnus, jamais une erreur.
async fn backups_view(
    State(st): State<Shared>,
    _a: Authed,
) -> Result<Json<serde_json::Value>, ApiError> {
    let b = st.operations.backups.as_ref().ok_or_else(backups_off)?;
    Ok(Json(json!(b.view().await)))
}

#[derive(Deserialize, Default)]
struct SyncBody {
    /// Absent = simulation.
    dry_run: Option<bool>,
    /// Alias de `dry_run: false` quand il est vrai.
    appliquer: Option<bool>,
    #[serde(default)]
    supprimer_orphelins: bool,
}

/// Lance une synchronisation (rôle opérateur) : simulation sauf `dry_run: false` (ou `appliquer: true`), une seule à la fois (409).
/// Elle s'exécute comme un run de la pipeline `sauvegardes-sync` : traces et rapport dans l'historique de l'interface.
async fn backups_sync(
    State(st): State<Shared>,
    Authed(s): Authed,
    headers: HeaderMap,
    body: axum::body::Bytes,
) -> Result<Response, ApiError> {
    require_header(&headers)?;
    if !s.role.is_some_and(|r| r.allows(Action::LaunchPipeline)) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "role_insuffisant",
            "le rôle opérateur est requis pour synchroniser les sauvegardes".into(),
        ));
    }
    let b = st.operations.backups.as_ref().ok_or_else(backups_off)?;
    let actor = if s.identity.name.is_empty() {
        s.identity.subject.clone()
    } else {
        s.identity.name.clone()
    };
    // Corps facultatif : vide ou `{}` = simulation ; un JSON invalide ou contradictoire est refusé.
    let req = if body.is_empty() {
        SyncBody::default()
    } else {
        serde_json::from_slice::<SyncBody>(&body).map_err(|e| {
            ApiError(
                StatusCode::BAD_REQUEST,
                "demande_invalide",
                format!("corps JSON invalide : {e}"),
            )
        })?
    };
    let apply = match (req.dry_run, req.appliquer) {
        (Some(d), Some(a)) if d == a => {
            return Err(ApiError(
                StatusCode::BAD_REQUEST,
                "demande_invalide",
                "dry_run et appliquer se contredisent".into(),
            ))
        }
        (Some(d), _) => !d,
        (None, a) => a.unwrap_or(false),
    };
    tracing::info!(acteur = %actor, appliquer = apply, orphelins = req.supprimer_orphelins, "synchronisation des sauvegardes demandée depuis l'interface");
    let params = deployer_application::backups::overview::SyncParams {
        apply,
        delete_orphans: req.supprimer_orphelins,
    };
    match b.launch(&st.runs, &actor, params).await {
        Ok(op) => Ok((StatusCode::ACCEPTED, Json(op)).into_response()),
        Err(deployer_application::backups::LaunchError::Busy(m)) => Err(ApiError(
            StatusCode::CONFLICT,
            "synchronisation_en_cours",
            m,
        )),
        Err(deployer_application::backups::LaunchError::BadRequest(m)) => {
            Err(ApiError(StatusCode::BAD_REQUEST, "demande_invalide", m))
        }
    }
}

async fn backups_sync_get(
    State(st): State<Shared>,
    _a: Authed,
    Path(id): Path<String>,
) -> Result<Json<deployer_application::backups::overview::SyncOpView>, ApiError> {
    let b = st.operations.backups.as_ref().ok_or_else(backups_off)?;
    b.sync_op(&id).map(Json).ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "introuvable",
        "opération inconnue".into(),
    ))
}
