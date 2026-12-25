//! Routeur du proxy de déploiement : routes `/v1/*` authentifiées par le jeton OIDC GitHub Actions
//! (pas par la session Keycloak de l'interface). Les handlers restent minces : tout passe par `DeploymentService`.

use axum::body::{to_bytes, Body};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_application::backups::BackupManager;
use deployer_application::deploy::{Created, DeployError, DeploymentService, RequestMeta};
use deployer_application::traefik::TraefikManager;
use serde_json::json;
use std::sync::Arc;

/// Taille maximale du corps d'une demande de déploiement.
const MAX_BODY: usize = 8 << 10;

/// Routes du proxy ; `openapi.json` doit les documenter toutes (voir le test de couverture dans `docs`).
pub const ROUTES: &[(&str, &str)] = &[
    ("GET", "/healthz"),
    ("POST", "/v1/deployments"),
    ("GET", "/v1/deployments/{id}"),
    ("POST", "/v1/deployments/{id}/rollback"),
    ("POST", "/v1/sauvegardes/syncs"),
    ("GET", "/v1/sauvegardes/syncs/{id}"),
    ("POST", "/v1/traefik/syncs"),
    ("GET", "/v1/traefik/syncs/{id}"),
    ("POST", "/v1/traefik/restaurations"),
    ("GET", "/v1/traefik/etat"),
    ("POST", "/v1/traefik/proxy"),
    ("GET", "/v1/traefik/proxy/{id}"),
    ("POST", "/v1/crons/syncs"),
    ("GET", "/v1/crons/syncs/{id}"),
];

#[derive(Clone)]
pub struct GatewayState {
    pub service: Arc<DeploymentService>,
    /// Version publiée, exposée par `/healthz` (confirme un redéploiement automatique). Vide = omise.
    pub version: String,
    /// Volet sauvegardes (`sauvegardes:` de `ressources.yaml`) ; absent = routes `/v1/sauvegardes` non montées.
    pub backups: Option<Arc<BackupManager>>,
    /// Synchronisation Traefik (`DEPLOY_TRAEFIK_FILE`) ; absent = routes `/v1/traefik` non montées.
    pub traefik: Option<Arc<TraefikManager>>,
    /// Synchronisation des crons (`crons` des ressources) ; absent = routes `/v1/crons` non montées.
    pub crons: Option<Arc<deployer_application::crons::CronsManager>>,
}

pub fn gateway_router(state: GatewayState) -> Router {
    let mut r = Router::new()
        .route("/healthz", get(healthz))
        .route("/v1/deployments", post(create))
        .route("/v1/deployments/{id}", get(read))
        .route("/v1/deployments/{id}/rollback", post(rollback));
    if state.backups.is_some() {
        r = r
            .route("/v1/sauvegardes/syncs", post(crate::gateway_backups::start))
            .route(
                "/v1/sauvegardes/syncs/{id}",
                get(crate::gateway_backups::read),
            );
    }
    if state.traefik.is_some() {
        use crate::gateway_traefik as t;
        r = r
            .route("/v1/traefik/syncs", post(t::sync))
            .route("/v1/traefik/syncs/{id}", get(t::read))
            .route("/v1/traefik/restaurations", post(t::restore))
            .route("/v1/traefik/etat", get(t::state))
            .route("/v1/traefik/proxy", post(t::proxy))
            .route("/v1/traefik/proxy/{id}", get(t::proxy_read));
    }
    if state.crons.is_some() {
        use crate::gateway_crons as c;
        r = r
            .route("/v1/crons/syncs", post(c::start))
            .route("/v1/crons/syncs/{id}", get(c::read));
    }
    r.layer(middleware::from_fn(no_store)).with_state(state)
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

pub(crate) fn meta(method: &Method, uri: &Uri) -> RequestMeta {
    RequestMeta {
        method: if method == Method::GET { "GET" } else { "POST" },
        path: uri.path().to_string(),
    }
}

pub(crate) fn error(status: StatusCode, code: &str, message: &str) -> Response {
    (status, Json(json!({"code": code, "message": message}))).into_response()
}

/// Statut, code et message de chaque échec : même contrat que le proxy Go.
pub(crate) fn failure(e: DeployError) -> Response {
    match e {
        DeployError::InvalidToken => error(
            StatusCode::UNAUTHORIZED,
            "jeton_invalide",
            "jeton absent ou invalide",
        ),
        DeployError::KeysUnavailable => error(
            StatusCode::SERVICE_UNAVAILABLE,
            "service_indisponible",
            "vérification du jeton momentanément indisponible",
        ),
        DeployError::BadRequest => error(
            StatusCode::BAD_REQUEST,
            "requete_invalide",
            "corps JSON invalide ou champ manquant",
        ),
        DeployError::Forbidden => error(StatusCode::FORBIDDEN, "non_autorise", "non autorisé"),
        DeployError::RateLimited(retry) => {
            let mut r = error(
                StatusCode::TOO_MANY_REQUESTS,
                "trop_de_requetes",
                "limite de débit atteinte",
            );
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from(retry));
            r
        }
        DeployError::ValueRejected(m) => {
            error(StatusCode::UNPROCESSABLE_ENTITY, "valeur_refusee", &m)
        }
        DeployError::Conflict(m) => error(StatusCode::CONFLICT, "conflit", &m),
        DeployError::NotFound => error(
            StatusCode::NOT_FOUND,
            "introuvable",
            "déploiement introuvable",
        ),
        DeployError::CoolifyUnavailable(m) => {
            error(StatusCode::BAD_GATEWAY, "coolify_indisponible", &m)
        }
    }
}

fn created(c: Created) -> Response {
    let status = if c.replay {
        StatusCode::OK
    } else {
        StatusCode::ACCEPTED
    };
    (status, [(header::CONTENT_TYPE, "application/json")], c.json).into_response()
}

async fn healthz(State(st): State<GatewayState>) -> Json<serde_json::Value> {
    if st.version.is_empty() {
        Json(json!({"statut": "ok"}))
    } else {
        Json(json!({"statut": "ok", "version": st.version}))
    }
}

async fn create(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    // Corps limité à 8 Ko ; illisible ou trop gros → None, refusé après l'authentification.
    let bytes = to_bytes(body, MAX_BODY).await.ok();
    match st
        .service
        .create(&meta(&method, &uri), auth(&headers), bytes.as_deref())
        .await
    {
        Ok(c) => created(c),
        Err(e) => failure(e),
    }
}

async fn read(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    match st
        .service
        .get(&meta(&method, &uri), auth(&headers), &id)
        .await
    {
        Ok(v) => Json(v).into_response(),
        Err(e) => failure(e),
    }
}

async fn rollback(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    match st
        .service
        .rollback(&meta(&method, &uri), auth(&headers), &id)
        .await
    {
        Ok(c) => created(c),
        Err(e) => failure(e),
    }
}
