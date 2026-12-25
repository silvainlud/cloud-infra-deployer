//! Routes `/v1/sauvegardes/*` : synchronisation Databasus / Zerobyte / Healthchecks. Jeton OIDC GitHub (même vérificateur que les
//! déploiements) puis liste blanche du bloc `sauvegardes` (dépôt, ref, environnement et workflow exacts).

use crate::gateway::{auth, error, failure, meta, GatewayState};
use axum::body::{to_bytes, Body};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use deployer_application::backups::manager::STATE_RUNNING;
use deployer_application::backups::{LaunchError, SyncRequest};
use deployer_application::deploy::{AuditEntry, RequestMeta};
use deployer_domain::deploy::Claims;
use serde_json::json;

/// Corps maximal de `POST /v1/sauvegardes/syncs` : un plan de quelques dizaines de jobs.
pub const MAX_BODY: usize = 512 << 10;

fn audit(
    st: &GatewayState,
    m: &RequestMeta,
    cl: &Claims,
    decision: &'static str,
    code: u16,
    detail: &str,
    extra: Vec<(&'static str, String)>,
) {
    st.service.journal().audit(&AuditEntry {
        method: m.method,
        path: m.path.clone(),
        alias: "sauvegardes".into(),
        variable: String::new(),
        decision,
        code,
        detail: detail.into(),
        claims: Some(cl.clone()),
        extra,
    });
}

/// Jeton valide puis liste blanche du volet.
async fn authorize(
    st: &GatewayState,
    m: &RequestMeta,
    headers: &HeaderMap,
) -> Result<Claims, Response> {
    let cl = st
        .service
        .authenticate(m, auth(headers))
        .await
        .map_err(failure)?;
    let mgr = st
        .backups
        .as_ref()
        .expect("routes montées seulement si configuré");
    if let Err(d) = mgr.config().authorize(&cl) {
        audit(st, m, &cl, "refus", 403, &d.0, vec![]);
        return Err(error(StatusCode::FORBIDDEN, "non_autorise", "non autorisé"));
    }
    if let Err(retry) = st.service.rate_limit(&cl.repository, "sauvegardes") {
        audit(st, m, &cl, "refus", 429, "limite de débit", vec![]);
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

/// Résume l'erreur de décodage pour l'appelant : position, jamais de valeur.
fn decode_cause(e: &serde_json::Error) -> String {
    use serde_json::error::Category;
    match e.classify() {
        Category::Syntax | Category::Eof => {
            format!(
                "syntaxe invalide à la ligne {}, colonne {}",
                e.line(),
                e.column()
            )
        }
        _ => format!(
            "type de champ inattendu à la ligne {}, colonne {}",
            e.line(),
            e.column()
        ),
    }
}

pub async fn start(
    State(st): State<GatewayState>,
    method: Method,
    uri: Uri,
    headers: HeaderMap,
    body: Body,
) -> Response {
    let m = meta(&method, &uri);
    let cl = match authorize(&st, &m, &headers).await {
        Ok(c) => c,
        Err(r) => return r,
    };
    let Ok(bytes) = to_bytes(body, MAX_BODY).await else {
        tracing::error!(limite_octets = MAX_BODY, chemin = %m.path, "❌ corps de la requête de synchronisation trop volumineux ou illisible");
        audit(&st, &m, &cl, "refus", 413, "corps trop volumineux", vec![]);
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "corps_trop_volumineux",
            &format!("corps trop volumineux ou illisible (limite {MAX_BODY} octets)"),
        );
    };
    // Les champs inconnus sont ignorés : le plan est de toute façon revalidé champ par champ (`Plan::check`).
    let req: SyncRequest = match serde_json::from_slice(&bytes) {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(erreur = %decode_cause(&e), taille_octets = bytes.len(), "❌ corps de la requête de synchronisation refusé");
            audit(&st, &m, &cl, "refus", 400, "corps invalide", vec![]);
            return error(
                StatusCode::BAD_REQUEST,
                "requete_invalide",
                &format!("corps JSON invalide : {}", decode_cause(&e)),
            );
        }
    };
    let mgr = st.backups.as_ref().expect("volet configuré");
    let (commit, jobs, sha) = (
        req.commit.clone(),
        req.plan.as_ref().map_or(0, |p| p.jobs.len()),
        req.plan
            .as_ref()
            .map(|p| p.sha256.clone())
            .unwrap_or_default(),
    );
    match mgr.launch(req) {
        Ok(op) => {
            audit(
                &st,
                &m,
                &cl,
                "accepte",
                202,
                "synchronisation",
                vec![
                    ("id", op.id.clone()),
                    ("commit", commit),
                    ("dry_run", op.dry_run.to_string()),
                    ("jobs", jobs.to_string()),
                    ("jobs_sha256", sha),
                ],
            );
            (
                StatusCode::ACCEPTED,
                Json(json!({"id": op.id, "etat": op.state, "dry_run": op.dry_run})),
            )
                .into_response()
        }
        Err(LaunchError::Busy(active)) => {
            audit(
                &st,
                &m,
                &cl,
                "refus",
                409,
                &format!("opération en cours : {active}"),
                vec![],
            );
            let mut r = (
                StatusCode::CONFLICT,
                Json(
                    json!({"code": "conflit", "message": "une synchronisation est déjà en cours",
                            "actif": active, "etat": STATE_RUNNING}),
                ),
            )
                .into_response();
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
            r
        }
        Err(LaunchError::BadRequest(msg)) => {
            audit(&st, &m, &cl, "refus", 400, &msg, vec![]);
            error(StatusCode::BAD_REQUEST, "requete_invalide", &msg)
        }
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
    if let Err(r) = authorize(&st, &m, &headers).await {
        return r;
    }
    match st.backups.as_ref().and_then(|b| b.get(&id)) {
        Some(op) => Json(op).into_response(),
        None => error(StatusCode::NOT_FOUND, "introuvable", "opération inconnue"),
    }
}
