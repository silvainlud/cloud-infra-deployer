//! Routes `/v1/traefik/*` : synchronisation des fichiers dynamiques de Traefik et mise à jour du compose du proxy. Jeton OIDC
//! GitHub puis claims épinglés de `traefik.yaml` (volet fichiers et volet proxy ont chacun leurs workflow et environnement).

use crate::gateway::{auth, error, failure, meta, GatewayState};
use axum::body::{to_bytes, Body};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use deployer_application::deploy::{AuditEntry, RequestMeta};
use deployer_application::traefik::{
    ProxyRequest, SyncRequest, TraefikError, TraefikManager, STATE_RUNNING,
};
use deployer_domain::deploy::Claims;
use serde::Deserialize;
use serde_json::json;
use std::sync::Arc;

/// Un lot de 256 Kio encodé en base64 dans du JSON.
pub const MAX_BODY: usize = 512 << 10;

fn manager(st: &GatewayState) -> &Arc<TraefikManager> {
    st.traefik
        .as_ref()
        .expect("routes montées seulement si configuré")
}

#[allow(clippy::too_many_arguments)]
fn audit(
    st: &GatewayState,
    m: &RequestMeta,
    cl: &Claims,
    scope: &str,
    decision: &'static str,
    code: u16,
    detail: &str,
    extra: Vec<(&'static str, String)>,
) {
    st.service.journal().audit(&AuditEntry {
        method: m.method,
        path: m.path.clone(),
        alias: scope.into(),
        variable: String::new(),
        decision,
        code,
        detail: detail.into(),
        claims: Some(cl.clone()),
        extra,
    });
}

/// Jeton valide, claims du volet puis limitation de débit. Toute erreur de claims renvoie la même réponse.
async fn authorize(
    st: &GatewayState,
    m: &RequestMeta,
    headers: &HeaderMap,
    proxy: bool,
) -> Result<Claims, Response> {
    let scope = if proxy { "traefik-proxy" } else { "traefik" };
    let cl = st
        .service
        .authenticate(m, auth(headers))
        .await
        .map_err(failure)?;
    let cfg = manager(st).config();
    let verdict = if proxy {
        cfg.authorize_proxy(&cl)
    } else {
        cfg.authorize(&cl)
    };
    if let Err(d) = verdict {
        audit(st, m, &cl, scope, "refus", 403, &d.0, vec![]);
        return Err(error(StatusCode::FORBIDDEN, "non_autorise", "non autorisé"));
    }
    if let Err(retry) = st.service.rate_limit(&cl.repository, scope) {
        audit(st, m, &cl, scope, "refus", 429, "limite de débit", vec![]);
        let mut r = error(
            StatusCode::TOO_MANY_REQUESTS,
            "trop_de_requetes",
            "limite de débit atteinte",
        );
        r.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(retry));
        return Err(r);
    }
    Ok(cl)
}

fn refuse(
    st: &GatewayState,
    m: &RequestMeta,
    cl: &Claims,
    scope: &str,
    e: TraefikError,
) -> Response {
    match e {
        TraefikError::Busy(active) => {
            audit(
                st,
                m,
                cl,
                scope,
                "refus",
                409,
                &format!("opération en cours : {active}"),
                vec![],
            );
            let mut r = (
                StatusCode::CONFLICT,
                Json(
                    json!({"code": "conflit", "message": "une opération est déjà en cours", "actif": active, "etat": STATE_RUNNING}),
                ),
            )
                .into_response();
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
            r
        }
        TraefikError::BadRequest(msg) => {
            audit(st, m, cl, scope, "refus", 400, &msg, vec![]);
            error(StatusCode::BAD_REQUEST, "requete_invalide", &msg)
        }
        TraefikError::Internal(msg) => {
            tracing::error!(erreur = %msg, "❌ opération Traefik");
            audit(st, m, cl, scope, "echec", 500, &msg, vec![]);
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "erreur_interne",
                "erreur interne",
            )
        }
    }
}

/// Corps JSON strict (champs inconnus refusés) ; la cause ne contient jamais de valeur.
async fn read_json<T: for<'de> Deserialize<'de>>(
    st: &GatewayState,
    m: &RequestMeta,
    cl: &Claims,
    scope: &str,
    body: Body,
) -> Result<T, Response> {
    let bytes = to_bytes(body, MAX_BODY).await.map_err(|_| {
        audit(
            st,
            m,
            cl,
            scope,
            "refus",
            413,
            "corps trop volumineux",
            vec![],
        );
        error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "corps_trop_volumineux",
            &format!("corps trop volumineux ou illisible (limite {MAX_BODY} octets)"),
        )
    })?;
    serde_json::from_slice(&bytes).map_err(|e| {
        tracing::error!(erreur = %format!("ligne {}, colonne {}", e.line(), e.column()), taille_octets = bytes.len(), "❌ corps Traefik refusé");
        audit(st, m, cl, scope, "refus", 400, "corps invalide", vec![]);
        error(StatusCode::BAD_REQUEST, "requete_invalide", "corps JSON invalide")
    })
}

pub async fn sync(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let m = meta(&method, &uri);
    let cl = match authorize(&st, &m, &headers, false).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let req: SyncRequest = match read_json(&st, &m, &cl, "traefik", body).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let commit = req.commit.clone();
    match manager(&st).synchronize(req) {
        Ok((op, replay)) => {
            let code = if replay { 200 } else { 202 };
            audit(
                &st,
                &m,
                &cl,
                "traefik",
                "accepte",
                code,
                "synchronisation",
                vec![("id", op.id.clone()), ("commit", commit)],
            );
            (
                StatusCode::from_u16(code).unwrap(),
                Json(json!({"id": op.id, "etat": op.state})),
            )
                .into_response()
        }
        Err(e) => refuse(&st, &m, &cl, "traefik", e),
    }
}

pub async fn read(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let m = meta(&method, &uri);
    if let Err(r) = authorize(&st, &m, &headers, false).await {
        return r;
    }
    match manager(&st).get(&id) {
        Some(op) => Json(op).into_response(),
        None => error(StatusCode::NOT_FOUND, "introuvable", "opération inconnue"),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RestoreRequest {
    #[serde(rename = "cible", default)]
    target: String,
    #[serde(rename = "entree", default)]
    entry: String,
}

pub async fn restore(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let m = meta(&method, &uri);
    let cl = match authorize(&st, &m, &headers, false).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let req: RestoreRequest = match read_json(&st, &m, &cl, "traefik", body).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    if req.target.is_empty() || req.entry.is_empty() {
        audit(
            &st,
            &m,
            &cl,
            "traefik",
            "refus",
            400,
            "corps invalide",
            vec![],
        );
        return error(
            StatusCode::BAD_REQUEST,
            "requete_invalide",
            "corps JSON invalide ou champ manquant",
        );
    }
    match manager(&st).restore(&req.target, &req.entry) {
        Ok(op) => {
            audit(
                &st,
                &m,
                &cl,
                "traefik",
                "accepte",
                202,
                "restauration",
                vec![
                    ("id", op.id.clone()),
                    ("cible", req.target),
                    ("entree", req.entry),
                ],
            );
            (
                StatusCode::ACCEPTED,
                Json(json!({"id": op.id, "etat": op.state})),
            )
                .into_response()
        }
        Err(e) => refuse(&st, &m, &cl, "traefik", e),
    }
}

pub async fn state(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
) -> Response {
    let m = meta(&method, &uri);
    if let Err(r) = authorize(&st, &m, &headers, false).await {
        return r;
    }
    Json(manager(&st).lock_state()).into_response()
}

pub async fn proxy(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let m = meta(&method, &uri);
    let cl = match authorize(&st, &m, &headers, true).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let req: ProxyRequest = match read_json(&st, &m, &cl, "traefik-proxy", body).await {
        Ok(r) => r,
        Err(r) => return r,
    };
    let commit = req.commit.clone();
    match manager(&st).update_proxy(req) {
        Ok(op) => {
            audit(
                &st,
                &m,
                &cl,
                "traefik-proxy",
                "accepte",
                202,
                "mise à jour du proxy",
                vec![("id", op.id.clone()), ("commit", commit)],
            );
            (
                StatusCode::ACCEPTED,
                Json(json!({"id": op.id, "etat": op.state})),
            )
                .into_response()
        }
        Err(e) => refuse(&st, &m, &cl, "traefik-proxy", e),
    }
}

pub async fn proxy_read(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Response {
    let m = meta(&method, &uri);
    if let Err(r) = authorize(&st, &m, &headers, true).await {
        return r;
    }
    match manager(&st).get(&id).filter(|o| o.kind == "proxy") {
        Some(op) => Json(op).into_response(),
        None => error(StatusCode::NOT_FOUND, "introuvable", "opération inconnue"),
    }
}
