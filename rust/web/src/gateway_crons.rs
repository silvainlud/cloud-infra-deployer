//! Routes `/v1/crons/*` : synchronisation des crons applicatifs (`crons.yaml`) avec Healthchecks. Jeton OIDC GitHub puis bloc `crons`
//! de la ressource visée (dépôt, ref, environnement et workflow). Les URL de ping ne sont rendues qu'au dépôt qui a lancé la demande.

use crate::gateway::{auth, error, failure, meta, GatewayState};
use axum::body::{to_bytes, Body};
use axum::extract::{Path, State};
use axum::http::{header, HeaderMap, HeaderValue, Method, StatusCode, Uri};
use axum::response::{IntoResponse, Response};
use axum::Json;
use deployer_application::crons::{CronsLaunch, CronsRequest, STATE_RUNNING};
use deployer_application::deploy::{AuditEntry, RequestMeta};
use deployer_domain::deploy::{authorize_crons, Claims};
use serde_json::json;

/// Un plan de crons (200 au plus).
pub const MAX_BODY: usize = 64 << 10;

#[allow(clippy::too_many_arguments)]
fn audit(
    st: &GatewayState,
    m: &RequestMeta,
    cl: &Claims,
    alias: &str,
    decision: &'static str,
    code: u16,
    detail: &str,
    extra: Vec<(&'static str, String)>,
) {
    st.service.journal().audit(&AuditEntry {
        method: m.method,
        path: m.path.clone(),
        alias: alias.into(),
        variable: String::new(),
        decision,
        code,
        detail: detail.into(),
        claims: Some(cl.clone()),
        extra,
    });
}

fn decode_cause(e: &serde_json::Error) -> String {
    use serde_json::error::Category;
    match e.classify() {
        Category::Syntax | Category::Eof => format!(
            "syntaxe invalide à la ligne {}, colonne {}",
            e.line(),
            e.column()
        ),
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
    let cl = match st.service.authenticate(&m, auth(&headers)).await {
        Ok(c) => c,
        Err(e) => return failure(e),
    };
    let mgr = st
        .crons
        .as_ref()
        .expect("routes montées seulement si configuré");
    let Ok(bytes) = to_bytes(body, MAX_BODY).await else {
        tracing::error!(limite_octets = MAX_BODY, chemin = %m.path, "❌ corps de la requête de synchronisation des crons trop volumineux ou illisible");
        audit(
            &st,
            &m,
            &cl,
            "crons",
            "refus",
            413,
            "corps trop volumineux",
            vec![],
        );
        return error(
            StatusCode::PAYLOAD_TOO_LARGE,
            "corps_trop_volumineux",
            &format!("corps trop volumineux ou illisible (limite {MAX_BODY} octets)"),
        );
    };
    // Champs inconnus ignorés (action et gateway de versions différentes) : le plan est revalidé champ par champ.
    let req: CronsRequest = match serde_json::from_slice(&bytes) {
        Ok(r) => r,
        Err(e) => {
            tracing::error!(erreur = %decode_cause(&e), taille_octets = bytes.len(), "❌ corps de la requête de synchronisation des crons refusé");
            audit(
                &st,
                &m,
                &cl,
                "crons",
                "refus",
                400,
                "corps invalide",
                vec![],
            );
            return error(
                StatusCode::BAD_REQUEST,
                "requete_invalide",
                &format!("corps JSON invalide : {}", decode_cause(&e)),
            );
        }
    };
    warn_unknown_fields(&bytes);
    let Some(plan) = req.plan.as_ref().filter(|p| !p.resource.is_empty()) else {
        audit(&st, &m, &cl, "crons", "refus", 400, "plan absent", vec![]);
        return error(
            StatusCode::BAD_REQUEST,
            "requete_invalide",
            "plan absent ou sans ressource",
        );
    };
    let alias = plan.resource.clone();
    let (commit, count, sha) = (req.commit.clone(), plan.crons.len(), plan.sha256.clone());
    if let Err(d) = authorize_crons(mgr.resources(), &cl, &alias) {
        audit(&st, &m, &cl, &alias, "refus", 403, &d.0, vec![]);
        return error(StatusCode::FORBIDDEN, "non_autorise", "non autorisé");
    }
    if let Err(retry) = st
        .service
        .rate_limit(&cl.repository, &format!("crons:{alias}"))
    {
        audit(
            &st,
            &m,
            &cl,
            &alias,
            "refus",
            429,
            "limite de débit",
            vec![],
        );
        let mut r = error(
            StatusCode::TOO_MANY_REQUESTS,
            "trop_de_requetes",
            "limite de débit atteinte",
        );
        r.headers_mut()
            .insert(header::RETRY_AFTER, HeaderValue::from(retry));
        return r;
    }
    match mgr.launch(&cl.repository, req) {
        Ok(op) => {
            // L'audit ne porte ni URL de ping ni contenu du plan : alias, nombre de crons, empreinte.
            audit(
                &st,
                &m,
                &cl,
                &alias,
                "accepte",
                202,
                "synchronisation des crons",
                vec![
                    ("id", op.id.clone()),
                    ("commit", commit),
                    ("dry_run", op.dry_run.to_string()),
                    ("crons", count.to_string()),
                    ("plan_sha256", sha),
                ],
            );
            (
                StatusCode::ACCEPTED,
                Json(json!({"id": op.id, "etat": op.state, "dry_run": op.dry_run})),
            )
                .into_response()
        }
        Err(CronsLaunch::Busy(active)) => {
            audit(
                &st,
                &m,
                &cl,
                &alias,
                "refus",
                409,
                &format!("opération en cours : {active}"),
                vec![],
            );
            let mut r = (
                StatusCode::CONFLICT,
                Json(json!({"code": "conflit", "message": "une synchronisation est déjà en cours pour cette ressource", "actif": active, "etat": STATE_RUNNING})),
            )
                .into_response();
            r.headers_mut()
                .insert(header::RETRY_AFTER, HeaderValue::from_static("30"));
            r
        }
        Err(CronsLaunch::BadRequest(msg)) => {
            audit(&st, &m, &cl, &alias, "refus", 400, &msg, vec![]);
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
    let cl = match st.service.authenticate(&m, auth(&headers)).await {
        Ok(c) => c,
        Err(e) => return failure(e),
    };
    let mgr = st
        .crons
        .as_ref()
        .expect("routes montées seulement si configuré");
    // Seul le dépôt qui a lancé la synchronisation la relit (elle contient les URL de ping) ; sinon « inconnue », sans distinction.
    let Some(op) = mgr.get(&id, &cl.repository) else {
        audit(
            &st,
            &m,
            &cl,
            "crons",
            "refus",
            404,
            "opération inconnue ou d'un autre dépôt",
            vec![],
        );
        return error(StatusCode::NOT_FOUND, "introuvable", "opération inconnue");
    };
    if let Err(d) = authorize_crons(mgr.resources(), &cl, &op.resource) {
        audit(&st, &m, &cl, &op.resource, "refus", 403, &d.0, vec![]);
        return error(StatusCode::FORBIDDEN, "non_autorise", "non autorisé");
    }
    Json(op).into_response()
}

/// Champs inconnus ignorés : action et gateway ne sont pas de la même version (le plan est de toute façon revalidé).
fn warn_unknown_fields(bytes: &[u8]) {
    const TOP: &[&str] = &["commit", "dry_run", "supprimer_orphelins", "plan"];
    const PLAN: &[&str] = &["version", "ressource", "purge_complete", "crons", "sha256"];
    const CRON: &[&str] = &[
        "cle",
        "slug",
        "nom",
        "description",
        "cron",
        "fuseau",
        "periode_s",
        "grace_s",
        "adopter",
        "canaux",
        "tags",
        "actif",
    ];
    let Ok(serde_json::Value::Object(top)) = serde_json::from_slice(bytes) else {
        return;
    };
    let mut unknown: Vec<String> = top
        .keys()
        .filter(|k| !TOP.contains(&k.as_str()))
        .cloned()
        .collect();
    if let Some(serde_json::Value::Object(plan)) = top.get("plan") {
        unknown.extend(
            plan.keys()
                .filter(|k| !PLAN.contains(&k.as_str()))
                .map(|k| format!("plan.{k}")),
        );
        if let Some(serde_json::Value::Array(crons)) = plan.get("crons") {
            for c in crons.iter().filter_map(|c| c.as_object()) {
                unknown.extend(
                    c.keys()
                        .filter(|k| !CRON.contains(&k.as_str()))
                        .map(|k| format!("plan.crons[].{k}")),
                );
            }
        }
    }
    unknown.sort();
    unknown.dedup();
    if !unknown.is_empty() {
        tracing::warn!(champs = %unknown.join(", "), "⚠️ champs inconnus ignorés dans le plan des crons : versions action/gateway différentes ?");
    }
}
