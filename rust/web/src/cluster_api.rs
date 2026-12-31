//! Clusters redémarrables côté web : lectures (`GET /api/clusters…`) et admission des pipelines `cluster-*` (droits, mode d'écriture,
//! ré-authentification récente, confirmation forte). Les pipelines sont d'audience « interface » : l'écoute exposée à GitHub (8081) ne les
//! lance jamais. Spec `docs/rust/CLUSTERS-REDEMARRAGE.md` §4, §12 et §13.

use crate::access::Access;
use crate::auth::Session;
use crate::routes::{ApiError, Shared};
use axum::extract::{Path as CheminUrl, State};
use axum::http::{HeaderMap, StatusCode};
use axum::routing::get;
use axum::{Json, Router};
use deployer_adapters::clusters_fs::FsClusters;
use deployer_adapters::{
    HttpControles, HttpCoolifyCluster, HttpCoolifyDeployer, SqliteDb, SqliteKcAudit,
};
use deployer_application::cluster::{
    ClusterGithubPipeline, ClusterReadPipeline, ClusterRestartPipeline, ClusterService,
    ConfigCluster, Demande,
};
use deployer_application::keycloak::AuditStore;
use deployer_application::{PipelineRegistry, SystemClock};
use deployer_domain::access::{Impact, Permission};
use deployer_domain::cluster::{
    cle_env, Cluster, Exigence, ModeEcriture, PIPELINE_CLUSTER_REDEMARRAGE,
    PIPELINE_CLUSTER_REDEMARRAGE_GITHUB,
};
use deployer_domain::keycloak::DOMAINE_CLUSTER;
use deployer_domain::{Action, RunStatus};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

type EnvLookup = Arc<dyn Fn(&str) -> Option<String> + Send + Sync>;

pub struct ClusterWeb {
    pub service: Arc<ClusterService>,
    pub audit: Arc<dyn AuditStore>,
    /// Groupes que le deployer reconnaît comme administrateurs (opérateurs du deployer, administrateurs Keycloak) : un nom de groupe
    /// écrit dans une définition du dépôt ne suffit jamais à lui seul à accorder un droit.
    pub reconnus: Vec<String>,
    env: EnvLookup,
    pub reauth: std::time::Duration,
}

fn liste(v: Option<String>) -> Vec<String> {
    v.unwrap_or_default()
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

fn mode(v: Option<&str>, nom: &str) -> Result<Option<ModeEcriture>, String> {
    match v.map(|s| s.trim().to_lowercase()).as_deref() {
        None | Some("") => Ok(None),
        Some("lecture") => Ok(Some(ModeEcriture::Lecture)),
        Some("off") => Ok(Some(ModeEcriture::Off)),
        Some("ecriture") | Some("écriture") => Ok(Some(ModeEcriture::Ecriture)),
        Some(autre) => Err(format!(
            "{nom} invalide : {autre:?} (off, lecture ou ecriture attendu)"
        )),
    }
}

/// Monte la fonctionnalité depuis l'environnement : `DEPLOYER_CLUSTER_MODE` (off|lecture|ecriture, défaut lecture) et
/// `DEPLOYER_CLUSTER_<NOM>_MODE`, `DEPLOYER_CLUSTER_<NOM>_ADMIN_GROUPS`, `DEPLOYER_CLUSTER_SONDES_HOTES`, `DEPLOYER_REAUTH_MINUTES`
/// (défaut : `DEPLOYER_KEYCLOAK_REAUTH_MINUTES`, sinon 10), jetons `COOLIFY_<NOM>_URL` / `_TOKEN`. `variables` : environnement complet
/// (pour retrouver les surcharges par cluster).
pub fn build(
    infra_dir: &Path,
    db: SqliteDb,
    env: EnvLookup,
    variables: Vec<(String, String)>,
    reconnus: Vec<String>,
) -> Result<Arc<ClusterWeb>, String> {
    let global = mode(
        env("DEPLOYER_CLUSTER_MODE").as_deref(),
        "DEPLOYER_CLUSTER_MODE",
    )?
    .unwrap_or(ModeEcriture::Lecture);
    let mut modes = BTreeMap::new();
    for (k, v) in &variables {
        if let Some(nom) = k
            .strip_prefix("DEPLOYER_CLUSTER_")
            .and_then(|r| r.strip_suffix("_MODE"))
        {
            if let Some(m) = mode(Some(v), k)? {
                modes.insert(nom.to_string(), m);
            }
        }
    }
    let hotes = liste(env("DEPLOYER_CLUSTER_SONDES_HOTES"));
    // Un client Coolify par équipe configurée (jeton de l'équipe concernée).
    let mut equipes: BTreeMap<String, Arc<HttpCoolifyDeployer>> = BTreeMap::new();
    for (k, _) in &variables {
        let Some(t) = k
            .strip_prefix("COOLIFY_")
            .and_then(|r| r.strip_suffix("_URL"))
        else {
            continue;
        };
        if t.ends_with("_PUBLIC") {
            continue;
        }
        if let (Some(u), Some(tok)) = (
            env(&format!("COOLIFY_{t}_URL")),
            env(&format!("COOLIFY_{t}_TOKEN")),
        ) {
            // La liaison porte le nom d'équipe tel qu'écrit dans `.coolify.yaml` (casse d'origine) : les deux graphies sont indexées.
            let c = Arc::new(HttpCoolifyDeployer::new(
                &u,
                &tok,
                deployer_adapters::coolify_deployer::DEFAULT_ENVS_PATH,
            ));
            equipes.insert(t.to_string(), c.clone());
            equipes.insert(t.to_lowercase(), c);
        }
    }
    let audit: Arc<dyn AuditStore> = Arc::new(SqliteKcAudit::new(db.clone()));
    let service = ClusterService::new(
        Arc::new(FsClusters::new(infra_dir, hotes.clone())),
        Arc::new(HttpCoolifyCluster::new(equipes)),
        Arc::new(HttpControles::new(hotes)),
        audit.clone(),
        Arc::new(deployer_adapters::SqliteRunStore::new(db)),
        Arc::new(SystemClock),
        ConfigCluster {
            mode: global,
            modes,
        },
    );
    let minutes = |k: &str| {
        env(k)
            .and_then(|v| v.trim().parse::<u64>().ok())
            .filter(|m| *m > 0)
    };
    let reauth = std::time::Duration::from_secs(
        60 * minutes("DEPLOYER_REAUTH_MINUTES")
            .or_else(|| minutes("DEPLOYER_KEYCLOAK_REAUTH_MINUTES"))
            .unwrap_or(10),
    );
    Ok(Arc::new(ClusterWeb {
        service,
        audit,
        reconnus,
        env,
        reauth,
    }))
}

pub fn register(registry: PipelineRegistry, c: &ClusterWeb) -> PipelineRegistry {
    registry
        .with(Arc::new(ClusterReadPipeline {
            service: c.service.clone(),
        }))
        .with(Arc::new(ClusterRestartPipeline {
            service: c.service.clone(),
        }))
        .with(Arc::new(ClusterGithubPipeline::new(c.service.clone())))
}

fn actif(st: &Shared) -> Result<&Arc<ClusterWeb>, ApiError> {
    st.operations.clusters.as_ref().ok_or(ApiError(
        StatusCode::NOT_FOUND,
        "clusters_inactif",
        "le redémarrage de clusters n'est pas monté sur ce service".into(),
    ))
}

impl ClusterWeb {
    pub fn new(
        service: Arc<ClusterService>,
        audit: Arc<dyn AuditStore>,
        reconnus: Vec<String>,
        env: EnvLookup,
        reauth: std::time::Duration,
    ) -> Self {
        Self {
            service,
            audit,
            reconnus,
            env,
            reauth,
        }
    }

    /// Groupes reconnus pour ce cluster : ceux du deployer, plus `DEPLOYER_CLUSTER_<NOM>_ADMIN_GROUPS` (réglé dans Coolify).
    fn groupes_reconnus(&self, cluster: &str) -> Vec<String> {
        let mut v = self.reconnus.clone();
        v.extend(liste((self.env)(&format!(
            "DEPLOYER_CLUSTER_{}_ADMIN_GROUPS",
            cle_env(cluster)
        ))));
        v
    }

    fn dans(s: &Session, groupes: &[String]) -> bool {
        s.identity.groups.iter().any(|g| {
            groupes
                .iter()
                .any(|x| x.trim_start_matches('/') == g.trim_start_matches('/'))
        })
    }

    /// Administrateur d'un cluster : membre d'un groupe que la définition nomme (`droits.lancer`) **et** que le deployer reconnaît.
    pub fn peut_lancer(&self, st: &Shared, s: &Session, def: &Cluster) -> bool {
        if matches!(st.auth, crate::auth::AuthMode::Dev(_)) {
            return true;
        }
        let ok = def.groupes_lancer_reconnus(&self.groupes_reconnus(&def.cluster));
        Self::dans(s, &ok.into_iter().cloned().collect::<Vec<_>>())
    }

    /// Administrateur d'au moins un cluster possible (avant même de connaître la définition visée).
    fn est_administrateur(&self, st: &Shared, s: &Session) -> bool {
        if matches!(st.auth, crate::auth::AuthMode::Dev(_)) {
            return true;
        }
        let mut tous = self.reconnus.clone();
        for c in self.service.definitions().clusters.keys() {
            tous.extend(self.groupes_reconnus(c));
        }
        Self::dans(s, &tous)
    }
}

/// Admission d'une tâche `cluster-*` (appelée par `POST /api/tasks` avant le répartiteur) : rôle, mode d'écriture, ré-authentification
/// récente, confirmation forte. Les entrées sont ensuite validées par la pipeline elle-même (422).
pub(crate) async fn admettre(
    st: &Shared,
    s: &Session,
    headers: &HeaderMap,
    pipeline: &str,
    params: &Value,
    exigence: Exigence,
) -> Result<(), ApiError> {
    if !s.role.is_some_and(|r| r.allows(Action::View)) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "role_insuffisant",
            "le rôle lecteur est requis".into(),
        ));
    }
    admettre_gardes(st, s, headers, pipeline, params, exigence, false).await
}

/// Modèle périmétré : la permission `clusters.operate` (ou `clusters.read` pour la lecture) est exigée sur **toutes** les stacks des
/// ressources du cluster visé, **en plus** de tous les gardes propres au cluster (groupes de la définition reconnus par le deployer,
/// mode d'écriture, ré-authentification, confirmation forte, exclusions). Cluster inconnu ou impact non résolu : refus.
pub(crate) async fn admettre_perimetres(
    st: &Shared,
    a: &Access,
    headers: &HeaderMap,
    pipeline: &str,
    params: &Value,
    exigence: Exigence,
) -> Result<Option<Vec<String>>, ApiError> {
    let cw = actif(st)?;
    let nom = params
        .get("cluster")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let refus = || {
        ApiError(
            StatusCode::FORBIDDEN,
            "droit_manquant",
            "l'opération affecte des périmètres pour lesquels vous n'avez pas ce droit, ou son impact est indéterminé".into(),
        )
    };
    let Some(def) = cw.service.definition(nom) else {
        return Err(refus());
    };
    let permission = if exigence == Exigence::Lecteur {
        Permission::ClustersRead
    } else {
        Permission::ClustersOperate
    };
    let impact = impact_du_cluster(st, &def).await?;
    a.require_action(permission, &impact, Action::LaunchPipeline)?;
    // Les droits viennent des permissions (vérifiées ci-dessus sur l'impact) : plus de groupes de la définition en modèle périmétré.
    admettre_gardes(st, &a.session, headers, pipeline, params, exigence, true).await?;
    Ok(impact
        .stacks()
        .map(|s| s.iter().map(|n| n.as_str().to_string()).collect()))
}

async fn admettre_gardes(
    st: &Shared,
    s: &Session,
    headers: &HeaderMap,
    pipeline: &str,
    params: &Value,
    exigence: Exigence,
    perimetres: bool,
) -> Result<(), ApiError> {
    let cw = actif(st)?;
    if exigence == Exigence::Lecteur {
        return Ok(());
    }
    let refus = |c: &'static str, m: String| ApiError(StatusCode::FORBIDDEN, c, m);
    if !perimetres && !cw.est_administrateur(st, s) {
        return Err(refus(
            "role_cluster_insuffisant",
            "le rôle administrateur du cluster est requis".into(),
        ));
    }
    let nom = params
        .get("cluster")
        .and_then(Value::as_str)
        .unwrap_or_default();
    // Cluster inconnu : la validation de la pipeline répond 422.
    let Some(def) = cw.service.definition(nom) else {
        return Ok(());
    };
    if !perimetres && !cw.peut_lancer(st, s, &def) {
        return Err(refus(
            "role_cluster_insuffisant",
            "le rôle administrateur de ce cluster est requis (groupe de la définition, reconnu par le deployer)".into(),
        ));
    }
    if pipeline != PIPELINE_CLUSTER_REDEMARRAGE {
        return Ok(());
    }
    let apercu = params.get("apercu").and_then(Value::as_bool) == Some(true);
    match cw.service.config().mode_de(nom) {
        ModeEcriture::Off => {
            return Err(refus("mode_off", "les clusters sont désactivés sur ce service".into()))
        }
        ModeEcriture::Lecture if !apercu => {
            return Err(refus(
                "mode_lecture",
                "mode lecture : l'état et l'aperçu fonctionnent, le redémarrage est refusé (DEPLOYER_CLUSTER_MODE=ecriture)".into(),
            ))
        }
        _ => {}
    }
    if apercu || matches!(st.auth, crate::auth::AuthMode::Dev(_)) {
        return Ok(());
    }
    // Ré-authentification récente : plancher du deployer, même si la définition est plus lâche.
    let age = crate::auth::cookie_value(
        headers
            .get(axum::http::header::COOKIE)
            .and_then(|v| v.to_str().ok()),
        crate::auth::COOKIE,
    )
    .and_then(|id| st.sessions.age(&id));
    if !age.is_some_and(|a| a <= cw.reauth) {
        return Err(refus(
            "validation_supplementaire_requise",
            format!(
                "action sensible : reconnectez-vous (connexion de moins de {} minutes requise)",
                cw.reauth.as_secs() / 60
            ),
        ));
    }
    // Validation supplémentaire : seuil quotidien dépassé ou ressource à impact incluse.
    if let Ok(d) = Demande::depuis(params) {
        if cw.service.confirmation_forte_requise(&d).await
            && params.get("confirmation_forte").and_then(Value::as_bool) != Some(true)
        {
            return Err(refus(
                "confirmation_forte_requise",
                "seuil d'opérations du jour atteint ou ressource à impact incluse : confirmation forte requise".into(),
            ));
        }
    }
    Ok(())
}

pub fn routes() -> Router<Shared> {
    Router::new()
        .route("/api/clusters", get(liste_clusters))
        .route("/api/clusters/audit", get(audit))
        .route("/api/clusters/{nom}", get(un_cluster))
}

fn resume_definition(c: &Cluster) -> Value {
    json!({
        "cluster": c.cluster, "titre": c.titre, "strategie": c.strategie,
        "max_indisponibles": c.max_indisponibles, "dependance_du_deployer": c.dependance_du_deployer,
        "droits": c.droits, "exclusions": c.exclusions, "ordre": c.ordre,
        "membres": c.membres.iter().map(|(id, m)| (id.clone(), json!({
            "titre": m.titre, "hote": m.hote,
            "ressources": m.ressources,
            "controles": m.controles.iter().map(|x| x.libelle()).collect::<Vec<_>>(),
        }))).collect::<BTreeMap<_, _>>(),
        "groupes_optionnels": c.groupes_optionnels,
        "groupe": c.groupe.as_ref().map(|g| g.controle.libelle()),
        "delais": c.delais, "seuils": c.seuils,
        "compatibilite": c.compatibilite,
    })
}

/// Stacks principales touchées par un cluster : toutes les ressources de tous ses membres (groupes optionnels compris : on ne
/// déduit rien de ce qu'une opération inclura). Une ressource non résolue rend l'impact non résolu, donc invisible.
pub(crate) async fn impact_du_cluster(st: &Shared, def: &Cluster) -> Result<Impact, ApiError> {
    let catalog = st.queries.catalog().await?;
    let refs: Vec<&str> = def
        .membres
        .values()
        .flat_map(|m| m.ressources.iter().map(|r| r.stack.as_str()))
        .collect();
    let (impact, failures) = deployer_domain::access::Resolver::new(&catalog).impact(refs);
    for f in failures {
        tracing::warn!(reference = %f.reference, motif = %f.reason, cluster = %def.cluster, "droits : ressource de cluster non résolue");
    }
    Ok(impact)
}

/// Éligibilité au lancement (bouton actif) : mêmes vérifications que l'admission. Modèle périmétré : `clusters.operate` sur toutes les
/// stacks des membres (résolues), raison précise sinon ; modèle historique : groupes de la définition. Le mode d'écriture est affiché à part.
async fn eligibilite(
    st: &Shared,
    a: &Access,
    c: &Cluster,
) -> Result<(bool, Option<String>), ApiError> {
    if a.model() != crate::auth::AccessModel::Perimetres {
        let cw = actif(st)?;
        let ok = cw.peut_lancer(st, &a.session, c);
        return Ok((
            ok,
            (!ok).then(|| "Réservé aux administrateurs de ce cluster.".to_string()),
        ));
    }
    let impact = impact_du_cluster(st, c).await?;
    Ok(
        match a.require_action(Permission::ClustersOperate, &impact, Action::LaunchPipeline) {
            Ok(()) => (true, None),
            Err(e) => (false, Some(e.2)),
        },
    )
}

async fn liste_clusters(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    a.require_feature(Permission::ClustersRead, Action::View)?;
    let cw = actif(&st)?;
    let lus = cw.service.rafraichir().await;
    let perimetres = a.model() == crate::auth::AccessModel::Perimetres;
    let mut visibles = Vec::new();
    for c in lus.clusters.values() {
        if perimetres
            && !a.allows_impact(Permission::ClustersRead, &impact_du_cluster(&st, c).await?)
        {
            continue;
        }
        visibles.push(c);
    }
    let mut eligibles = BTreeMap::new();
    for c in &visibles {
        eligibles.insert(c.cluster.clone(), eligibilite(&st, &a, c).await?);
    }
    let clusters: Vec<Value> = visibles
        .into_iter()
        .map(|c| {
            let d = cw.service.dernier(&c.cluster);
            json!({
                "cluster": c.cluster, "titre": c.titre,
                "membres": c.membres.iter().map(|(k, m)| json!({"id": k, "titre": m.titre})).collect::<Vec<_>>(),
                "dependance_du_deployer": c.dependance_du_deployer,
                "mode_ecriture": cw.service.config().mode_de(&c.cluster),
                "peut_lancer": eligibles[&c.cluster].0, "raison_refus": eligibles[&c.cluster].1,
                "en_operation": cw.service.en_operation(&c.cluster),
                "lecture_en_echec": cw.service.lecture_en_echec(&c.cluster),
                "etat": d,
            })
        })
        .collect();
    Ok(Json(json!({
        "mode": cw.service.config().mode,
        "problemes": lus.problemes,
        "clusters": clusters,
    })))
}

async fn un_cluster(
    State(st): State<Shared>,
    a: Access,
    CheminUrl(nom): CheminUrl<String>,
) -> Result<Json<Value>, ApiError> {
    a.require_feature(Permission::ClustersRead, Action::View)?;
    let cw = actif(&st)?;
    let lus = cw.service.rafraichir().await;
    let perimetres = a.model() == crate::auth::AccessModel::Perimetres;
    let introuvable = || {
        if perimetres {
            // Hors périmètre ou inexistant : même réponse, rien n'est révélé.
            ApiError(StatusCode::NOT_FOUND, "introuvable", "introuvable".into())
        } else {
            ApiError(
                StatusCode::NOT_FOUND,
                "cluster_inconnu",
                format!("cluster {nom} inconnu"),
            )
        }
    };
    let Some(def) = lus.clusters.get(&nom) else {
        return Err(introuvable());
    };
    if perimetres
        && !a.allows_impact(
            Permission::ClustersRead,
            &impact_du_cluster(&st, def).await?,
        )
    {
        return Err(introuvable());
    }
    let runs = st.runs.list(300).await.unwrap_or_default();
    let derniers: Vec<Value> = runs
        .iter()
        .filter(|r| {
            matches!(r.pipeline.as_str(), PIPELINE_CLUSTER_REDEMARRAGE | PIPELINE_CLUSTER_REDEMARRAGE_GITHUB)
                && r.params.get("cluster").and_then(Value::as_str) == Some(nom.as_str())
        })
        .take(10)
        .map(|r| {
            json!({
                "id": r.id, "statut": r.status, "mode": r.params.get("mode").and_then(Value::as_str).unwrap_or("redemarrer"),
                "apercu": r.params.get("apercu").and_then(Value::as_bool).unwrap_or(false),
                "debut": r.started_at, "fin": r.finished_at, "acteur": r.trigger.actor,
                "resume": r.report.as_ref().map(|x| x.summary.clone()),
                "reprenable": matches!(r.status, RunStatus::Failed | RunStatus::Interrupted),
            })
        })
        .collect();
    // Liens Coolify : adresse PUBLIQUE de l'équipe (`COOLIFY_<ÉQUIPE>_PUBLIC_URL`) seulement ; sans elle, pas de lien (l'adresse de l'API
    // peut être interne et injoignable depuis le navigateur). La route d'une ressource n'est pas déductible sans ses identifiants de
    // projet et d'environnement : le lien ouvre l'instance Coolify de l'équipe.
    let liens: BTreeMap<String, String> = st
        .operations
        .links
        .as_ref()
        .map(|l| {
            l.coolify
                .iter()
                .filter_map(|(equipe, _)| {
                    let u = (cw.env)(&format!("COOLIFY_{equipe}_PUBLIC_URL"))?;
                    crate::run_links::origin(&u).map(|o| (equipe.clone(), o))
                })
                .collect()
        })
        .unwrap_or_default();
    // Chaque ressource de la définition, avec sa liaison (équipe, uuid, type) et son lien : relie groupes et ressources sans lire Coolify.
    let liaisons = cw.service.liaisons(&nom).await;
    let mut ressources = BTreeMap::new();
    for (mid, m) in &def.membres {
        for r in &m.ressources {
            let l = liaisons.get(&r.stack);
            let equipe = l.map(|l| l.equipe.to_uppercase());
            let equipe = equipe.map(|e| {
                if e == "PROJET" {
                    "PROJECT".to_string()
                } else {
                    e
                }
            });
            let lien = equipe.as_ref().and_then(|e| liens.get(e)).cloned();
            // Trois cas distincts : lien disponible, ressource absente de la liaison (clé et fichier attendus), URL publique Coolify non configurée.
            let (code, motif, variable) = match (&l, &equipe, &lien) {
                (None, _, _) => (
                    Some("sans_liaison"),
                    Some(format!(
                        "ressource « {} » absente de la liaison Coolify : attendue dans {}",
                        r.stack,
                        deployer_adapters::clusters_fs::liaison_attendue(&r.stack)
                    )),
                    None,
                ),
                (_, Some(e), None) => (
                    Some("url_publique"),
                    Some(format!(
                        "URL publique de Coolify non configurée pour l'équipe {} : définir COOLIFY_{e}_PUBLIC_URL",
                        e.to_lowercase()
                    )),
                    Some(format!("COOLIFY_{e}_PUBLIC_URL")),
                ),
                _ => (None, None, None),
            };
            ressources.insert(
                r.stack.clone(),
                json!({
                    "membre": mid, "serveur": r.stack.split('/').next().unwrap_or(""),
                    "uuid": l.map(|l| l.uuid.clone()), "equipe": equipe, "type": l.map(|l| l.kind.clone()),
                    "lien": lien, "motif_code": code, "motif_sans_lien": motif, "variable_url": variable,
                }),
            );
        }
    }
    let eligible = eligibilite(&st, &a, def).await?;
    Ok(Json(json!({
        "definition": resume_definition(def),
        "etat": cw.service.dernier(&nom),
        "mode_ecriture": cw.service.config().mode_de(&nom),
        "peut_lancer": eligible.0, "raison_refus": eligible.1,
        "en_operation": cw.service.en_operation(&nom),
        "lecture_en_echec": cw.service.lecture_en_echec(&nom),
        "surveillance": cw.service.surveillance(&nom),
        "derniers": derniers,
        "liens_coolify": liens,
        "ressources": ressources,
    })))
}

/// Journal d'audit du domaine « cluster » : réservé à l'administrateur ; indique aussi si la chaîne de hachage est intacte.
async fn audit(State(st): State<Shared>, a: Access) -> Result<Json<Value>, ApiError> {
    let s = a.session.clone();
    let cw = actif(&st)?;
    if a.model() == crate::auth::AccessModel::Perimetres {
        // Journal transversal à tous les clusters : droit global d'administration des pipelines.
        a.require_global(Permission::AdminPipelines, Action::View)?;
    } else if !cw.est_administrateur(&st, &s) {
        return Err(ApiError(
            StatusCode::FORBIDDEN,
            "role_cluster_insuffisant",
            "le rôle administrateur est requis pour lire l'audit".into(),
        ));
    }
    let entrees: Vec<_> = cw
        .audit
        .dernieres(500)?
        .into_iter()
        .filter(|e| e.entree.domaine == DOMAINE_CLUSTER)
        .take(200)
        .collect();
    let chaine = match cw.audit.verifier()? {
        Ok(()) => json!({"intacte": true}),
        Err(id) => json!({"intacte": false, "premiere_alteree": id}),
    };
    Ok(Json(json!({"entrees": entrees, "chaine": chaine})))
}
