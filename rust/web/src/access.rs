//! Application des droits par section et par périmètre (docs/rust/DROITS-PERIMETRES.md §7).
//!
//! `Access` est l'extracteur des routes migrées : il valide la session ; les droits viennent du claim du jeton (le jeton fait foi, aucune lecture
//! des groupes dans Keycloak). Quand l'instantané a expiré, un nouveau jeton est obtenu avec le jeton de renouvellement et son claim le remplace (jamais de prolongation sans nouveau jeton), puis expose `require_*` (403/404) et `visible` (filtrage).
//! L'ancien extracteur `Authed` (rôle unique) n'existe plus : toute route passe par `Access`. Seuls le redémarrage de cluster et le retour
//! arrière de déploiement restent refusés (`non_classee`) en modèle `Perimetres`.

use crate::auth::{cookie_value, AccessModel, Session, SessionAccess, COOKIE};
use crate::routes::{ApiError, Shared};
use axum::extract::FromRequestParts;
use axum::http::{header, request::Parts, StatusCode};
use chrono::{DateTime, TimeZone, Utc};
use deployer_adapters::oidc::{OidcError, TokenAccess};
use deployer_domain::access::{
    AccessGrants, Decision, DenyReason, GrantScope, GroupGrant, Impact, Permission, Reach, Scope,
    Visible,
};
use deployer_domain::Action;
use std::collections::BTreeSet;

/// `DEPLOYER_DROITS_MODELE` : absent ou `historique` (rôle unique, jusqu'à la bascule), ou `perimetres`. Toute autre valeur
/// est une erreur de démarrage : jamais de repli silencieux vers l'un ou l'autre modèle.
pub fn access_model(env: &dyn Fn(&str) -> Option<String>) -> Result<AccessModel, String> {
    match env("DEPLOYER_DROITS_MODELE").as_deref() {
        None | Some("historique") => Ok(AccessModel::Historique),
        Some("perimetres") => Ok(AccessModel::Perimetres),
        Some(_) => Err(
            "DEPLOYER_DROITS_MODELE : valeur inconnue (historique ou perimetres attendu)".into(),
        ),
    }
}

/// Durée des droits en développement local (pas de jeton à renouveler).
const DEV_VALIDITY: chrono::Duration = chrono::Duration::hours(8);

pub(crate) struct Access {
    pub(crate) session: Session,
    model: AccessModel,
    grants: AccessGrants,
    now: DateTime<Utc>,
}

fn denied(code: &'static str, msg: &str) -> ApiError {
    ApiError(StatusCode::FORBIDDEN, code, msg.into())
}

impl Access {
    pub(crate) fn model(&self) -> AccessModel {
        self.model
    }

    /// Droit du modèle historique (rôle) : `View` pour une lecture, tout autre pour une action.
    fn legacy_ok(&self, legacy: Action) -> bool {
        self.session.role.is_some_and(|r| r.allows(legacy))
    }

    /// Droit global (liens Coolify, confirmations, pipelines, Traefik, gestion des accès).
    pub(crate) fn require_global(&self, p: Permission, legacy: Action) -> Result<(), ApiError> {
        match self.model {
            AccessModel::Historique if self.legacy_ok(legacy) => Ok(()),
            AccessModel::Historique => Err(denied("role_insuffisant", "droit insuffisant")),
            AccessModel::Perimetres => match self.grants.check_global(p, self.now) {
                Decision::Allowed => Ok(()),
                Decision::Denied(DenyReason::Expired) => Err(ApiError(
                    StatusCode::UNAUTHORIZED,
                    "droits_expires",
                    "droits expirés, reconnexion requise".into(),
                )),
                Decision::Denied(_) => Err(denied(
                    "droit_manquant",
                    &format!("droit manquant : {}", p.as_str()),
                )),
            },
        }
    }

    /// Fonctionnalité périmétrée : au moins un périmètre porte la permission (403 sinon). Ne dit rien d'un objet précis.
    pub(crate) fn require_feature(&self, p: Permission, legacy: Action) -> Result<(), ApiError> {
        match self.model {
            AccessModel::Historique if self.legacy_ok(legacy) => Ok(()),
            AccessModel::Historique => Err(denied("role_insuffisant", "droit insuffisant")),
            AccessModel::Perimetres if self.grants.has_feature(p, self.now) => Ok(()),
            AccessModel::Perimetres if !self.grants.is_fresh(self.now) => Err(ApiError(
                StatusCode::UNAUTHORIZED,
                "droits_expires",
                "droits expirés, reconnexion requise".into(),
            )),
            AccessModel::Perimetres => Err(denied(
                "droit_manquant",
                &format!("droit manquant : {}", p.as_str()),
            )),
        }
    }

    /// Action (ou lecture) sur un objet d'impact connu : la permission doit être affectée sur **chaque** stack de l'impact.
    /// Sans accès en lecture à l'objet : 404 (rien n'est révélé) ; lecture possible mais pas l'action : 403.
    pub(crate) fn require_impact(
        &self,
        p: Permission,
        impact: &Impact,
        legacy: Action,
    ) -> Result<(), ApiError> {
        match self.model {
            AccessModel::Historique => self.require_feature(p, legacy),
            AccessModel::Perimetres => {
                if !self.grants.is_fresh(self.now) {
                    return Err(ApiError(
                        StatusCode::UNAUTHORIZED,
                        "droits_expires",
                        "droits expirés, reconnexion requise".into(),
                    ));
                }
                if self.grants.check_scoped(p, impact, self.now).is_allowed() {
                    return Ok(());
                }
                let read = read_permission(p);
                if self
                    .grants
                    .check_scoped(read, impact, self.now)
                    .is_allowed()
                {
                    Err(denied("droit_manquant", "droit insuffisant"))
                } else if self.grants.has_feature(read, self.now) {
                    Err(ApiError(
                        StatusCode::NOT_FOUND,
                        "introuvable",
                        "introuvable".into(),
                    ))
                } else {
                    Err(denied("droit_manquant", "droit insuffisant"))
                }
            }
        }
    }

    /// La permission est-elle accordée sur chaque stack de l'impact (impact non résolu : jamais) ? Sans effet de bord ni message.
    pub(crate) fn allows_impact(&self, p: Permission, impact: &Impact) -> bool {
        match self.model {
            AccessModel::Historique => true,
            AccessModel::Perimetres => self.grants.check_scoped(p, impact, self.now).is_allowed(),
        }
    }

    /// Permission détenue sur **toutes** les stacks (`tous`) : pour les informations transversales (journaux, dérive globale).
    pub(crate) fn allows_all(&self, p: Permission) -> bool {
        match self.model {
            AccessModel::Historique => true,
            AccessModel::Perimetres => {
                matches!(self.grants.visible(p, self.now), Visible::AllResolved)
            }
        }
    }

    pub(crate) fn grants(&self) -> &AccessGrants {
        &self.grants
    }

    pub(crate) fn now(&self) -> DateTime<Utc> {
        self.now
    }

    pub(crate) fn has_global(&self, p: Permission) -> bool {
        self.grants.check_global(p, self.now).is_allowed()
    }

    /// Visibilité des tâches (exécutions) : `None` en modèle historique. Une tâche n'est visible que si tous ses impacts sont
    /// autorisés en lecture d'exécutions ; globale ou d'impact inconnu : seulement avec `admin.pipelines`.
    pub(crate) fn run_visibility(&self) -> Option<deployer_application::RunVisibility> {
        let v = self.visible(Permission::ExecutionsRead)?;
        Some(deployer_application::RunVisibility {
            allowed: match v {
                Visible::AllResolved => None,
                Visible::Only(set) => Some(set.into_iter().map(|s| s.to_string()).collect()),
            },
            include_unscoped: self.has_global(Permission::AdminPipelines),
        })
    }

    /// Opération dont l'impact est établi (tâche) : refus `403` si un seul périmètre touché n'est pas autorisé, sans dire lequel.
    pub(crate) fn require_action(
        &self,
        p: Permission,
        impact: &Impact,
        legacy: Action,
    ) -> Result<(), ApiError> {
        match self.require_impact(p, impact, legacy) {
            Err(ApiError(StatusCode::NOT_FOUND, ..)) | Err(ApiError(StatusCode::FORBIDDEN, ..))
                if self.model == AccessModel::Perimetres && self.grants.is_fresh(self.now) =>
            {
                // Trois refus distincts, sans nommer de stack hors des droits : impact non établi, droit absent, périmètre non couvert.
                if impact.stacks().is_none() {
                    Err(denied(
                        "impact_indetermine",
                        "l'impact de l'opération n'a pas pu être établi (ressource non rattachée à une stack) : un administrateur doit corriger les liaisons .coolify.yaml",
                    ))
                } else if !self.grants.has_feature(p, self.now) {
                    Err(denied(
                        "droit_manquant",
                        &format!("droit manquant : {}", p.as_str()),
                    ))
                } else {
                    Err(denied(
                        "perimetre_non_couvert",
                        &format!(
                            "{} ne couvre pas tous les périmètres touchés par cette opération",
                            p.as_str()
                        ),
                    ))
                }
            }
            other => other,
        }
    }

    /// Étendue visible d'une section périmétrée. `None` : modèle historique, pas de filtrage par périmètre.
    pub(crate) fn visible(&self, p: Permission) -> Option<Visible> {
        match self.model {
            AccessModel::Historique => None,
            AccessModel::Perimetres => Some(self.grants.visible(p, self.now)),
        }
    }

    /// Permissions effectives toutes portées confondues (au moins un périmètre, ou globale) : alimente le menu, jamais une autorisation.
    pub(crate) fn effective_permissions(&self) -> std::collections::BTreeSet<Permission> {
        Permission::ALL
            .into_iter()
            .filter(|p| match p.reach() {
                Reach::Global => self.has_global(*p),
                Reach::Scoped => self.grants.scopes().any(|sc| self.has_in_scope(sc, *p)),
            })
            .collect()
    }

    /// Page Diagnostic : les droits de **la personne connectée** et leur raison, jamais ceux d'un autre ni un jeton. Les stacks listées sont
    /// celles que ses propres droits de lecture couvrent (résolution du catalogue, objets non résolus exclus).
    pub(crate) async fn diagnostic(
        &self,
        st: &Shared,
        stored: Option<&SessionAccess>,
        session_age: Option<std::time::Duration>,
    ) -> Result<serde_json::Value, ApiError> {
        use deployer_domain::access::navigation::{ACCESS_ENTRY, ENTRIES};
        let perimetres = self.model == AccessModel::Perimetres;
        let role = match self.session.role {
            Some(deployer_domain::Role::Operator) => Some("operator"),
            Some(deployer_domain::Role::Viewer) => Some("viewer"),
            None => None,
        };
        let effective = if perimetres {
            self.effective_permissions()
        } else {
            deployer_domain::access::navigation::legacy_permissions(role)
        };
        let manque = |p: Permission| {
            if effective.contains(&p) {
                serde_json::Value::Null
            } else {
                serde_json::json!(p.as_str())
            }
        };
        let mut sections: Vec<serde_json::Value> = ENTRIES
            .iter()
            .map(|(id, see, act)| {
                let etendue = if perimetres && see.reach() == Reach::Scoped {
                    match self.grants.visible(*see, self.now) {
                        Visible::AllResolved => serde_json::json!("tous"),
                        Visible::Only(s) => {
                            serde_json::json!(s.iter().map(|n| n.as_str()).collect::<Vec<_>>())
                        }
                    }
                } else {
                    serde_json::Value::Null
                };
                serde_json::json!({
                    "id": id,
                    "visible": effective.contains(see),
                    "agir": act.is_some_and(|a| effective.contains(&a)),
                    "droit_lecture": see.as_str(),
                    "droit_action": act.map(Permission::as_str),
                    "droit_manquant": manque(*see),
                    "droit_action_manquant": act.map(|a| manque(a)),
                    "etendue": etendue,
                })
            })
            .collect();
        sections.push(serde_json::json!({
            "id": ACCESS_ENTRY, "visible": effective.contains(&Permission::AccessManage), "agir": effective.contains(&Permission::AccessManage),
            "droit_lecture": Permission::AccessManage.as_str(), "droit_action": Permission::AccessManage.as_str(),
            "droit_manquant": manque(Permission::AccessManage), "droit_action_manquant": manque(Permission::AccessManage), "etendue": null,
        }));
        // Stacks couvertes par au moins une lecture périmétrée de l'utilisateur.
        let mut stacks = serde_json::Value::Null;
        if perimetres {
            let mut all = false;
            let mut names = std::collections::BTreeSet::new();
            for p in Permission::ALL
                .into_iter()
                .filter(|p| p.reach() == Reach::Scoped)
            {
                match self.grants.visible(p, self.now) {
                    Visible::AllResolved => all = true,
                    Visible::Only(s) => names.extend(s.iter().map(|n| n.as_str().to_string())),
                }
            }
            let catalog = st.queries.catalog().await?;
            let scopes: Vec<deployer_domain::access::Scope> = if all {
                vec![deployer_domain::access::Scope::All]
            } else {
                names
                    .iter()
                    .filter_map(|n| deployer_domain::access::Scope::parse(n))
                    .collect()
            };
            let mut out = std::collections::BTreeMap::new();
            let mut non_resolus = 0usize;
            for sc in scopes {
                let pr = deployer_domain::access::preview::preview(&catalog, &sc);
                non_resolus += pr.non_resolus;
                for s in pr.stacks {
                    out.insert(s.stack, s.serveurs);
                }
            }
            let inconnues: Vec<&String> = if all {
                vec![]
            } else {
                names.iter().filter(|n| !out.contains_key(*n)).collect()
            };
            stacks = serde_json::json!({
                "tous": all,
                "stacks": out.iter().map(|(s, v)| serde_json::json!({"stack": s, "serveurs": v})).collect::<Vec<_>>(),
                "perimetres_sans_stack": inconnues,
                "non_resolus": non_resolus,
            });
        }
        let restant = (self.grants.valid_until() - self.now).num_seconds().max(0);
        Ok(serde_json::json!({
            "modele": if perimetres { "perimetres" } else { "historique" },
            "niveau": if perimetres {
                let (n, max, l) = deployer_domain::access::navigation::display_level(&self.effective_permissions());
                serde_json::json!({"niveau": n, "niveau_max": max, "libelle": l})
            } else {
                serde_json::Value::Null
            },
            "role_historique": role,
            "droits": self.summary(),
            "aucun_droit": effective.is_empty(),
            "valide_jusqu_a": perimetres.then(|| self.grants.valid_until().to_rfc3339()),
            "expire_dans_s": perimetres.then_some(restant),
            "renouvelable": stored.is_some_and(|a| a.refresh_token.is_some()),
            "problemes": stored.map(|a| a.issues.clone()).unwrap_or_default(),
            "connexion_depuis_s": session_age.map(|d| d.as_secs()),
            "sections": sections,
            "stacks": stacks,
        }))
    }

    /// Résumé des droits pour l'interface (menus, boutons) : une aide visuelle, jamais une autorisation.
    pub(crate) fn summary(&self) -> serde_json::Value {
        if self.model == AccessModel::Historique {
            return serde_json::json!({"modele": "historique"});
        }
        let mut per: std::collections::BTreeMap<String, Vec<&str>> = Default::default();
        for sc in self.grants.scopes() {
            let perms: Vec<&str> = Permission::ALL
                .into_iter()
                .filter(|p| p.reach() == Reach::Scoped && self.has_in_scope(sc, *p))
                .map(Permission::as_str)
                .collect();
            per.insert(sc.as_str().to_string(), perms);
        }
        serde_json::json!({
            "modele": "perimetres",
            "valide_jusqu_a": self.grants.valid_until().to_rfc3339(),
            "globaux": self.grants.globals().iter().map(|p| p.as_str()).collect::<Vec<_>>(),
            "perimetres": per,
        })
    }

    fn has_in_scope(&self, sc: &Scope, p: Permission) -> bool {
        match sc {
            Scope::All => self.grants.visible(p, self.now) == Visible::AllResolved,
            Scope::Stack(n) => {
                matches!(self.grants.visible(p, self.now), Visible::AllResolved)
                    || matches!(self.grants.visible(p, self.now), Visible::Only(s) if s.contains(n))
            }
        }
    }
}

/// Admission d'une tâche en modèle périmétré : classement de la pipeline, impact résolu, droits sur chaque stack touchée.
/// Renvoie l'impact à enregistrer avec la tâche (`None` : tâche globale). Impact non résolu : refus, jamais de filtrage silencieux.
pub(crate) async fn admit_pipeline(
    st: &Shared,
    a: &Access,
    pipeline: &str,
    params: &serde_json::Value,
) -> Result<Option<Vec<String>>, ApiError> {
    use deployer_application::access::{pipeline_access, PipelineAccess};
    if pipeline == deployer_application::images::PIPELINE_ANALYSE {
        return admit_images_analysis(st, a, params).await;
    }
    match pipeline_access(pipeline, params) {
        PipelineAccess::Unclassified => Err(denied(
            "non_classee",
            "cette tâche n'est pas encore disponible avec les droits par périmètre",
        )),
        PipelineAccess::Alias { permission, param } => {
            let alias = param
                .split('.')
                .try_fold(params, |v, k| v.get(k))
                .and_then(|v| v.as_str())
                .unwrap_or_default();
            let impact = alias_impact(st, alias).await?;
            a.require_action(permission, &impact, Action::LaunchPipeline)?;
            Ok(impact
                .stacks()
                .map(|s| s.iter().map(|n| n.as_str().to_string()).collect()))
        }
        PipelineAccess::Global(p) => {
            a.require_global(p, Action::LaunchPipeline)?;
            Ok(None)
        }
        PipelineAccess::Scoped { permission, refs } => {
            let catalog = st.queries.catalog().await?;
            let (impact, failures) = deployer_domain::access::Resolver::new(&catalog)
                .impact(refs.iter().map(String::as_str));
            for f in failures {
                tracing::warn!(reference = %f.reference, motif = %f.reason, pipeline, "droits : impact de la tâche non résolu");
            }
            a.require_action(permission, &impact, Action::LaunchPipeline)?;
            Ok(impact
                .stacks()
                .map(|s| s.iter().map(|n| n.to_string()).collect()))
        }
        // Catégorie A (lecture ou collecte dont le résultat est restreint à la portée de l'appelant) : ouverte dès qu'une lecture est
        // permise quelque part ; l'impact enregistré est la portée de l'appelant (stacks résolues seulement). Le résultat est restreint par
        // le serveur (alias pour les applications, filtre à la lecture pour Keycloak et les sauvegardes).
        PipelineAccess::AllStacks(
            p @ (Permission::ApplicationsRead | Permission::KeycloakRead | Permission::BackupsRead),
        ) => {
            a.require_feature(p, Action::View)?;
            Ok(Some(visible_stack_names(st, a, p).await?))
        }
        PipelineAccess::AllStacks(p) => {
            let catalog = st.queries.catalog().await?;
            let resolver = deployer_domain::access::Resolver::new(&catalog);
            let mut stacks = Vec::new();
            let mut unresolved = false;
            for path in catalog.nodes.keys() {
                match resolver.stack_node(path) {
                    Ok(None) => {}
                    Ok(Some(s)) => stacks.push(s),
                    Err(f) => {
                        unresolved = true;
                        tracing::warn!(reference = %f.reference, motif = %f.reason, pipeline, "droits : objet non résolu, l'opération globale est refusée");
                    }
                }
            }
            // Une opération sur tout le dépôt touche aussi les objets non résolus : son impact n'est pas établi.
            let impact = if unresolved {
                Impact::Unresolved
            } else {
                Impact::of(stacks)
            };
            a.require_action(p, &impact, Action::LaunchPipeline)?;
            Ok(impact
                .stacks()
                .map(|s| s.iter().map(|n| n.to_string()).collect()))
        }
    }
}

/// Noms des stacks principales résolues que `p` couvre pour l'appelant (`tous` : toutes les stacks résolues ; objets non résolus exclus).
pub(crate) async fn visible_stack_names(
    st: &Shared,
    a: &Access,
    p: Permission,
) -> Result<Vec<String>, ApiError> {
    let Some(visible) = a.visible(p) else {
        return Ok(vec![]);
    };
    let catalog = st.queries.catalog().await?;
    let resolver = deployer_domain::access::Resolver::new(&catalog);
    let mut out = BTreeSet::new();
    for path in catalog.nodes.keys() {
        if let Ok(Some(stack)) = resolver.stack_node(path) {
            let ok = match &visible {
                Visible::AllResolved => true,
                Visible::Only(set) => set.contains(&stack),
            };
            if ok {
                out.insert(stack.as_str().to_string());
            }
        }
    }
    Ok(out.into_iter().collect())
}

/// Analyse des images Docker : travail limité aux utilisations d'images de la portée de l'appelant (`docker-images.operate`). Avec `entree`
/// (`<dossier de stack>/<service>`), la stack de cette entrée doit être couverte : sinon refus précis. Sans `entree`, une opération sur
/// toute la portée est admise dès un périmètre ; l'impact enregistré est cette portée.
async fn admit_images_analysis(
    st: &Shared,
    a: &Access,
    params: &serde_json::Value,
) -> Result<Option<Vec<String>>, ApiError> {
    const P: Permission = Permission::DockerImagesOperate;
    a.require_feature(P, Action::LaunchPipeline)?;
    if let Some(entry) = params.get("entree").and_then(|v| v.as_str()) {
        let path = entry.rsplit_once('/').map_or(entry, |(p, _)| p);
        let catalog = st.queries.catalog().await?;
        let impact = match deployer_domain::access::Resolver::new(&catalog).stack_node(path) {
            Ok(Some(stack)) => Impact::of([stack]),
            Ok(None) => Impact::Unresolved,
            Err(f) => {
                tracing::warn!(reference = %f.reference, motif = %f.reason, "droits : entrée d'image non résolue");
                Impact::Unresolved
            }
        };
        a.require_action(P, &impact, Action::LaunchPipeline)?;
        return Ok(impact
            .stacks()
            .map(|s| s.iter().map(|n| n.as_str().to_string()).collect()));
    }
    Ok(Some(visible_stack_names(st, a, P).await?))
}

/// Alias de `ressources.yaml` dont la stack (résolue par `.coolify.yaml`) est dans la portée de lecture des applications de l'appelant,
/// et stacks correspondantes. Une application non résolue est exclue (jamais montrée), avec un warning d'administration.
pub(crate) async fn readable_application_aliases(
    st: &Shared,
    a: &Access,
) -> Result<(Vec<String>, Vec<String>), ApiError> {
    let Some(visible) = a.visible(Permission::ApplicationsRead) else {
        return Ok((vec![], vec![]));
    };
    let Some(service) = st.operations.deployments.as_ref() else {
        return Ok((vec![], vec![]));
    };
    let catalog = st.queries.catalog().await?;
    let resolver = deployer_domain::access::Resolver::new(&catalog);
    let mut aliases = Vec::new();
    let mut stacks = BTreeSet::new();
    for (alias, res) in &service.config().resources {
        match resolver.coolify(&res.server, &res.uuid) {
            Ok(stack) => {
                let ok = match &visible {
                    Visible::AllResolved => true,
                    Visible::Only(set) => set.contains(&stack),
                };
                if ok {
                    aliases.push(alias.clone());
                    stacks.insert(stack.as_str().to_string());
                }
            }
            Err(f) => {
                tracing::warn!(reference = %f.reference, motif = %f.reason, alias, "droits : application non résolue, exclue de la lecture")
            }
        }
    }
    Ok((aliases, stacks.into_iter().collect()))
}

/// Chemins de dossiers du catalogue visibles pour `p`. `None` : modèle historique, aucun filtrage. Les objets non résolus sont
/// exclus et signalés par un warning d'administration (jamais dans la réponse).
pub(crate) async fn visible_paths(
    st: &Shared,
    a: &Access,
    p: Permission,
) -> Result<Option<BTreeSet<String>>, ApiError> {
    let Some(v) = a.visible(p) else {
        return Ok(None);
    };
    let catalog = st.queries.catalog().await?;
    let (paths, failures) = deployer_domain::access::visible_paths(&catalog, &v);
    for f in failures {
        tracing::warn!(reference = %f.reference, motif = %f.reason, "droits : objet non résolu, exclu des sections périmétrées");
    }
    Ok(Some(paths))
}

/// Permission de lecture de la section d'une permission (`x.operate` → `x.read`).
pub(crate) fn read_permission(p: Permission) -> Permission {
    let n = p.as_str();
    n.rsplit_once('.')
        .and_then(|(sec, _)| Permission::parse(&format!("{sec}.read")))
        .unwrap_or(p)
}

fn expired() -> ApiError {
    ApiError(
        StatusCode::UNAUTHORIZED,
        "droits_expires",
        "droits expirés, reconnexion requise".into(),
    )
}

/// Instantané construit depuis un jeton vérifié. Claim absent ou invalide : aucun droit, problème consigné pour l'administration.
pub(crate) fn access_from_token(ta: &TokenAccess) -> SessionAccess {
    let valid_until = Utc
        .timestamp_opt(ta.expires_at, 0)
        .single()
        .unwrap_or(DateTime::<Utc>::MIN_UTC);
    let (grants, parsed) = AccessGrants::from_claim(ta.claim.as_ref(), valid_until);
    let issues = match parsed {
        Ok(p) => p.issues.into_iter().map(|i| i.0).collect(),
        Err(e) => vec![format!("claim deployer_acces refusé : {e:?}")],
    };
    SessionAccess {
        grants,
        subject: ta.subject.clone(),
        refresh_token: ta.refresh_token.clone(),
        issues,
    }
}

/// Droits complets du développement local : tous les périmètres (`tous`) et tous les droits globaux, 8 h.
pub(crate) fn dev_access(subject: &str, now: DateTime<Utc>) -> SessionAccess {
    let scoped: BTreeSet<Permission> = Permission::ALL
        .into_iter()
        .filter(|p| p.reach() == Reach::Scoped)
        .collect();
    let global: BTreeSet<Permission> = Permission::ALL
        .into_iter()
        .filter(|p| p.reach() == Reach::Global)
        .collect();
    let groups = [
        GroupGrant {
            id: "dev-tous".into(),
            name: "dev".into(),
            scope: GrantScope::Scoped(Scope::All),
            permissions: scoped,
        },
        GroupGrant {
            id: "dev-global".into(),
            name: "dev".into(),
            scope: GrantScope::Global,
            permissions: global,
        },
    ];
    SessionAccess {
        grants: AccessGrants::from_groups(&groups, now + DEV_VALIDITY),
        subject: subject.into(),
        refresh_token: None,
        issues: vec![],
    }
}

impl FromRequestParts<Shared> for Access {
    type Rejection = ApiError;
    async fn from_request_parts(parts: &mut Parts, st: &Shared) -> Result<Self, ApiError> {
        let sid = cookie_value(
            parts
                .headers
                .get(header::COOKIE)
                .and_then(|v| v.to_str().ok()),
            COOKIE,
        )
        .ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "non_authentifie",
            "connexion requise".into(),
        ))?;
        let session = st.sessions.get(&sid).ok_or(ApiError(
            StatusCode::UNAUTHORIZED,
            "non_authentifie",
            "connexion requise".into(),
        ))?;
        let model = st.sessions.model();
        let now = Utc::now();
        if model == AccessModel::Historique {
            if session.role.is_none() {
                return Err(denied(
                    "aucun_role",
                    "votre compte n'appartient à aucun groupe autorisé",
                ));
            }
            return Ok(Access {
                session,
                model,
                grants: AccessGrants::none(now),
                now,
            });
        }
        let mut current = st.sessions.access_of(&sid);
        if current.as_ref().is_none_or(|a| !a.grants.is_fresh(now)) {
            current = renew(st, &sid, &session).await?;
        }
        let grants = current
            .map(|a| a.grants)
            .unwrap_or_else(|| AccessGrants::none(now));
        Ok(Access {
            session,
            model,
            grants,
            now,
        })
    }
}

/// Obtient un nouveau jeton (émis et recalculé par Keycloak) avec le jeton de renouvellement et en lit le claim ; le deployer n'interroge jamais Keycloak pour lire des groupes. Un seul renouvellement à la fois par processus : un jeton de renouvellement
/// tourné par Keycloak ne doit pas être rejoué par deux requêtes. Keycloak indisponible : erreur explicite, droits non prolongés.
async fn renew(
    st: &Shared,
    sid: &str,
    session: &Session,
) -> Result<Option<SessionAccess>, ApiError> {
    let _guard = st.sessions.refresh_lock().lock().await;
    let now = Utc::now();
    let current = st.sessions.access_of(sid);
    if let Some(a) = &current {
        if a.grants.is_fresh(now) {
            return Ok(current);
        }
    }
    let (Some(refresh), crate::auth::AuthMode::Oidc(client)) = (
        current.as_ref().and_then(|a| a.refresh_token.clone()),
        &st.auth,
    ) else {
        st.sessions.destroy(sid);
        return Err(expired());
    };
    match client
        .refresh_access(&refresh, &session.identity.subject)
        .await
    {
        Ok(ta) => {
            let access = access_from_token(&ta);
            for i in &access.issues {
                tracing::warn!(sujet = %session.identity.subject, "droits : {i}");
            }
            st.sessions.set_access(sid, access.clone());
            Ok(Some(access))
        }
        Err(OidcError::Unavailable(e)) => {
            tracing::error!(erreur = %e, "renouvellement des droits impossible : Keycloak indisponible");
            Err(ApiError(
                StatusCode::SERVICE_UNAVAILABLE,
                "keycloak_indisponible",
                "Keycloak est indisponible : vos droits ne peuvent pas être renouvelés (nouveau jeton impossible), réessayez plus tard.".into(),
            ))
        }
        Err(e) => {
            tracing::warn!(sujet = %session.identity.subject, erreur = %e, "renouvellement des droits refusé");
            st.sessions.destroy(sid);
            Err(expired())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    #[test]
    fn model_setting_is_strict() {
        let env = |v: Option<&'static str>| move |_: &str| v.map(String::from);
        assert_eq!(access_model(&env(None)), Ok(AccessModel::Historique));
        assert_eq!(
            access_model(&env(Some("historique"))),
            Ok(AccessModel::Historique)
        );
        assert_eq!(
            access_model(&env(Some("perimetres"))),
            Ok(AccessModel::Perimetres)
        );
        assert!(access_model(&env(Some("Perimetres"))).is_err());
        assert!(access_model(&env(Some("tous"))).is_err());
    }

    #[test]
    fn read_permission_of_each_action() {
        assert_eq!(
            read_permission(Permission::BackupsOperate),
            Permission::BackupsRead
        );
        assert_eq!(
            read_permission(Permission::KeycloakAdmin),
            Permission::KeycloakRead
        );
        assert_eq!(
            read_permission(Permission::DiagramRead),
            Permission::DiagramRead
        );
        assert_eq!(
            read_permission(Permission::AdminTraefik),
            Permission::AdminTraefik
        );
    }

    #[test]
    fn token_without_valid_claim_grants_nothing_and_logs_why() {
        let ta = TokenAccess {
            subject: "u".into(),
            claim: None,
            expires_at: (Utc::now() + Duration::minutes(5)).timestamp(),
            refresh_token: None,
        };
        let a = access_from_token(&ta);
        assert_eq!(a.issues.len(), 1);
        assert!(!a
            .grants
            .has_feature(Permission::ApplicationsRead, Utc::now()));
    }

    #[test]
    fn grants_expire_with_the_token() {
        let claim = serde_json::json!({"version":1,"groupes":[{"id":"a","groupe":"A","perimetre":"losc","roles":["applications.read"]}]});
        let mk = |exp: i64| {
            access_from_token(&TokenAccess {
                subject: "u".into(),
                claim: Some(claim.clone()),
                expires_at: exp,
                refresh_token: Some("r".into()),
            })
        };
        let now = Utc::now();
        let live = mk((now + Duration::minutes(1)).timestamp());
        assert!(live.grants.has_feature(Permission::ApplicationsRead, now));
        assert!(!live.grants.is_fresh(now + Duration::minutes(2)));
        let past = mk((now - Duration::seconds(1)).timestamp());
        assert!(!past.grants.is_fresh(now));
        assert_eq!(live.refresh_token.as_deref(), Some("r"));
    }

    #[test]
    fn dev_access_is_complete_but_bounded() {
        let now = Utc::now();
        let d = dev_access("dev", now);
        assert!(d.grants.has_feature(Permission::CronsOperate, now));
        assert!(d
            .grants
            .check_global(Permission::AccessManage, now)
            .is_allowed());
        assert!(!d.grants.is_fresh(now + Duration::hours(9)));
    }
}

/// Impact d'un alias de `ressources.yaml` : équipe Coolify du serveur + uuid, rattachés à une stack par les `.coolify.yaml`.
/// Alias inconnu, serveur sans équipe, liaison absente ou en conflit : non résolu (aucune action).
pub(crate) async fn alias_impact(st: &Shared, alias: &str) -> Result<Impact, ApiError> {
    let Some(service) = st.operations.deployments.as_ref() else {
        return Ok(Impact::Unresolved);
    };
    let cfg = service.config();
    let Some(res) = cfg.resources.get(alias) else {
        return Ok(Impact::Unresolved);
    };
    let catalog = st.queries.catalog().await?;
    match deployer_domain::access::Resolver::new(&catalog).coolify(&res.server, &res.uuid) {
        Ok(stack) => Ok(Impact::of([stack])),
        Err(f) => {
            tracing::warn!(reference = %f.reference, motif = %f.reason, alias, "droits : alias de ressource non résolu");
            Ok(Impact::Unresolved)
        }
    }
}
