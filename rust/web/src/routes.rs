use crate::auth::{cookie_value, AuthMode, Session, Sessions, StepUpAction, COOKIE};
use crate::status::StatusService;
use axum::extract::{FromRequestParts, Path, Query, State};
use axum::http::{header, request::Parts, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_application::{AppError, QueryService, RunService};
use deployer_domain::access::Permission;
use deployer_domain::Policy;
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
    ("GET", "/api/me/droits"),
    ("POST", "/api/step-up-test"),
    ("POST", "/api/step-up-test/result"),
    ("POST", "/api/step-up"),
    ("GET", "/api/step-up/{id}"),
    ("GET", "/api/pipelines"),
    ("POST", "/api/tasks"),
    ("GET", "/api/tasks"),
    ("GET", "/api/tasks/{id}"),
    ("GET", "/api/tasks/{id}/result"),
    ("GET", "/api/diagram"),
    ("GET", "/api/diagram/status"),
    ("GET", "/api/diagnostic/logos"),
    ("GET", "/api/diagnostic/logos/apercu"),
    ("POST", "/api/diagnostic/logos/rafraichir"),
    ("GET", "/api/docker-images"),
    ("GET", "/api/docker-images/entree"),
    ("GET", "/api/traefik"),
    ("GET", "/api/docker-images/assistant"),
    ("POST", "/api/docker-images/assistant/apercu"),
    ("POST", "/api/docker-images/assistant/publier"),
    ("GET", "/api/confirmations"),
    ("PUT", "/api/confirmations/decision"),
    ("GET", "/api/confirmations/suivi"),
    ("GET", "/api/conformite/coolify"),
    ("GET", "/api/conformite/coolify/suivi"),
    ("GET", "/api/conformite/coolify/local"),
    ("GET", "/api/conformite/coolify/etape"),
    ("GET", "/api/conformite/coolify/ressources"),
    ("GET", "/api/conformite/coolify/apercu"),
    ("PUT", "/api/conformite/coolify/brouillon"),
    ("GET", "/api/keycloak"),
    ("GET", "/api/keycloak/inventaire"),
    ("GET", "/api/keycloak/audit"),
    ("GET", "/api/keycloak/brouillon"),
    ("GET", "/api/keycloak/derive"),
    ("GET", "/api/keycloak/plan"),
    ("GET", "/api/keycloak/variables"),
    ("GET", "/api/keycloak/liens"),
    ("GET", "/api/keycloak/clients/{realm}/{client_id}"),
    ("GET", "/api/clusters"),
    ("GET", "/api/clusters/audit"),
    ("GET", "/api/clusters/{nom}"),
    ("GET", "/api/depot"),
    ("GET", "/api/acces/groupes"),
    ("GET", "/api/acces/apercu"),
    ("GET", "/api/acces/non-resolus"),
    ("POST", "/api/acces/groupes"),
    ("PATCH", "/api/acces/groupes/{id}"),
    ("DELETE", "/api/acces/groupes/{id}"),
    ("GET", "/api/icones"),
    ("GET", "/api/icones/noms"),
    ("GET", "/api/icones/{chemin}"),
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
    /// Service de déploiement (`ressources.yaml` du dépôt lu) : page Applications ; absent si le fichier manque ou est invalide.
    pub deployments: Option<Arc<deployer_application::deploy::DeploymentService>>,
    /// Clients Keycloak (inventaire, liens) : lecture seule ; absent si la fonctionnalité n'est pas montée. Jamais sur l'écoute GitHub.
    pub keycloak: Option<Arc<crate::keycloak_api::KeycloakWeb>>,
    /// Redémarrage de clusters : état, admission des pipelines `cluster-*`. Jamais sur l'écoute GitHub.
    pub clusters: Option<Arc<crate::cluster_api::ClusterWeb>>,
    /// Inventaire des images Docker (cache, versions, analyses de vulnérabilités).
    pub images: Option<Arc<deployer_application::images::ImagesService>>,
    /// Publication des logos des clients Keycloak vers S3 (page Diagnostic) ; toujours montée, désactivée sans configuration S3.
    pub logos: Option<Arc<deployer_application::logos::LogosService>>,
    /// Gestion des accès (groupes périmétrés, membres) : absente hors modèle `perimetres` ou sans compte de service.
    pub access_admin: Option<Arc<deployer_application::access_admin::AccessAdmin>>,
}

impl OperationViews {
    /// Remplace les vues par celles du proxy de déploiement en conservant tout ce qui est construit localement au démarrage
    /// (sauvegardes, lecteur, liens, dépôt, gestion des accès) : sans cela, `access_admin` était perdu dès que le proxy était monté.
    pub fn adopt_gateway_views(&mut self, views: OperationViews) {
        let (backups, reader, links, repo_root, access_admin, logos) = (
            self.backups.take(),
            self.reader.take(),
            self.links.take(),
            self.repo_root.take(),
            self.access_admin.take(),
            self.logos.take(),
        );
        *self = views;
        self.backups = backups;
        self.reader = reader;
        self.links = links;
        self.repo_root = repo_root;
        self.access_admin = access_admin;
        self.logos = logos;
    }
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

fn session_cookie(value: &str, max_age: u32, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{COOKIE}={value}; Path=/; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}"
    ))
    .unwrap()
}

/// Cookie court qui garde la page demandée pendant l'aller-retour chez le fournisseur d'identité.
const NEXT_COOKIE: &str = "deployer_next";
const NEXT_MAX_LEN: usize = 512;

/// Chemin de retour accepté : relatif au site, jamais une page `/auth/*` (pas de boucle), jamais vers un autre site.
pub fn safe_next(raw: &str) -> Option<String> {
    let ok = raw.starts_with('/')
        && !raw.starts_with("//")
        && raw.len() <= NEXT_MAX_LEN
        && !raw.contains('\\')
        && !raw.contains("://")
        && !raw.chars().any(|c| c.is_control() || c.is_whitespace())
        && raw != "/auth"
        && !raw.starts_with("/auth/")
        && !raw.starts_with("/auth?");
    ok.then(|| raw.to_string())
}

/// Le chemin est stocké en hexadécimal : le cookie ne contient alors que `[0-9a-f]`.
fn next_cookie(next: Option<&str>, secure: bool) -> HeaderValue {
    let (value, max_age) = match next {
        Some(n) => (
            n.bytes().map(|b| format!("{b:02x}")).collect::<String>(),
            600,
        ),
        None => (String::new(), 0),
    };
    let secure = if secure { "; Secure" } else { "" };
    HeaderValue::from_str(&format!(
        "{NEXT_COOKIE}={value}; Path=/auth; HttpOnly; SameSite=Lax; Max-Age={max_age}{secure}"
    ))
    .unwrap()
}

fn read_next(headers: &HeaderMap) -> Option<String> {
    let hex = cookie_value(
        headers.get(header::COOKIE).and_then(|v| v.to_str().ok()),
        NEXT_COOKIE,
    )?;
    if hex.len() % 2 != 0 || hex.len() > NEXT_MAX_LEN * 2 {
        return None;
    }
    let bytes: Option<Vec<u8>> = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(hex.get(i..i + 2)?, 16).ok())
        .collect();
    safe_next(&String::from_utf8(bytes?).ok()?)
}

/// Échec de connexion : retour à l'interface avec un code lisible (jamais de JSON dans la barre d'adresse).
fn auth_failure(code: &str, secure: bool) -> Response {
    let mut h = HeaderMap::new();
    h.insert(header::SET_COOKIE, next_cookie(None, secure));
    (h, Redirect::to(&format!("/?auth_error={code}"))).into_response()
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
        .route("/api/me/droits", get(me_droits))
        .route("/api/step-up-test", post(start_step_up_test))
        .route("/api/step-up-test/result", post(step_up_test_result))
        .route("/api/step-up", post(start_step_up))
        .route("/api/step-up/{id}", get(read_step_up))
        .route("/api/pipelines", get(pipelines))
        .route("/api/icones", get(icones_liste))
        .route("/api/icones/noms", get(icones_noms))
        .route("/api/icones/{*chemin}", get(icone_stack))
        .route("/api/diagram", get(diagram))
        .route("/api/diagram/status", get(diagram_status))
        .route("/api/traefik", get(traefik_view))
        .merge(crate::tasks_api::routes())
        .merge(crate::confirmations_api::routes())
        .merge(crate::depot_api::routes())
        .merge(crate::images_api::routes())
        .merge(crate::logos_api::routes())
        .merge(crate::keycloak_api::routes())
        .merge(crate::cluster_api::routes())
        .merge(crate::access_api::routes())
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

#[derive(Deserialize)]
struct LoginQuery {
    next: Option<String>,
    /// `1` : force une nouvelle saisie des identifiants (ré-authentification avant une action sensible).
    reauth: Option<String>,
}

async fn login(State(st): State<Shared>, Query(q): Query<LoginQuery>) -> Response {
    let next = q.next.as_deref().and_then(safe_next);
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
            if st.sessions.model() == crate::auth::AccessModel::Perimetres {
                st.sessions.set_access(
                    &id,
                    crate::access::dev_access(&identity.subject, chrono::Utc::now()),
                );
            }
            let mut h = HeaderMap::new();
            h.insert(header::SET_COOKIE, session_cookie(&id, 8 * 3600, false));
            (h, Redirect::to(next.as_deref().unwrap_or("/"))).into_response()
        }
        AuthMode::Oidc(c) => match if q.reauth.as_deref() == Some("1") {
            c.begin_reauth().await
        } else {
            c.begin().await
        } {
            Ok((url, pending)) => {
                st.sessions.remember_login(pending);
                let mut h = HeaderMap::new();
                h.insert(
                    header::SET_COOKIE,
                    next_cookie(next.as_deref(), st.secure_cookies),
                );
                (h, Redirect::to(&url)).into_response()
            }
            Err(e) => {
                tracing::error!(error = %e, "début de connexion OIDC impossible");
                auth_failure("oidc_indisponible", st.secure_cookies)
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

async fn callback(
    State(st): State<Shared>,
    headers: HeaderMap,
    Query(q): Query<CallbackQuery>,
) -> Response {
    let AuthMode::Oidc(client) = &st.auth else {
        return Redirect::to("/").into_response();
    };
    if let (Some(state), Some(session_id)) = (
        q.state.as_deref(),
        cookie_value(
            headers.get(header::COOKIE).and_then(|v| v.to_str().ok()),
            COOKIE,
        ),
    ) {
        if let Some((id, pending)) = st.sessions.take_step_up_login(&session_id, state) {
            let identity = if let (None, Some(code), Some(config)) =
                (&q.error, q.code.as_deref(), st.sessions.diagnostic_config())
            {
                match client.complete_step_up(code, &pending, &config.acr).await {
                    Ok(identity) => Some(identity),
                    Err(e) => {
                        tracing::warn!(error = %e, "validation step-up refusée");
                        None
                    }
                }
            } else {
                None
            };
            let ok = identity.as_ref().is_some_and(|identity| {
                st.sessions.get(&session_id).is_some_and(|session| {
                    let old: std::collections::BTreeSet<_> =
                        session.identity.groups.iter().collect();
                    let new: std::collections::BTreeSet<_> = identity.groups.iter().collect();
                    old == new
                        && st
                            .sessions
                            .finish_step_up(&session_id, &id, &identity.subject)
                })
            });
            if !ok {
                st.sessions.reject_step_up(&session_id, &id);
            }
            let target = if ok {
                format!("/step-up?intention={id}")
            } else {
                format!("/step-up?erreur=refuse&intention={id}")
            };
            let mut response = Redirect::to(&target).into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response.headers_mut().insert(
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            );
            return response;
        }
        if let Some((id, pending)) = st.sessions.take_diagnostic_login(&session_id, state) {
            let subject = if q.error.is_none() {
                if let Some(code) = q.code.as_deref() {
                    let Some(config) = st.sessions.diagnostic_config() else {
                        return auth_failure("requete_invalide", st.secure_cookies);
                    };
                    match client.complete_step_up(code, &pending, &config.acr).await {
                        Ok(identity) => Some(identity.subject),
                        Err(e) => {
                            tracing::warn!(error = %e, "diagnostic step-up refusé");
                            None
                        }
                    }
                } else {
                    None
                }
            } else {
                tracing::info!("diagnostic step-up annulé ou refusé par le fournisseur");
                None
            };
            if !st
                .sessions
                .finish_diagnostic(&session_id, &id, subject.as_deref())
            {
                return auth_failure("etat_inconnu", st.secure_cookies);
            }
            let mut response =
                Redirect::to(&format!("/diagnostic?step_up_test={id}")).into_response();
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
            response.headers_mut().insert(
                header::REFERRER_POLICY,
                HeaderValue::from_static("no-referrer"),
            );
            return response;
        }
    }
    if let Some(e) = q.error {
        tracing::warn!(error = %e, "connexion refusée par le fournisseur");
        return auth_failure("connexion_refusee", st.secure_cookies);
    }
    let (Some(code), Some(state)) = (q.code, q.state) else {
        return auth_failure("requete_invalide", st.secure_cookies);
    };
    let Some(pending) = st.sessions.take_login(&state) else {
        return auth_failure("etat_inconnu", st.secure_cookies);
    };
    match client.complete_access(&code, &pending).await {
        Ok((identity, token_access)) => {
            let role = st.policy.role_for(&identity);
            tracing::info!(sujet = %identity.subject, role = ?role, "connexion");
            let id = st.sessions.create(Session { identity, role });
            if st.sessions.model() == crate::auth::AccessModel::Perimetres {
                let access = crate::access::access_from_token(&token_access);
                for issue in &access.issues {
                    tracing::warn!(sujet = %token_access.subject, "droits : {issue}");
                }
                st.sessions.set_access(&id, access);
            }
            let mut h = HeaderMap::new();
            h.insert(
                header::SET_COOKIE,
                session_cookie(&id, 8 * 3600, st.secure_cookies),
            );
            h.append(header::SET_COOKIE, next_cookie(None, st.secure_cookies));
            let to = read_next(&headers).unwrap_or_else(|| "/".into());
            (h, Redirect::to(&to)).into_response()
        }
        Err(e) => {
            tracing::warn!(error = %e, "connexion OIDC refusée");
            auth_failure("jeton_invalide", st.secure_cookies)
        }
    }
}

fn authenticated_session_id(st: &Shared, headers: &HeaderMap) -> Result<String, ApiError> {
    cookie_value(
        headers.get(header::COOKIE).and_then(|v| v.to_str().ok()),
        COOKIE,
    )
    .filter(|id| st.sessions.get(id).is_some())
    .ok_or(ApiError(
        StatusCode::UNAUTHORIZED,
        "non_authentifie",
        "connexion requise".into(),
    ))
}

/// Droit de préparer l'action d'une intention step-up : en modèle périmétré, classement de la tâche et droit sur chaque stack touchée (redémarrage de cluster : `clusters.operate` sur ses stacks, plus ses gardes propres) ; sinon contrôles historiques.
pub(crate) async fn authorize_intention(
    st: &Shared,
    a: &crate::access::Access,
    headers: &HeaderMap,
    req: &crate::tasks_api::TaskBody,
) -> Result<(), ApiError> {
    if a.model() != crate::auth::AccessModel::Perimetres {
        crate::tasks_api::authorize_task(st, &a.session, headers, req).await?;
        return Ok(());
    }
    if let Some(need) = deployer_domain::cluster::exigence(&req.pipeline) {
        crate::cluster_api::admettre_perimetres(st, a, headers, &req.pipeline, &req.params, need)
            .await?;
        return Ok(());
    }
    crate::access::admit_pipeline(st, a, &req.pipeline, &req.params).await?;
    crate::keycloak_api::exiger_reauth(st, headers, &req.pipeline)
}

async fn start_step_up(
    State(st): State<Shared>,
    a: crate::access::Access,
    headers: HeaderMap,
    Json(req): Json<crate::tasks_api::TaskBody>,
) -> Result<Response, ApiError> {
    require_header(&headers)?;
    let s = a.session.clone();
    let session_id = authenticated_session_id(&st, &headers)?;
    let config = st.sessions.diagnostic_config().ok_or(ApiError(
        StatusCode::SERVICE_UNAVAILABLE,
        "step_up_indisponible",
        "Step-up non configuré.".into(),
    ))?;
    let AuthMode::Oidc(client) = &st.auth else {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "oidc_requis",
            "La validation exige Keycloak OIDC.".into(),
        ));
    };
    let params = match st
        .runs
        .preparer_intention_step_up(&req.pipeline, &req.params)
    {
        Ok(params) => params,
        Err(e) => return Ok(crate::tasks_api::task_error(e)),
    };
    let req = crate::tasks_api::TaskBody {
        pipeline: req.pipeline,
        params,
        step_up: None,
    };
    authorize_intention(&st, &a, &headers, &req).await?;
    let snapshot = crate::tasks_api::snapshot_action(&st, &req.pipeline, &req.params).await?;
    authorize_intention(&st, &a, &headers, &req).await?;
    crate::tasks_api::authorize_snapshot(&st, &a, &s, &req.pipeline, &snapshot).await?;
    let (url, pending) = client.begin_step_up(&config.acr).await.map_err(|e| {
        tracing::warn!(error = %e, "préparation step-up impossible");
        ApiError(
            StatusCode::BAD_GATEWAY,
            "step_up_indisponible",
            "Impossible de préparer la validation Keycloak ; consultez les journaux.".into(),
        )
    })?;
    let action = StepUpAction {
        pipeline: req.pipeline,
        params: req.params,
        snapshot,
    };
    let id = st
        .sessions
        .begin_step_up(&session_id, action.clone(), pending, config.ttl)
        .ok_or(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "step_up_limite",
            "Session expirée ou trop de validations en attente.".into(),
        ))?;
    tracing::info!(pipeline = %action.pipeline, sujet = %s.identity.subject, "intention step-up préparée");
    let mut response = Json(json!({"id": id, "url": url, "pipeline": action.pipeline, "params": action.params, "snapshot": action.snapshot})).into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn read_step_up(
    State(st): State<Shared>,
    _a: crate::access::Access,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Response, ApiError> {
    let session_id = authenticated_session_id(&st, &headers)?;
    let action = st
        .sessions
        .step_up_action(&session_id, &id)
        .ok_or(ApiError(
            StatusCode::NOT_FOUND,
            "step_up_invalide",
            "Validation expirée, déjà utilisée ou inconnue ; recommencez.".into(),
        ))?;
    let mut response = Json(
        json!({"pipeline": action.pipeline, "params": action.params, "snapshot": action.snapshot}),
    )
    .into_response();
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    Ok(response)
}

async fn start_step_up_test(
    State(st): State<Shared>,
    a: crate::access::Access,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_header(&headers)?;
    // Diagnostic : global, réservé à l'administration des pipelines en modèle périmétré.
    if a.model() == crate::auth::AccessModel::Perimetres {
        a.require_global(Permission::AdminPipelines, deployer_domain::Action::View)?;
    }
    let session_id = authenticated_session_id(&st, &headers)?;
    let config = st.sessions.diagnostic_config().ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "diagnostic_inactif",
        "diagnostic step-up désactivé".into(),
    ))?;
    let AuthMode::Oidc(client) = &st.auth else {
        return Err(ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "oidc_requis",
            "le diagnostic exige Keycloak OIDC".into(),
        ));
    };
    let (url, pending) = client.begin_step_up(&config.acr).await.map_err(|e| {
        tracing::warn!(error = %e, "démarrage du diagnostic step-up impossible");
        ApiError(
            StatusCode::BAD_GATEWAY,
            "step_up_indisponible",
            "Impossible de préparer la demande Keycloak ; consultez les journaux du deployer."
                .into(),
        )
    })?;
    st.sessions
        .begin_diagnostic(&session_id, pending)
        .ok_or(ApiError(
            StatusCode::TOO_MANY_REQUESTS,
            "diagnostic_limite",
            "Session expirée ou trop de diagnostics en attente ; réessayez plus tard.".into(),
        ))?;
    Ok(Json(json!({"url": url})))
}

#[derive(Deserialize)]
struct DiagnosticResultBody {
    id: String,
}

async fn step_up_test_result(
    State(st): State<Shared>,
    a: crate::access::Access,
    headers: HeaderMap,
    Json(body): Json<DiagnosticResultBody>,
) -> Result<Json<serde_json::Value>, ApiError> {
    require_header(&headers)?;
    if a.model() == crate::auth::AccessModel::Perimetres {
        a.require_global(Permission::AdminPipelines, deployer_domain::Action::View)?;
    }
    let session_id = authenticated_session_id(&st, &headers)?;
    let result = st
        .sessions
        .take_diagnostic_result(&session_id, &body.id)
        .ok_or(ApiError(
            StatusCode::NOT_FOUND,
            "diagnostic_inconnu",
            "Diagnostic expiré, inconnu ou déjà consulté.".into(),
        ))?;
    Ok(Json(json!({"valide": result})))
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

async fn me(State(st): State<Shared>, mut parts: Parts) -> Response {
    // Droits par périmètre : issus du jeton (renouvelé si échu) ici aussi ; Keycloak indisponible donne l'erreur explicite, pas une liste vide.
    let mut effective = None;
    let acces = if st.sessions.model() == crate::auth::AccessModel::Perimetres {
        match <crate::access::Access as FromRequestParts<Shared>>::from_request_parts(
            &mut parts, &st,
        )
        .await
        {
            Ok(a) => {
                effective = Some(a.effective_permissions());
                Some(a.summary())
            }
            Err(e) => return e.into_response(),
        }
    } else {
        None
    };
    let id = cookie_value(
        parts
            .headers
            .get(header::COOKIE)
            .and_then(|v| v.to_str().ok()),
        COOKIE,
    );
    match id.and_then(|i| st.sessions.get(&i)) {
        Some(s) => {
            let role = match s.role {
                Some(deployer_domain::Role::Operator) => Some("operator"),
                Some(deployer_domain::Role::Viewer) => Some("viewer"),
                None => None,
            };
            let perimetres = effective.is_some();
            let perms = effective
                .unwrap_or_else(|| deployer_domain::access::navigation::legacy_permissions(role));
            // Modèle périmétré : la session n'a pas de rôle historique ; l'interface (boutons d'action, pastille) en lit un dérivé des droits
            // effectifs : `operator` dès qu'une action est permise quelque part, `viewer` pour une consultation seule. Aide visuelle : le
            // serveur décide de chaque requête.
            let role_json = if perimetres {
                deployer_domain::access::navigation::derived_role(&perms)
                    .map(|r| json!(r))
                    .unwrap_or(serde_json::Value::Null)
            } else {
                json!(s.role)
            };
            let menu: serde_json::Map<String, serde_json::Value> =
                deployer_domain::access::navigation::menu(&perms)
                    .into_iter()
                    .map(|(id, agir)| (id.to_string(), json!({"agir": agir})))
                    .collect();
            // Pastille de profil : niveau réel (modèle périmétré seulement ; l'historique garde `role`).
            let niveau = if perimetres {
                let (n, max, libelle) = deployer_domain::access::navigation::display_level(&perms);
                json!({"niveau": n, "niveau_max": max, "libelle": libelle, "nb_droits": perms.len()})
            } else {
                serde_json::Value::Null
            };
            Json(json!({"identity": s.identity, "role": role_json, "affichage": niveau, "acces": acces, "menu": menu, "step_up_test": st.sessions.diagnostic_config().is_some() && matches!(st.auth, AuthMode::Oidc(_))})).into_response()
        }
        None => ApiError(
            StatusCode::UNAUTHORIZED,
            "non_authentifie",
            "connexion requise".into(),
        )
        .into_response(),
    }
}

/// Diagnostic des droits de la personne connectée (session valide suffisante) : jamais de jeton ni d'information sur un autre utilisateur.
async fn me_droits(
    State(st): State<Shared>,
    a: crate::access::Access,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, ApiError> {
    let sid = cookie_value(
        headers.get(header::COOKIE).and_then(|v| v.to_str().ok()),
        COOKIE,
    );
    let stored = sid.as_deref().and_then(|i| st.sessions.access_of(i));
    let age = sid.as_deref().and_then(|i| st.sessions.age(i));
    let mut v = a.diagnostic(&st, stored.as_ref(), age).await?;
    v["identite"] = json!({"nom": a.session.identity.name});
    Ok(Json(v))
}

async fn pipelines(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::AdminPipelines, deployer_domain::Action::View)?;
    Ok(Json(json!(st.runs.pipelines())))
}

/// Stacks qui ont une icône personnalisée (`icon.<extension>` dans leur dossier du dépôt) : chemin de la stack → extension.
async fn icones_liste(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_feature(Permission::DiagramRead, deployer_domain::Action::View)?;
    let visibles = crate::access::visible_paths(&st, &a, Permission::DiagramRead).await?;
    let mut icones = match &st.operations.repo_root {
        Some(root) => {
            let root = root.clone();
            tokio::task::spawn_blocking(move || crate::icones::lister(&root))
                .await
                .unwrap_or_default()
        }
        None => Default::default(),
    };
    if let Some(v) = &visibles {
        icones.retain(|chemin, _| v.contains(chemin));
    }
    Ok(Json(json!({ "icones": icones })))
}

/// Adresses CDN (selfh.st) à essayer, dans l'ordre, pour des noms (`?n=` répété : stack, service, dossiers parents…) : la règle de
/// résolution des noms est celle du domaine, partagée avec la synchro Keycloak.
async fn icones_noms(
    a: crate::access::Access,
    axum::extract::RawQuery(q): axum::extract::RawQuery,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_feature(Permission::DiagramRead, deployer_domain::Action::View)?;
    let noms: Vec<String> = url::form_urlencoded::parse(q.unwrap_or_default().as_bytes())
        .filter(|(k, _)| k == "n")
        .map(|(_, v)| v.into_owned())
        .take(32)
        .collect();
    Ok(Json(
        json!({ "urls": deployer_domain::keycloak::urls_icones_selfhst(&noms) }),
    ))
}

/// Image d'une stack ou sous-stack, lue dans le dépôt.
async fn icone_stack(
    State(st): State<Shared>,
    a: crate::access::Access,
    Path(chemin): Path<String>,
) -> Result<Response, ApiError> {
    a.require_feature(Permission::DiagramRead, deployer_domain::Action::View)?;
    if let Some(v) = crate::access::visible_paths(&st, &a, Permission::DiagramRead).await? {
        if !v.contains(chemin.trim_matches('/')) {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "introuvable",
                "aucune icône pour cette stack".into(),
            ));
        }
    }
    let absente = || {
        ApiError(
            StatusCode::NOT_FOUND,
            "introuvable",
            "aucune icône pour cette stack".into(),
        )
    };
    let root = st.operations.repo_root.clone().ok_or_else(absente)?;
    let (ct, corps) = tokio::task::spawn_blocking(move || crate::icones::lire(&root, &chemin))
        .await
        .ok()
        .flatten()
        .ok_or_else(absente)?;
    Ok((
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "private, no-cache"),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            // Un SVG ouvert directement ne doit rien exécuter.
            (
                header::CONTENT_SECURITY_POLICY,
                "default-src 'none'; style-src 'unsafe-inline'; sandbox",
            ),
        ],
        corps,
    )
        .into_response())
}

async fn diagram(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_feature(Permission::DiagramRead, deployer_domain::Action::View)?;
    let view = st.queries.diagram().await?;
    let Some(visible) = a.visible(Permission::DiagramRead) else {
        return Ok(Json(json!(view)));
    };
    // Filtré avant tout envoi : liens aux deux extrémités visibles, constats sans objet masqué, non résolus exclus.
    let f = deployer_domain::access::diagram::filter_diagram(
        &view.diagram,
        &view.catalog,
        &view.findings,
        &visible,
    );
    for u in &f.unresolved {
        tracing::warn!(reference = %u.reference, motif = %u.reason, "droits : objet du diagramme non résolu, exclu");
    }
    Ok(Json(json!({
        "diagram": f.diagram,
        "catalog": f.catalog,
        "findings": f.findings,
        "findings_run": if f.findings.is_empty() { None } else { view.findings_run },
    })))
}

/// État Coolify des stacks du diagramme ; Coolify injoignable n'est pas une erreur (voir `unreachable`).
async fn diagram_status(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_feature(Permission::DiagramRead, deployer_domain::Action::View)?;
    let mut status = st.diagram_status.status().await?;
    if let Some(v) = crate::access::visible_paths(&st, &a, Permission::DiagramRead).await? {
        // Les ressources hors périmètre et les équipes Coolify injoignables (diagnostic d'administration) ne sont pas renvoyées.
        status.resources.retain(|r| v.contains(&r.path));
        status.unreachable.clear();
    }
    Ok(Json(json!(status)))
}

/// Synchronisations Traefik : verrou et dernières opérations (rapports par cible, sans secret).
async fn traefik_view(
    State(st): State<Shared>,
    a: crate::access::Access,
) -> Result<Json<serde_json::Value>, ApiError> {
    a.require_global(Permission::AdminTraefik, deployer_domain::Action::View)?;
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
        let vue = st.diagram_status.domaines().await;
        v["depot"] = crate::traefik_repo::depot(
            root,
            vue.as_ref()
                .map_err(|e| format!("lecture du dépôt impossible : {e}")),
        );
    }
    // Comparaison dépôt ↔ déployé : d'après les opérations reçues (noms de fichiers) ; le contenu déployé n'est pas lisible ici.
    v["deploye"] = crate::traefik_repo::deployed(&v["operations"]);
    v["simulation"] = serde_json::json!({
        "disponible": false,
        "raison": "le lot de fichiers est construit par le workflow GitHub et comparé par le proxy à la réception : l'interface ne reçoit ni plan ni simulation avant la synchronisation",
    });
    Ok(Json(v))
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gateway_views_never_drop_the_access_admin_built_at_startup() {
        let admin = deployer_application::access_admin::AccessAdmin::new(
            Arc::new(NoGroups),
            Arc::new(deployer_application::access_admin::TracingAudit),
        );
        let mut local = OperationViews {
            access_admin: Some(Arc::new(admin)),
            repo_root: Some("/x".into()),
            ..Default::default()
        };
        local.adopt_gateway_views(OperationViews::default());
        assert!(local.access_admin.is_some() && local.repo_root.is_some());
    }

    struct NoGroups;
    #[async_trait::async_trait]
    impl deployer_application::access_admin::GroupAdmin for NoGroups {
        async fn list_groups(
            &self,
        ) -> Result<
            Vec<deployer_domain::access::delegation::ManagedGroup>,
            deployer_application::access_admin::AdminError,
        > {
            Ok(vec![])
        }
        async fn apply(
            &self,
            _: &deployer_domain::access::delegation::Change,
        ) -> Result<Option<String>, deployer_application::access_admin::AdminError> {
            Ok(None)
        }
    }

    #[test]
    fn safe_next_accepte_les_chemins_du_site() {
        for ok in ["/", "/applications", "/runs/12?a=1#x", "/authentification"] {
            assert_eq!(safe_next(ok).as_deref(), Some(ok), "{ok}");
        }
    }

    #[test]
    fn safe_next_refuse_le_reste() {
        let long = format!("/{}", "a".repeat(NEXT_MAX_LEN));
        for ko in [
            "",
            "applications",
            "//evil.example",
            "/\\evil",
            "https://evil.example",
            "/x?u=http://evil",
            "/auth/login",
            "/auth/callback?x",
            "/auth",
            "/a b",
            "/a\nb",
            &long,
        ] {
            assert_eq!(safe_next(ko), None, "{ko:?}");
        }
    }

    #[test]
    fn le_cookie_next_fait_l_aller_retour() {
        let c = next_cookie(Some("/runs/1?x=é#y"), true);
        let valeur = c.to_str().unwrap().split(';').next().unwrap().to_string();
        let mut h = HeaderMap::new();
        h.insert(header::COOKIE, HeaderValue::from_str(&valeur).unwrap());
        // `é` est refusé par safe_next ? non : seul le contrôle/espace l'est ; le chemin revient identique.
        assert_eq!(read_next(&h).as_deref(), Some("/runs/1?x=é#y"));
        assert!(c.to_str().unwrap().contains("Secure"));
    }
}
