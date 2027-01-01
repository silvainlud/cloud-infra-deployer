//! Clients Keycloak côté web : lecture seule (`GET /api/keycloak/…`) et contrôle des droits des pipelines `keycloak-*`.
//!
//! Les lectures de Keycloak et les liens (`keycloak-lien-brouillon`, `keycloak-lien-retrait`, `keycloak-lien-pull-request`) passent
//! par des tâches (`POST /api/tasks`). Ces pipelines sont d'audience « interface » : l'écoute exposée à GitHub (8081) ne les lance jamais (voir le
//! test `keycloak_8081`). Les liens client ↔ ressource ne sont pas en base : ils sont déduits des `keycloak.yaml` du dépôt. Les routes
//! ci-dessous ne lisent que le dernier inventaire gardé en mémoire et le clone du dépôt : elles n'appellent pas Keycloak.

use crate::access::Access;
use crate::auth::Session;
use crate::routes::{ApiError, Shared};
use axum::extract::{Path as CheminUrl, State};
use axum::http::StatusCode;
use axum::routing::get;
use axum::{Json, Router};
use deployer_adapters::{
    CoolifyEnvs, FsKeycloakConfig, HttpKeycloak, SqliteDb, SqliteKcAudit, SqliteKcPlans,
    SqliteLinkDraftStore,
};
use deployer_application::compliance::{ChangeSource, ComplianceService, Portee};
use deployer_application::keycloak::{
    AuditStore, KeycloakAdoptionPipeline, KeycloakApplyPipeline, KeycloakInjectionPipeline,
    KeycloakLinkDrafts, KeycloakLinkPipeline, KeycloakLinkPrPipeline, KeycloakLinkRemovePipeline,
    KeycloakPlanPipeline, KeycloakReadPipeline, KeycloakReader, KeycloakResyncPipeline,
    KeycloakService, KeycloakSuppressionPipeline, KeycloakSuppressionPreparationPipeline,
};
use deployer_application::{InfraRepo, PipelineRegistry, SystemClock};
use deployer_domain::access::{Permission, Visible};
use deployer_domain::keycloak::{KeycloakPolicy, KeycloakRole, Mode, Requirement};
use deployer_domain::Action;
use serde_json::{json, Value};
use std::path::Path;
use std::sync::Arc;

/// Lecture d'une variable d'environnement (injectable en test).
type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct KeycloakWeb {
    pub service: Arc<KeycloakService>,
    /// Brouillon des liens (keycloak.yaml) et suivi de sa pull request.
    pub brouillon: Arc<KeycloakLinkDrafts>,
    /// Journal d'audit des écritures (lecture réservée à l'administrateur Keycloak).
    pub audit: Arc<dyn AuditStore>,
    pub suivi: Arc<ComplianceService>,
    pub policy: KeycloakPolicy,
    /// Ancienneté maximale de la connexion pour adopter ou supprimer un client (ré-authentification récente).
    pub reauth: std::time::Duration,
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
    db: SqliteDb,
    repo: Arc<dyn InfraRepo>,
    env: EnvLookup,
) -> Result<Arc<KeycloakWeb>, String> {
    let mode = Mode::parse(env("DEPLOYER_KEYCLOAK_MODE").as_deref())?;
    let http = Arc::new(HttpKeycloak::new(env.clone()).avec_depot(infra_dir.to_path_buf()));
    let reader: Arc<dyn KeycloakReader> = http.clone();
    let audit = Arc::new(SqliteKcAudit::new(db.clone()));
    let config = Arc::new(FsKeycloakConfig::new(infra_dir));
    let service = Arc::new(
        KeycloakService::new(
            mode,
            reader,
            config.clone(),
            repo.clone(),
            Arc::new(SystemClock),
            vec![],
        )
        .avec_icones({
            let racine = infra_dir.to_path_buf();
            Arc::new(move |stack: &str| {
                deployer_adapters::logo::icone_de_stack(&racine, stack).map(|(source, _)| source)
            })
        })
        .avec_persistance(Arc::new(SqliteKcPlans::new(db.clone())))
        .avec_ecriture(http.clone(), audit.clone())
        .avec_injection(
            http,
            Arc::new(CoolifyEnvs::new(
                repo,
                env.clone(),
                deployer_adapters::coolify_deployer::DEFAULT_ENVS_PATH,
            )),
        ),
    );
    let brouillon = Arc::new(KeycloakLinkDrafts::new(
        service.clone(),
        Arc::new(SqliteLinkDraftStore::keycloak(db)),
        config,
        Arc::new(SystemClock),
    ));
    {
        let b = brouillon.clone();
        service.definir_brouillons(Arc::new(move || {
            b.liste()
                .unwrap_or_default()
                .into_iter()
                .flat_map(|d| d.stacks)
                .collect()
        }));
    }
    let source: Arc<dyn ChangeSource> = brouillon.clone();
    let suivi = Arc::new(ComplianceService::new(
        Portee {
            branche: "liens-keycloak",
            titre: "Liens Keycloak",
            vide: "aucun lien au brouillon : liez au moins un client",
        },
        vec![source],
        Arc::new(crate::confirmations_api::build_publisher(&*env)),
        Arc::new(SystemClock),
    ));
    Ok(Arc::new(KeycloakWeb {
        service,
        brouillon,
        audit,
        suivi,
        reauth: std::time::Duration::from_secs(
            60 * env("DEPLOYER_KEYCLOAK_REAUTH_MINUTES")
                .and_then(|v| v.trim().parse::<u64>().ok())
                .filter(|m| *m > 0)
                .unwrap_or(10),
        ),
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
        .with(Arc::new(KeycloakAdoptionPipeline {
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakSuppressionPipeline {
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakSuppressionPreparationPipeline {
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakInjectionPipeline {
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakApplyPipeline {
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakPlanPipeline {
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakLinkPipeline {
            drafts: kc.brouillon.clone(),
        }))
        .with(Arc::new(KeycloakResyncPipeline {
            drafts: kc.brouillon.clone(),
            service: kc.service.clone(),
        }))
        .with(Arc::new(KeycloakLinkRemovePipeline {
            drafts: kc.brouillon.clone(),
        }))
        .with(Arc::new(KeycloakLinkPrPipeline {
            service: kc.suivi.clone(),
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

/// Validation supplémentaire (§5.3) : adopter ou supprimer un client exige une connexion récente. Au-delà, `403
/// validation_supplementaire_requise` : l'interface renvoie vers `/auth/login?reauth=1` (nouvelle saisie des identifiants). Sans OIDC
/// (développement local), la connexion est considérée récente.
pub(crate) fn exiger_reauth(
    st: &Shared,
    headers: &axum::http::HeaderMap,
    pipeline: &str,
) -> Result<(), ApiError> {
    use deployer_domain::keycloak::{
        PIPELINE_ADOPTION, PIPELINE_SUPPRESSION, PIPELINE_SUPPRESSION_PREPARATION,
    };
    if pipeline != PIPELINE_ADOPTION
        && pipeline != PIPELINE_SUPPRESSION
        && pipeline != PIPELINE_SUPPRESSION_PREPARATION
    {
        return Ok(());
    }
    let Some(kc) = st.operations.keycloak.as_ref() else {
        return Ok(());
    };
    if matches!(st.auth, crate::auth::AuthMode::Dev(_)) {
        return Ok(());
    }
    let age = crate::auth::cookie_value(
        headers
            .get(axum::http::header::COOKIE)
            .and_then(|v| v.to_str().ok()),
        crate::auth::COOKIE,
    )
    .and_then(|id| st.sessions.age(&id));
    match age {
        Some(a) if a <= kc.reauth => Ok(()),
        _ => Err(ApiError(
            StatusCode::FORBIDDEN,
            "validation_supplementaire_requise",
            format!(
                "action sensible : reconnectez-vous (connexion de moins de {} minutes requise)",
                kc.reauth.as_secs() / 60
            ),
        )),
    }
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
        .route("/api/keycloak/brouillon", get(brouillon))
        .route("/api/keycloak/plan", get(plan))
        .route("/api/keycloak/audit", get(audit))
        .route("/api/keycloak/derive", get(derive))
        .route("/api/keycloak/variables", get(variables))
        .route(
            "/api/keycloak/clients/{realm}/{client_id}",
            get(fiche_client),
        )
}

/// Filtre d'affichage des clients Keycloak par stack principale (modèle périmétré). Un client n'appartient à une stack que par sa
/// ressource déclarée (`keycloak.yaml` → `serveur/stack[/sous-stack]`) ; un client sans ressource, ou dont la ressource ne se résout pas
/// (client système compris), n'est visible de personne en modèle périmétré : jamais de rattachement par nom approchant.
struct Filtre {
    visible: Option<(Visible, deployer_domain::stack::Catalog)>,
}

impl Filtre {
    async fn nouveau(st: &Shared, a: &Access) -> Result<Filtre, ApiError> {
        a.require_feature(Permission::KeycloakRead, Action::View)?;
        let Some(v) = a.visible(Permission::KeycloakRead) else {
            return Ok(Filtre { visible: None });
        };
        Ok(Filtre {
            visible: Some((v, st.queries.catalog().await?)),
        })
    }

    /// Vrai : modèle historique, ou client rattaché à une stack visible.
    fn admet(&self, ressource: Option<&str>) -> bool {
        let Some((v, catalog)) = &self.visible else {
            return true;
        };
        let Some(r) = ressource else { return false };
        match deployer_domain::access::Resolver::new(catalog).reference(r) {
            Ok(stack) => match v {
                Visible::AllResolved => true,
                Visible::Only(set) => set.contains(&stack),
            },
            Err(f) => {
                tracing::warn!(reference = %f.reference, motif = %f.reason, "droits : client Keycloak non résolu");
                false
            }
        }
    }

    /// Informations transversales (problèmes de configuration, dérive globale…) : seulement pour `tous`.
    fn global(&self) -> bool {
        match &self.visible {
            None => true,
            Some((Visible::AllResolved, _)) => true,
            Some(_) => false,
        }
    }
}

/// Lecture transversale à tous les clients : modèle historique, ou `keycloak.read` sur `tous`.
async fn exiger_tout(st: &Shared, a: &Access) -> Result<(), ApiError> {
    if Filtre::nouveau(st, a).await?.global() {
        Ok(())
    } else {
        Err(ApiError(
            StatusCode::FORBIDDEN,
            "droit_manquant",
            "droit insuffisant".into(),
        ))
    }
}

fn actif(st: &Shared) -> Result<&Arc<KeycloakWeb>, ApiError> {
    st.operations.keycloak.as_ref().ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "keycloak_inactif",
        "la gestion des clients Keycloak n'est pas montée sur ce service".into(),
    ))
}

async fn statut(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    a.require_feature(Permission::KeycloakRead, Action::View)?;
    let s = a.session.clone();
    let kc = actif(&st)?;
    if a.model() == crate::auth::AccessModel::Perimetres {
        return Ok(Json(json!({
            "actif": true,
            "mode": kc.service.mode,
            "role_keycloak": if a.allows_all(Permission::KeycloakAdmin) { "admin" } else if a.allows_all(Permission::KeycloakOperate) { "operateur" } else { "lecture" },
            "inventaire_lu_a": kc.service.dernier().map(|i| i.lu_a),
            "perimetres": match a.visible(Permission::KeycloakRead) {
                Some(Visible::AllResolved) => vec!["tous".to_string()],
                Some(Visible::Only(set)) => set.iter().map(|s| s.to_string()).collect(),
                None => vec![],
            },
        })));
    }
    let role = match role_keycloak(&st, &s) {
        Some(KeycloakRole::Admin) => "admin",
        Some(KeycloakRole::Operator) => "operateur",
        None => "aucun",
    };
    // Diagnostic d'un droit « aucun » : noms réels attendus et groupes effectivement lus dans le jeton (noms de groupes seulement).
    let (claim, realm) = match &st.auth {
        crate::auth::AuthMode::Oidc(o) => {
            (Some(o.claim_groupes().to_string()), o.realm_connexion())
        }
        crate::auth::AuthMode::Dev(_) => (None, None),
    };
    Ok(Json(json!({
        "actif": true,
        "mode": kc.service.mode,
        "role_keycloak": role,
        "inventaire_lu_a": kc.service.dernier().map(|i| i.lu_a),
        "diagnostic_droit": {
            "groupes_operateur": kc.policy.operator_groups,
            "groupes_admin": kc.policy.admin_groups,
            "claim": claim,
            "realm_connexion": realm,
            "groupes_lus": s.identity.groups,
        },
    })))
}

async fn inventaire(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    let f = Filtre::nouveau(&st, &a).await?;
    let kc = actif(&st)?;
    let mut inv = kc.service.dernier();
    if f.visible.is_some() {
        if let Some(i) = inv.as_mut() {
            i.problemes.clear();
            for r in &mut i.realms {
                r.clients.retain(|c| f.admet(c.ressource.as_deref()));
                if !f.global() {
                    r.erreur = None;
                }
            }
            // Un realm sans client dans la portée n'existe pas pour ce lecteur (ni nom, ni total) ; `tous` garde tout.
            if !f.global() {
                i.realms.retain(|r| !r.clients.is_empty());
            }
        }
    }
    Ok(Json(json!({"mode": kc.service.mode, "inventaire": inv})))
}

async fn liens(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    let f = Filtre::nouveau(&st, &a).await?;
    let kc = actif(&st)?;
    let (liens, stacks, problemes) = kc.service.liens().await;
    let liens: Vec<_> = liens
        .into_iter()
        .filter(|l| f.admet(l.ressource.as_deref()))
        .collect();
    let problemes = if f.global() { problemes } else { vec![] };
    let declarations: Vec<Value> = stacks
        .iter()
        .flat_map(|s| {
            s.contenu.clients.iter().filter(|c| f.admet(c.ressource.as_deref())).map(|c| {
                json!({
                    "fichier": s.fichier, "id": c.id, "realm": c.realm, "client_id": c.client_id,
                    "nom": c.nom, "mode": if c.observe() { "observe" } else { "gere" },
                    "profil": c.profil.map(|p| format!("{p:?}")),
                    "ressource": c.ressource,
                    "racine": c.urls.as_ref().map(|u| u.racine.clone()).filter(|r| !r.is_empty()),
                })
            })
        })
        .collect();
    Ok(Json(
        json!({"liens": liens, "declarations": declarations, "problemes": problemes}),
    ))
}

/// Suivi du brouillon des liens : nombre, aperçu du diff de la pull request, publication possible ou non, dernière pull request.
async fn brouillon(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    exiger_tout(&st, &a).await?;
    let kc = actif(&st)?;
    let t = kc.suivi.tracking().await?;
    let fichiers: Vec<Value> = kc
        .brouillon
        .liste()?
        .into_iter()
        .map(|d| json!({"fichier": d.fichier, "liens": d.stacks, "par": d.by, "le": d.at}))
        .collect();
    Ok(Json(json!({"suivi": t, "fichiers": fichiers})))
}

/// Dernier plan calculé par `keycloak-plan` (aucun calcul ici, aucune lecture de Keycloak) ; `expire` si son heure est passée.
async fn plan(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    exiger_tout(&st, &a).await?;
    let kc = actif(&st)?;
    let p = kc.service.dernier_plan();
    let expire = p.as_ref().map(|p| p.expire(chrono::Utc::now()));
    Ok(Json(json!({"plan": p, "expire": expire})))
}

/// Journal d'audit des écritures : réservé à l'administrateur Keycloak (§8.4). Indique aussi si la chaîne de hachage est intacte.
async fn audit(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    if a.model() == crate::auth::AccessModel::Historique {
        authorize(&st, &a.session, Requirement::Keycloak(KeycloakRole::Admin))?;
    } else if !a.allows_all(Permission::KeycloakAdmin) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "droit_manquant",
            "droit insuffisant".into(),
        ));
    }
    let kc = actif(&st)?;
    let entrees = kc.audit.dernieres(200)?;
    let chaine = match kc.audit.verifier()? {
        Ok(()) => json!({"intacte": true}),
        Err(id) => json!({"intacte": false, "premiere_alteree": id}),
    };
    Ok(Json(json!({"entrees": entrees, "chaine": chaine})))
}

/// État `ok` / `divergent` / `absent` des variables injectées (noms et états seulement, jamais de valeur).
async fn variables(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    exiger_tout(&st, &a).await?;
    let kc = actif(&st)?;
    if a.model() == crate::auth::AccessModel::Historique {
        authorize(&st, &a.session, Requirement::Viewer)?;
    }
    let l = kc.service.etat_variables().await.map_err(|e| {
        ApiError(
            StatusCode::from_u16(e.status()).unwrap_or(StatusCode::BAD_GATEWAY),
            e.code(),
            e.to_string(),
        )
    })?;
    Ok(Json(json!({ "variables": l })))
}

/// Écarts entre le dépôt et Keycloak (indicateur de dérive) : lecture seule, aucune notification externe.
async fn derive(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    exiger_tout(&st, &a).await?;
    let kc = actif(&st)?;
    let l = kc.service.derive().await.map_err(|e| {
        ApiError(
            StatusCode::from_u16(e.status()).unwrap_or(StatusCode::BAD_GATEWAY),
            e.code(),
            e.to_string(),
        )
    })?;
    Ok(Json(json!({ "ecarts": l.len(), "lignes": l })))
}

/// Fiche complète d'un client existant (lecture seule, tout utilisateur connecté, comme l'inventaire) : rôles, mappers, configuration.
/// Jamais de secret ni de jeton d'enregistrement ; limité aux realms couverts.
async fn fiche_client(
    State(st): State<Shared>,
    a: Access,
    CheminUrl((realm, client_id)): CheminUrl<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    let f = Filtre::nouveau(&st, &a).await?;
    let kc = actif(&st)?;
    if f.visible.is_some() {
        let (liens, _, _) = kc.service.liens().await;
        let ressource = liens
            .iter()
            .find(|l| l.realm == realm && l.client_id == client_id)
            .and_then(|l| l.ressource.clone());
        if !f.admet(ressource.as_deref()) {
            return Err(ApiError(
                StatusCode::NOT_FOUND,
                "introuvable",
                "introuvable".into(),
            ));
        }
    }
    let f = kc
        .service
        .fiche_client(&realm, &client_id)
        .await
        .map_err(|e| {
            ApiError(
                StatusCode::from_u16(e.status()).unwrap_or(StatusCode::BAD_GATEWAY),
                e.code(),
                e.to_string(),
            )
        })?;
    Ok(Json(json!(f)))
}
