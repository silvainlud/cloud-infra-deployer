//! Gestion des accès (`access.manage`, DROITS-PERIMETRES.md §6.2) : groupes périmétrés Lecteur/Opérateur ou personnalisés, membres.
//!
//! Disponible seulement en modèle `perimetres`. La décision (anti-escalade, pas d'auto-modification, noms explicites uniques) est
//! prise par le domaine ; l'état de la synchronisation du catalogue de rôles bloque les écritures s'il est en échec.

use crate::access::Access;
use crate::routes::{require_header, ApiError, Shared};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::{get, put};
use axum::{Json, Router};
use deployer_application::access_admin::{AccessAdmin, AccessAdminError};
use deployer_application::access_sync::SyncState;
use deployer_domain::access::defaults::{scoped_kind, scoped_name};
use deployer_domain::access::delegation::{Change, ManagedGroup, Refusal};
use deployer_domain::access::{Permission, Profile, Scope};
use deployer_domain::Action;
use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::Arc;

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/acces/groupes", get(list).post(create))
        .route(
            "/api/acces/groupes/{id}",
            axum::routing::patch(update).delete(remove),
        )
        .route(
            "/api/acces/groupes/{id}/membres/{sujet}",
            put(add_member).delete(remove_member),
        )
        .route("/api/acces/utilisateurs", get(users))
}

fn err(status: StatusCode, code: &'static str, msg: &str) -> ApiError {
    ApiError(status, code, msg.into())
}

/// Service, après les contrôles communs : modèle périmétré, droit `access.manage`, synchronisation du catalogue non en échec.
fn service(st: &Shared, a: &Access, write: bool) -> Result<Arc<AccessAdmin>, ApiError> {
    if a.model() != crate::auth::AccessModel::Perimetres {
        return Err(err(
            StatusCode::NOT_FOUND,
            "gestion_acces_inactive",
            "gestion des accès indisponible dans ce modèle de droits",
        ));
    }
    a.require_global(Permission::AccessManage, Action::View)?;
    if write {
        match crate::access_boot::sync_state() {
            Some(SyncState::Synchronized { .. }) | None => {}
            Some(_) => {
                return Err(err(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "synchronisation_catalogue",
                    "le catalogue de rôles n'est pas synchronisé : gestion des accès bloquée (voir les journaux)",
                ))
            }
        }
    }
    st.operations.access_admin.clone().ok_or_else(|| {
        let why = crate::access_boot::admin_unavailable_reason()
            .unwrap_or("service non initialisé (modèle de droits ou démarrage)");
        err(
            StatusCode::SERVICE_UNAVAILABLE,
            "gestion_acces_non_configuree",
            &format!("compte de service d'administration des groupes non configuré : {why}"),
        )
    })
}

fn map_err(e: AccessAdminError) -> ApiError {
    match e {
        AccessAdminError::Backend(b) => {
            tracing::error!(erreur = %b, "gestion des accès : Keycloak");
            err(
                StatusCode::BAD_GATEWAY,
                "keycloak_indisponible",
                "Keycloak n'a pas pu appliquer la demande (voir les journaux)",
            )
        }
        AccessAdminError::Refused(r) => match r {
            Refusal::NotAllowed => {
                err(StatusCode::FORBIDDEN, "droit_manquant", "droit insuffisant")
            }
            Refusal::Expired => err(
                StatusCode::UNAUTHORIZED,
                "droits_expires",
                "droits expirés, reconnexion requise",
            ),
            Refusal::UnknownGroup => {
                err(StatusCode::NOT_FOUND, "introuvable", "groupe introuvable")
            }
            Refusal::InvalidName(m) => {
                ApiError(StatusCode::UNPROCESSABLE_ENTITY, "nom_invalide", m)
            }
            Refusal::DuplicateName => err(
                StatusCode::CONFLICT,
                "nom_deja_pris",
                "un groupe porte déjà ce nom",
            ),
            Refusal::GlobalPermissionNotDelegable(_) => err(
                StatusCode::FORBIDDEN,
                "droit_global",
                "les droits globaux ne se délèguent pas ici",
            ),
            Refusal::Escalation { .. } => err(
                StatusCode::FORBIDDEN,
                "escalade",
                "vous ne pouvez accorder que des droits que vous détenez sur ce périmètre",
            ),
            Refusal::SelfModification => err(
                StatusCode::FORBIDDEN,
                "auto_modification",
                "vous ne pouvez pas modifier vos propres accès",
            ),
            Refusal::EmptyPermissions => err(
                StatusCode::UNPROCESSABLE_ENTITY,
                "droits_vides",
                "au moins un droit est requis",
            ),
        },
    }
}

fn group_json(g: &ManagedGroup) -> Value {
    let profil = Profile::ALL
        .into_iter()
        .find(|p| p.permissions() == g.permissions)
        .map(Profile::key);
    json!({
        "id": g.id, "nom": g.name, "type": scoped_kind(&g.name, g.scope.as_str()),
        "perimetre": g.scope.as_str(),
        "permissions": g.permissions.iter().map(|p| p.as_str()).collect::<Vec<_>>(),
        "membres": g.members.len(),
        "sujets": g.members.iter().collect::<Vec<_>>(),
        "profil": profil,
    })
}

async fn list(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    let svc = service(&st, &a, false)?;
    let groups = svc.groups().await.map_err(map_err)?;
    let profils: Vec<Value> = Profile::ALL
        .into_iter()
        .map(|p| json!({"cle": p.key(), "libelle": p.label(), "permissions": p.permissions().iter().map(|p| p.as_str()).collect::<Vec<_>>()}))
        .collect();
    let catalogue: Vec<Value> = Permission::ALL
        .into_iter()
        .filter(|p| p.reach() == deployer_domain::access::Reach::Scoped)
        .map(|p| json!({"nom": p.as_str(), "description": p.description()}))
        .collect();
    let groupes: Vec<Value> = groups.iter().map(group_json).collect();
    Ok(Json(
        json!({"groupes": groupes, "profils": profils, "catalogue": catalogue}),
    ))
}

#[derive(Deserialize)]
struct CreateBody {
    /// Type de droits (libre) : le nom complet est `Deployer | <périmètre> - <nom>`. Facultatif avec un profil (« Viewer » / « Operator »).
    nom: Option<String>,
    perimetre: String,
    /// `lecteur` ou `operateur` ; sinon `permissions`.
    profil: Option<String>,
    #[serde(default)]
    permissions: Vec<String>,
}

fn parse_perms(names: &[String]) -> Result<BTreeSet<Permission>, ApiError> {
    names
        .iter()
        .map(|n| {
            Permission::parse(n).ok_or_else(|| {
                err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "droit_inconnu",
                    "droit inconnu",
                )
            })
        })
        .collect()
}

fn parse_scope(raw: &str) -> Result<Scope, ApiError> {
    Scope::parse(raw).ok_or_else(|| {
        err(
            StatusCode::UNPROCESSABLE_ENTITY,
            "perimetre_invalide",
            "périmètre invalide (nom exact de stack principale ou « tous »)",
        )
    })
}

fn subject(a: &Access) -> String {
    a.session.identity.subject.clone()
}

async fn create(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
    Json(b): Json<CreateBody>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    require_header(&headers)?;
    let svc = service(&st, &a, true)?;
    let permissions = match &b.profil {
        Some(k) => Profile::from_key(k)
            .ok_or_else(|| {
                err(
                    StatusCode::UNPROCESSABLE_ENTITY,
                    "profil_inconnu",
                    "profil inconnu",
                )
            })?
            .permissions(),
        None => parse_perms(&b.permissions)?,
    };
    let scope = parse_scope(&b.perimetre)?;
    let kind = match (&b.nom, &b.profil) {
        (Some(n), _) => n.clone(),
        (None, Some(k)) => match Profile::from_key(k) {
            Some(Profile::Reader) => "Viewer".to_string(),
            Some(Profile::Operator) => "Operator".to_string(),
            None => String::new(),
        },
        (None, None) => String::new(),
    };
    let change = Change::Create {
        name: scoped_name(scope.as_str(), &kind),
        scope,
        permissions,
    };
    let effect = svc
        .apply(a.grants(), &subject(&a), &change, a.now())
        .await
        .map_err(map_err)?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"membres_affectes": effect.affected_members})),
    ))
}

#[derive(Deserialize)]
struct UpdateBody {
    nom: Option<String>,
    perimetre: Option<String>,
    permissions: Option<Vec<String>>,
}

async fn update(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
    Path(id): Path<String>,
    Json(b): Json<UpdateBody>,
) -> Result<Json<Value>, ApiError> {
    require_header(&headers)?;
    let svc = service(&st, &a, true)?;
    let scope = b.perimetre.as_deref().map(parse_scope).transpose()?;
    // Le nom suit toujours `Deployer | <périmètre> - <type>` : `nom` est le type ; un changement de périmètre recompose le nom.
    let name = if b.nom.is_some() || scope.is_some() {
        let groups = svc.groups().await.map_err(map_err)?;
        let g = groups
            .iter()
            .find(|g| g.id == id)
            .ok_or_else(|| err(StatusCode::NOT_FOUND, "introuvable", "groupe introuvable"))?;
        let final_scope = scope.clone().unwrap_or_else(|| g.scope.clone());
        let kind = match &b.nom {
            Some(n) => n.clone(),
            None => scoped_kind(&g.name, g.scope.as_str())
                .unwrap_or_default()
                .to_string(),
        };
        Some(scoped_name(final_scope.as_str(), &kind))
    } else {
        None
    };
    let change = Change::Update {
        id,
        name,
        scope,
        permissions: b.permissions.as_deref().map(parse_perms).transpose()?,
    };
    let effect = svc
        .apply(a.grants(), &subject(&a), &change, a.now())
        .await
        .map_err(map_err)?;
    Ok(Json(json!({"membres_affectes": effect.affected_members})))
}

async fn remove(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    require_header(&headers)?;
    let svc = service(&st, &a, true)?;
    let effect = svc
        .apply(a.grants(), &subject(&a), &Change::Delete { id }, a.now())
        .await
        .map_err(map_err)?;
    Ok(Json(json!({"membres_affectes": effect.affected_members})))
}

async fn add_member(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
    Path((id, sujet)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    require_header(&headers)?;
    let svc = service(&st, &a, true)?;
    svc.apply(
        a.grants(),
        &subject(&a),
        &Change::AddMember { id, subject: sujet },
        a.now(),
    )
    .await
    .map_err(map_err)?;
    Ok(Json(json!({"ok": true})))
}

async fn remove_member(
    State(st): State<Shared>,
    a: Access,
    headers: HeaderMap,
    Path((id, sujet)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    require_header(&headers)?;
    let svc = service(&st, &a, true)?;
    svc.apply(
        a.grants(),
        &subject(&a),
        &Change::RemoveMember { id, subject: sujet },
        a.now(),
    )
    .await
    .map_err(map_err)?;
    Ok(Json(json!({"ok": true})))
}

#[derive(Deserialize)]
struct UsersQuery {
    q: String,
}

async fn users(
    State(st): State<Shared>,
    a: Access,
    Query(q): Query<UsersQuery>,
) -> Result<Json<Value>, ApiError> {
    let svc = service(&st, &a, false)?;
    Ok(Json(
        json!({"utilisateurs": svc.search_users(&q.q).await.map_err(map_err)?}),
    ))
}
