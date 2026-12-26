//! Clients Keycloak côté web : lecture seule (`GET /api/keycloak/…`) et contrôle des droits des pipelines `keycloak-*`.
//!
//! Les lectures de Keycloak et la préparation d'un lien passent par les tâches `keycloak-lecture` et `keycloak-lien-brouillon`
//! (`POST /api/tasks`). Ces pipelines sont d'audience « interface » : l'écoute exposée à GitHub (8081) ne les lance jamais (voir le
//! test `keycloak_8081`). Les liens client ↔ ressource ne sont pas en base : ils sont déduits des `keycloak.yaml` du dépôt. Les routes
//! ci-dessous ne lisent que le dernier inventaire gardé en mémoire et le clone du dépôt : elles n'appellent pas Keycloak.

use crate::auth::Session;
use crate::routes::{ApiError, Authed, Shared};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use deployer_adapters::{FsKeycloakConfig, HttpKeycloak, SqliteDb};
use deployer_application::keycloak::{
    KeycloakLinkPipeline, KeycloakReadPipeline, KeycloakReader, KeycloakService,
};
use deployer_application::{InfraRepo, PipelineRegistry, SystemClock};
use deployer_domain::keycloak::{KeycloakPolicy, KeycloakRole, Mode, Requirement};
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// Lecture d'une variable d'environnement (injectable en test).
type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct KeycloakWeb {
    pub service: Arc<KeycloakService>,
    pub policy: KeycloakPolicy,
}

fn liste(valeur: Option<String>, defaut: &str) -> Vec<String> {
    valeur
        .unwrap_or_else(|| defaut.to_string())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Monte la fonctionnalité depuis l'environnement : `DEPLOYER_KEYCLOAK_MODE` (off|lecture|ecriture, défaut lecture),
/// `DEPLOYER_KEYCLOAK_OPERATOR_GROUPS` (défaut `deployer-keycloak`), `DEPLOYER_KEYCLOAK_ADMIN_GROUPS` (défaut `deployer-keycloak-admin`),
/// `KEYCLOAK_BASE_URL` et les `KEYCLOAK_ACCES_<REALM>_…` lus par l'adaptateur.
pub fn build(
    infra_dir: &Path,
    _db: SqliteDb,
    repo: Arc<dyn InfraRepo>,
    env: EnvLookup,
) -> Result<Arc<KeycloakWeb>, String> {
    let mode = Mode::parse(env("DEPLOYER_KEYCLOAK_MODE").as_deref())?;
    let reader: Arc<dyn KeycloakReader> = Arc::new(HttpKeycloak::new(env.clone()));
    let service = Arc::new(KeycloakService::new(
        mode,
        reader,
        Arc::new(FsKeycloakConfig::new(infra_dir)),
        repo,
        Arc::new(SystemClock),
        vec![],
    ));
    Ok(Arc::new(KeycloakWeb {
        service,
        policy: KeycloakPolicy {
            operator_groups: liste(
                env("DEPLOYER_KEYCLOAK_OPERATOR_GROUPS"),
                "deployer-keycloak",
            ),
            admin_groups: liste(
                env("DEPLOYER_KEYCLOAK_ADMIN_GROUPS"),
                "deployer-keycloak-admin",
            ),
        },
    }))
}

/// Enregistre les pipelines Keycloak. À n'appeler que pour le répartiteur de l'interface ; elles restent de toute façon d'audience
/// « interface » : un workflow GitHub reçoit `403 non_autorise`.
pub fn register(registry: PipelineRegistry, kc: &KeycloakWeb) -> PipelineRegistry {
    registry
        .with(Arc::new(KeycloakReadPipeline {
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakLinkPipeline {
            service: kc.service.clone(),
        }))
}

fn role_keycloak(st: &Shared, s: &Session) -> Option<KeycloakRole> {
    let kc = st.operations.keycloak.as_ref()?;
    // Mode développement local (sans OIDC) : identité fixe, tous les droits, comme pour le rôle opérateur.
    if matches!(st.auth, crate::auth::AuthMode::Dev(_)) {
        return Some(KeycloakRole::Admin);
    }
    kc.policy.role_for(&s.identity)
}

/// Droit de lancer une pipeline Keycloak : refus par défaut.
pub(crate) fn authorize(st: &Shared, s: &Session, need: Requirement) -> Result<(), ApiError> {
    match need {
        Requirement::Viewer => Ok(()),
        Requirement::Keycloak(min) => match role_keycloak(st, s) {
            Some(r) if r >= min => Ok(()),
            _ => Err(ApiError(
                StatusCode::FORBIDDEN,
                "role_keycloak_insuffisant",
                "un droit Keycloak dédié est requis (groupe opérateur ou administrateur Keycloak)"
                    .into(),
            )),
        },
    }
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/keycloak", get(statut))
        .route("/api/keycloak/inventaire", get(inventaire))
        .route("/api/keycloak/liens", get(liens))
}

fn actif(st: &Shared) -> Result<&Arc<KeycloakWeb>, ApiError> {
    st.operations.keycloak.as_ref().ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "keycloak_inactif",
        "la gestion des clients Keycloak n'est pas montée sur ce service".into(),
    ))
}

async fn statut(State(st): State<Shared>, Authed(s): Authed) -> Result<Json<Value>, ApiError> {
    let kc = actif(&st)?;
    let role = match role_keycloak(&st, &s) {
        Some(KeycloakRole::Admin) => "admin",
        Some(KeycloakRole::Operator) => "operateur",
        None => "aucun",
    };
    Ok(Json(json!({
        "actif": true,
        "mode": kc.service.mode,
        "role_keycloak": role,
        "inventaire_lu_a": kc.service.dernier().map(|i| i.lu_a),
    })))
}

async fn inventaire(State(st): State<Shared>, Authed(_): Authed) -> Result<Json<Value>, ApiError> {
    let kc = actif(&st)?;
    Ok(Json(
        json!({"mode": kc.service.mode, "inventaire": kc.service.dernier()}),
    ))
}

async fn liens(State(st): State<Shared>, Authed(_): Authed) -> Result<Json<Value>, ApiError> {
    let kc = actif(&st)?;
    let (liens, stacks, problemes) = kc.service.liens().await;
    let declarations: Vec<Value> = stacks
        .iter()
        .flat_map(|s| {
            s.contenu.clients.iter().map(|c| {
                json!({
                    "fichier": s.fichier, "id": c.id, "realm": c.realm, "client_id": c.client_id,
                    "nom": c.nom, "mode": if c.observe() { "observe" } else { "gere" },
                    "profil": c.profil.map(|p| format!("{p:?}")),
                    "ressource": c.ressource,
                    "racine": c.urls.as_ref().map(|u| u.racine.clone()),
                })
            })
        })
        .collect();
    Ok(Json(
        json!({"liens": liens, "declarations": declarations, "problemes": problemes}),
    ))
}
