//! Publication des logos des clients Keycloak vers un bucket S3 (voir `docs/rust/LOGOS-S3.md`) : montage, tâche périodique, routes de la
//! page Diagnostic (administrateurs seulement).
//!
//! Variables d'environnement (fonctionnalité **désactivée** tant que l'une des quatre premières manque) :
//! * `DEPLOYER_LOGOS_S3_ENDPOINT` : URL https de l'API S3 (Garage) ;
//! * `DEPLOYER_LOGOS_S3_BUCKET` : bucket des logos ;
//! * `DEPLOYER_LOGOS_S3_ACCESS_KEY`, `DEPLOYER_LOGOS_S3_SECRET_KEY` : clé dédiée au bucket (lecture/écriture) ; le secret ne sort ni dans
//!   les journaux ni dans l'API ;
//! * `DEPLOYER_LOGOS_S3_REGION` : région de signature, `garage` par défaut ;
//! * `DEPLOYER_LOGOS_S3_PATH_STYLE` : `true` (défaut) : `<endpoint>/<bucket>/<clé>` ; `false` : `<bucket>.<hôte>/<clé>` ;
//! * `DEPLOYER_LOGOS_INTERVAL` : période des passages (`30m`, `1h` par défaut, `2d`) ; `0` coupe la tâche périodique (le bouton du
//!   Diagnostic reste disponible). Une valeur invalide arrête le démarrage.

use crate::access::Access;
use crate::routes::{require_header, ApiError, Shared};
use axum::extract::{Query, State};
use axum::http::{header, HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use deployer_adapters::logo_png::ConvertisseurPng;
use deployer_adapters::logo_source::SourceLogosKeycloak;
use deployer_adapters::s3_logos::S3Logos;
use deployer_adapters::sqlite::{SqliteDb, SqliteLogos};
use deployer_adapters::HttpKeycloak;
use deployer_application::keycloak::{KeycloakReader, KeycloakService};
use deployer_application::logos::{ErreurLogos, LogosService, ReglageLogos};
use deployer_application::{Clock, SystemClock};
use deployer_domain::access::Permission;
use deployer_domain::keycloak::Secret;
use deployer_domain::Action;
use serde::Deserialize;
use serde_json::json;
use std::path::Path;
use std::sync::Arc;

type EnvFn = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

const V_ENDPOINT: &str = "DEPLOYER_LOGOS_S3_ENDPOINT";
const V_BUCKET: &str = "DEPLOYER_LOGOS_S3_BUCKET";
const V_ACCESS: &str = "DEPLOYER_LOGOS_S3_ACCESS_KEY";
const V_SECRET: &str = "DEPLOYER_LOGOS_S3_SECRET_KEY";

/// Monte le service. Sans S3 configuré : service désactivé (aucun appel réseau, aucune tâche), qui dit quelles variables manquent.
/// Une variable présente mais invalide arrête le démarrage.
pub fn build(
    env: EnvFn,
    infra_dir: &Path,
    db: SqliteDb,
    keycloak: Arc<KeycloakService>,
) -> Result<Arc<LogosService>, String> {
    let valeur = |n: &str| {
        env(n)
            .map(|v| v.trim().to_string())
            .filter(|v| !v.is_empty())
    };
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let store = Arc::new(SqliteLogos::new(db));
    let manquantes: Vec<String> = [V_ENDPOINT, V_BUCKET, V_ACCESS, V_SECRET]
        .into_iter()
        .filter(|n| valeur(n).is_none())
        .map(String::from)
        .collect();
    let intervalle =
        deployer_domain::logos::intervalle(valeur("DEPLOYER_LOGOS_INTERVAL").as_deref())?;
    if !manquantes.is_empty() {
        tracing::info!(
            "logos Keycloak : publication S3 désactivée (variables manquantes : {})",
            manquantes.join(", ")
        );
        return Ok(Arc::new(LogosService::desactive(manquantes, store, clock)));
    }
    let (Some(endpoint), Some(bucket), Some(acces), Some(secret)) = (
        valeur(V_ENDPOINT),
        valeur(V_BUCKET),
        valeur(V_ACCESS),
        valeur(V_SECRET),
    ) else {
        unreachable!("variables vérifiées plus haut")
    };
    let region = valeur("DEPLOYER_LOGOS_S3_REGION").unwrap_or_else(|| "garage".into());
    let style_chemin = match valeur("DEPLOYER_LOGOS_S3_PATH_STYLE").as_deref() {
        None | Some("true" | "1") => true,
        Some("false" | "0") => false,
        Some(_) => {
            return Err("DEPLOYER_LOGOS_S3_PATH_STYLE invalide (true ou false attendu)".into())
        }
    };
    let s3 = S3Logos::new(
        &endpoint,
        &region,
        &bucket,
        &acces,
        Secret::new(secret),
        style_chemin,
    )?;
    let reglage = ReglageLogos {
        bucket,
        region,
        hote: s3.hote().to_string(),
        style_chemin,
        intervalle_secondes: intervalle.map(|d| d.num_seconds()),
    };
    let reader: Arc<dyn KeycloakReader> =
        Arc::new(HttpKeycloak::new(env.clone()).avec_depot(infra_dir.to_path_buf()));
    let source = Arc::new(SourceLogosKeycloak::new(
        keycloak,
        reader,
        Some(infra_dir.to_path_buf()),
    ));
    tracing::info!(bucket = %reglage.bucket, hote = %reglage.hote, "logos Keycloak : publication S3 activée");
    Ok(Arc::new(LogosService::actif(
        reglage,
        source,
        Arc::new(ConvertisseurPng),
        Arc::new(s3),
        store,
        clock,
    )))
}

/// Tâche périodique : un passage peu après le démarrage puis toutes les `DEPLOYER_LOGOS_INTERVAL`. Aucune tâche si la fonctionnalité est
/// désactivée, coupée (`0`) ou si `auto` est faux (mode local).
pub fn start(service: Arc<LogosService>, auto: bool) {
    let Some(intervalle) = service.intervalle().filter(|_| auto) else {
        return;
    };
    let pause = intervalle
        .to_std()
        .unwrap_or(std::time::Duration::from_secs(3600));
    tokio::spawn(async move {
        let mut attente = std::time::Duration::from_secs(45);
        loop {
            service.annoncer_prochain(Some(
                chrono::Utc::now() + chrono::Duration::from_std(attente).unwrap_or_default(),
            ));
            tokio::time::sleep(attente).await;
            service.annoncer_prochain(None);
            match service.passer(false).await {
                Ok(r) => tracing::info!(
                    envoyes = r.envoyes,
                    inchanges = r.inchanges,
                    sans_image = r.sans_image,
                    supprimes = r.supprimes,
                    erreurs = r.erreurs,
                    "logos Keycloak : passage terminé"
                ),
                Err(e) => tracing::debug!("logos Keycloak : passage non lancé : {e}"),
            }
            attente = pause;
        }
    });
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/diagnostic/logos", get(etat))
        .route("/api/diagnostic/logos/apercu", get(apercu))
        .route("/api/diagnostic/logos/rafraichir", post(rafraichir))
}

/// Administrateurs seulement : `AdminPipelines` en modèle périmétré, opérateur en modèle historique (seul rôle au-dessus de la lecture).
fn exiger_admin(a: &Access) -> Result<(), ApiError> {
    a.require_global(Permission::AdminPipelines, Action::LaunchPipeline)
}

fn service(st: &Shared) -> Result<Arc<LogosService>, ApiError> {
    st.operations.logos.clone().ok_or_else(|| {
        ApiError(
            StatusCode::SERVICE_UNAVAILABLE,
            "logos_indisponibles",
            "la publication des logos n'est pas montée".into(),
        )
    })
}

async fn etat(State(st): State<Shared>, a: Access) -> Result<Json<serde_json::Value>, ApiError> {
    exiger_admin(&a)?;
    let s = service(&st)?;
    Ok(Json(json!({"etat": s.etat(), "clients": s.liste()?})))
}

#[derive(Deserialize)]
struct ClientQuery {
    realm: String,
    client_id: String,
}

/// Aperçu servi par le deployer (jamais l'URL publique du bucket) : l'image mémorisée à l'envoi.
async fn apercu(
    State(st): State<Shared>,
    a: Access,
    Query(q): Query<ClientQuery>,
) -> Result<Response, ApiError> {
    exiger_admin(&a)?;
    let png = service(&st)?
        .apercu(&q.realm, &q.client_id)?
        .ok_or_else(|| {
            ApiError(
                StatusCode::NOT_FOUND,
                "introuvable",
                "aucun aperçu pour ce client".into(),
            )
        })?;
    Ok((
        [
            (header::CONTENT_TYPE, HeaderValue::from_static("image/png")),
            (
                header::CACHE_CONTROL,
                HeaderValue::from_static("private, no-store"),
            ),
            (
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            ),
        ],
        png,
    )
        .into_response())
}

/// Force un passage complet (relit, reconvertit, renvoie tout) en arrière-plan ; refusé s'il y en a déjà un.
async fn rafraichir(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
) -> Result<(StatusCode, Json<serde_json::Value>), ApiError> {
    require_header(&headers)?;
    exiger_admin(&a)?;
    let s = service(&st)?;
    if !s.est_actif() {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "logos_desactives",
            format!(
                "la publication des logos est désactivée (variables manquantes : {})",
                s.etat().manquantes.join(", ")
            ),
        ));
    }
    if s.etat().en_cours {
        return Err(ApiError(
            StatusCode::CONFLICT,
            "deja_en_cours",
            "un passage est déjà en cours".into(),
        ));
    }
    let acteur = a.session.identity.subject.clone();
    tracing::info!(acteur = %acteur, nom = %a.session.identity.name, "logos Keycloak : rafraîchissement forcé demandé");
    tokio::spawn(async move {
        match s.passer(true).await {
            Ok(r) => {
                tracing::info!(acteur = %acteur, envoyes = r.envoyes, supprimes = r.supprimes, erreurs = r.erreurs, "logos Keycloak : rafraîchissement forcé terminé")
            }
            Err(ErreurLogos::DejaEnCours) => {
                tracing::info!(acteur = %acteur, "logos Keycloak : rafraîchissement forcé ignoré (passage en cours)")
            }
            Err(e) => {
                tracing::warn!(acteur = %acteur, "logos Keycloak : rafraîchissement forcé impossible : {e}")
            }
        }
    });
    Ok((StatusCode::ACCEPTED, Json(json!({"demarre": true}))))
}
