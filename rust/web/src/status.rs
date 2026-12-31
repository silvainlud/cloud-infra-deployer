//! État Coolify des stacks pour le diagramme (`GET /api/diagram/status`), en lecture seule.
//!
//! Le diagramme s'affiche toujours : si Coolify est injoignable, les ressources concernées sont en
//! « état inconnu » et l'équipe figure dans `unreachable`.

use deployer_adapters::coolify_http::{HttpCoolify, StatusItem, StatusSnapshot};
use deployer_application::{CoolifyReader, InfraRepo};
use deployer_domain::domaines::{construire_vue, VueDomaines};
use deployer_domain::{Catalog, CoolifyKind};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Mutex;

/// Un rafraîchissement toutes les 30 s côté web, plusieurs onglets possibles : on lit Coolify au plus toutes les 10 s.
const CACHE_TTL: Duration = Duration::from_secs(10);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Running,
    Stopped,
    Degraded,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Health {
    Healthy,
    Unhealthy,
    Unknown,
}

/// `running:healthy`, `running:unhealthy`, `exited:unhealthy`, `degraded:unhealthy`, `starting`…
pub fn classify(raw: Option<&str>) -> (State, Health) {
    let Some(raw) = raw else {
        return (State::Unknown, Health::Unknown);
    };
    let (state, health) = raw.split_once(':').unwrap_or((raw, ""));
    let health = match health.trim() {
        "healthy" => Health::Healthy,
        "unhealthy" => Health::Unhealthy,
        _ => Health::Unknown,
    };
    let state = match state.trim() {
        "running" if health == Health::Unhealthy => State::Degraded,
        "running" => State::Running,
        "degraded" | "restarting" | "starting" => State::Degraded,
        "exited" | "stopped" | "paused" | "dead" | "removing" => State::Stopped,
        _ => State::Unknown,
    };
    (state, health)
}

#[derive(Debug, Clone, Serialize)]
pub struct ResourceStatus {
    /// Dossier du dépôt (`src/<chemin>`) auquel `.coolify.yaml` rattache la ressource.
    pub path: String,
    pub team: String,
    pub uuid: String,
    pub kind: String,
    pub name: String,
    pub state: State,
    pub health: Health,
    pub raw_status: Option<String>,
    pub updated_at: Option<String>,
    pub last_online_at: Option<String>,
    pub url: Option<String>,
    /// Domaines d'exposition configurés dans Coolify (URL sans port), vides si aucun ou si la lecture est non vérifiable.
    pub domains: Vec<String>,
    /// Routes (domaines Coolify) avec leur accès par route ; seul `domaines_lecture` dit si la liste est complète.
    pub exposures: Vec<Exposure>,
    /// `complete` : liste exhaustive (vide = aucun domaine configuré) ; `non_verifiable` : cause à afficher, jamais « aucun domaine ».
    pub domaines_lecture: deployer_domain::domaines::Lecture,
}

/// Accès d'une route d'après les labels du compose **déclaré** (pas l'état effectivement déployé).
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct AccesRoute {
    /// `connu` ou `inconnu` (association impossible ou non vérifiable : la route n'est jamais classée publique).
    pub etat: &'static str,
    pub cause: Option<String>,
    pub routeur: Option<String>,
    pub middlewares: Vec<String>,
    pub reseau: Option<deployer_domain::traefik::exposition::Reseau>,
    pub auth: Option<deployer_domain::traefik::exposition::Auth>,
    pub middlewares_inconnus: Vec<String>,
}

pub fn acces_route(
    r: &deployer_domain::domaines::Route,
    forward_auth: &std::collections::HashSet<String>,
    oidc_flux: bool,
) -> AccesRoute {
    match &r.acces {
        deployer_domain::domaines::Acces::Connu {
            routeur,
            middlewares,
        } => {
            let i = r.interpretation(forward_auth, oidc_flux);
            AccesRoute {
                etat: "connu",
                cause: None,
                routeur: routeur.clone(),
                middlewares: middlewares.clone(),
                reseau: Some(i.reseau),
                auth: Some(i.auth),
                middlewares_inconnus: i.inconnus,
            }
        }
        deployer_domain::domaines::Acces::Inconnu { cause } => AccesRoute {
            etat: "inconnu",
            cause: Some(cause.clone()),
            routeur: None,
            middlewares: vec![],
            reseau: None,
            auth: None,
            middlewares_inconnus: vec![],
        },
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Exposure {
    pub url: String,
    /// Port interne indiqué dans la configuration Coolify ; un port d'accès public n'est jamais déduit.
    pub port: Option<String>,
    /// Service Compose routé, seulement si Coolify l'identifie avec certitude.
    pub service: Option<String>,
    /// Toujours `coolify` : les domaines ne sont lus que dans Coolify.
    pub source: &'static str,
    pub acces: AccesRoute,
    /// Compose déclaré consulté pour l'accès.
    pub fichier: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagramStatus {
    pub generated_at: String,
    pub unreachable: BTreeMap<String, String>,
    pub resources: Vec<ResourceStatus>,
    /// Lecture des domaines : instant de lecture, équipes dont les domaines n'ont pas pu être lus et provenance de l'accès.
    pub domaines: DomainesInfo,
}

#[derive(Debug, Clone, Serialize, Default)]
pub struct DomainesInfo {
    pub lu_a: String,
    pub indisponibles: BTreeMap<String, String>,
    /// Révision du dépôt dont viennent les compose : l'accès est une configuration déclarée, pas une preuve du routage déployé.
    pub revision: Option<String>,
}

fn kind_name(k: CoolifyKind) -> &'static str {
    match k {
        CoolifyKind::Application => "application",
        CoolifyKind::Service => "service",
        CoolifyKind::Database => "database",
    }
}

/// Rattache les ressources lues dans Coolify aux dossiers du dépôt qui les déclarent (`.coolify.yaml`), avec les routes de la vue partagée.
pub fn map_status(
    catalog: &Catalog,
    snap: &StatusSnapshot,
    vue: &deployer_domain::domaines::VueDomaines,
    now: String,
) -> DiagramStatus {
    let by_key: BTreeMap<(&str, &str), &StatusItem> = snap
        .items
        .iter()
        .map(|i| ((i.team.as_str(), i.uuid.as_str()), i))
        .collect();
    let forward_auth: std::collections::HashSet<String> =
        vue.forward_auth.iter().cloned().collect();
    let mut seen = BTreeSet::new();
    let mut resources = vec![];
    for node in catalog.nodes.values() {
        let Some(link) = &node.link else { continue };
        if !seen.insert((node.path.clone(), link.coolify.clone(), link.uuid.clone())) {
            continue;
        }
        let found = by_key.get(&(link.coolify.as_str(), link.uuid.as_str()));
        let (state, health) = match found {
            Some(i) => classify(i.status.as_deref()),
            None => (State::Unknown, Health::Unknown),
        };
        let exposures: Vec<Exposure> = vue
            .routes
            .iter()
            .filter(|r| r.team == link.coolify && r.uuid == link.uuid)
            .map(|r| Exposure {
                url: r.exposition.url.clone(),
                port: r.exposition.port_interne.clone(),
                service: r.service.clone(),
                source: "coolify",
                acces: acces_route(r, &forward_auth, false),
                fichier: r.fichier.clone(),
            })
            .collect();
        let lecture = match vue
            .ressources
            .iter()
            .find(|e| e.team == link.coolify && e.uuid == link.uuid)
        {
            Some(e) => e.lecture.clone(),
            None => deployer_domain::domaines::Lecture::NonVerifiable(
                match vue.equipes_indisponibles.get(&link.coolify) {
                    Some(c) => format!("équipe Coolify « {} » non lue ({c})", link.coolify),
                    None => "ressource absente de la lecture des domaines Coolify".to_string(),
                },
            ),
        };
        let domains = exposures.iter().map(|e| e.url.clone()).collect();
        resources.push(ResourceStatus {
            path: node.path.clone(),
            team: link.coolify.clone(),
            uuid: link.uuid.clone(),
            kind: found
                .map(|i| kind_name(i.kind).to_string())
                .unwrap_or_else(|| link.kind.clone()),
            name: found
                .map(|i| i.name.clone())
                .unwrap_or_else(|| link.name.clone()),
            state,
            health,
            raw_status: found.and_then(|i| i.status.clone()),
            updated_at: found.and_then(|i| i.updated_at.clone()),
            last_online_at: found.and_then(|i| i.last_online_at.clone()),
            url: found.and_then(|i| i.url.clone()),
            domains,
            exposures,
            domaines_lecture: lecture,
        });
    }
    DiagramStatus {
        generated_at: now,
        unreachable: snap.unreachable.clone(),
        resources,
        domaines: DomainesInfo {
            lu_a: vue.lu_a.clone(),
            indisponibles: vue.equipes_indisponibles.clone(),
            revision: vue.revision.clone(),
        },
    }
}

/// Entrée du cache d'état : instant de lecture, révision du dépôt, état du diagramme, vue des domaines.
type CachedStatus = (Instant, Option<String>, DiagramStatus, VueDomaines);

pub struct StatusService {
    repo: Arc<dyn InfraRepo>,
    coolify: Arc<HttpCoolify>,
    cache: Mutex<Option<CachedStatus>>,
}

impl StatusService {
    pub fn new(repo: Arc<dyn InfraRepo>, coolify: Arc<HttpCoolify>) -> Self {
        Self {
            repo,
            coolify,
            cache: Mutex::new(None),
        }
    }

    /// Ne renvoie jamais d'erreur Coolify : elle est reportée dans `unreachable` / `domaines.indisponibles`. Seul le dépôt illisible échoue.
    pub async fn status(&self) -> Result<DiagramStatus, deployer_application::AppError> {
        Ok(self.lire().await?.0)
    }

    /// Vue partagée des domaines (même lecture, même cache que le statut) : page Traefik, sauvegardes, contrôles.
    pub async fn domaines(&self) -> Result<VueDomaines, deployer_application::AppError> {
        Ok(self.lire().await?.1)
    }

    async fn lire(&self) -> Result<(DiagramStatus, VueDomaines), deployer_application::AppError> {
        // Le verrou reste tenu pendant la lecture : des requêtes simultanées n'interrogent Coolify qu'une fois.
        let mut cache = self.cache.lock().await;
        // Le cache est invalidé dès que le clone lu change de révision (bascule du lien `current` de git-sync).
        let sha = self.repo.revision().await?.map(|r| r.sha);
        if let Some((at, cached_sha, s, v)) = cache.as_ref() {
            if at.elapsed() < CACHE_TTL && *cached_sha == sha {
                return Ok((s.clone(), v.clone()));
            }
        }
        let catalog = self.repo.catalog().await?;
        let teams = deployer_application::domaines::equipes(&catalog);
        let snap = self.coolify.snapshot(&teams).await;
        let composes = self.repo.routage_compose().await?;
        let inv = self.coolify.domaines(&teams).await;
        let vue = construire_vue(&catalog, &inv, &composes);
        let status = map_status(&catalog, &snap, &vue, chrono::Utc::now().to_rfc3339());
        *cache = Some((Instant::now(), sha, status.clone(), vue.clone()));
        Ok((status, vue))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use deployer_domain::{CoolifyLinkEntry, Node};

    #[test]
    fn classifies_coolify_statuses() {
        assert_eq!(
            classify(Some("running:healthy")),
            (State::Running, Health::Healthy)
        );
        assert_eq!(
            classify(Some("running:unknown")),
            (State::Running, Health::Unknown)
        );
        assert_eq!(classify(Some("running")), (State::Running, Health::Unknown));
        assert_eq!(
            classify(Some("running:unhealthy")),
            (State::Degraded, Health::Unhealthy)
        );
        assert_eq!(
            classify(Some("degraded:unhealthy")),
            (State::Degraded, Health::Unhealthy)
        );
        assert_eq!(
            classify(Some("exited:unhealthy")),
            (State::Stopped, Health::Unhealthy)
        );
        assert_eq!(classify(Some("exited")), (State::Stopped, Health::Unknown));
        assert_eq!(classify(Some("bizarre")), (State::Unknown, Health::Unknown));
        assert_eq!(classify(None), (State::Unknown, Health::Unknown));
    }

    fn node(path: &str, team: &str, uuid: &str) -> Node {
        Node {
            path: path.into(),
            server: path.split('/').next().unwrap().into(),
            has_compose: true,
            own_services: Default::default(),
            all_services: Default::default(),
            link: Some(CoolifyLinkEntry {
                coolify: team.into(),
                server: "data2".into(),
                uuid: uuid.into(),
                kind: "service".into(),
                name: "nom-du-lien".into(),
            }),
        }
    }

    fn item(team: &str, uuid: &str, status: &str) -> StatusItem {
        StatusItem {
            team: team.into(),
            uuid: uuid.into(),
            name: "immich".into(),
            kind: CoolifyKind::Service,
            status: Some(status.into()),
            updated_at: Some("2026-12-24T09:00:00Z".into()),
            last_online_at: None,
            url: Some("https://c/project/p/environment/e/service/u1".into()),
        }
    }

    #[test]
    fn maps_resources_to_repository_folders() {
        let mut catalog = Catalog::default();
        for (p, t, u) in [
            ("data2/immich", "data2", "u1"),
            ("data2/paperless", "data2", "u2"),
            ("project/hub", "project", "u3"),
        ] {
            catalog.nodes.insert(p.into(), node(p, t, u));
        }
        let mut snap = StatusSnapshot::default();
        snap.items.push(item("data2", "u1", "running:healthy"));
        // u2 est liée mais absente de Coolify ; l'équipe project est illisible.
        snap.unreachable
            .insert("project".into(), "GET /api/v1/applications : réseau".into());

        use deployer_domain::domaines::*;
        let inv = InventaireDomaines {
            ressources: vec![RessourceDomaines {
                team: "data2".into(),
                uuid: "u1".into(),
                name: "immich".into(),
                kind: CoolifyKind::Service,
                lecture: Lecture::Complete,
                domaines: vec![DomaineCoolify {
                    service: Some("immich-server".into()),
                    exposition: lire_exposition("https://immich.silvain.eu:2283").unwrap(),
                }],
            }],
            equipes_indisponibles: [("project".to_string(), "réseau".to_string())].into(),
            lu_a: "t".into(),
        };
        let vue = construire_vue(&catalog, &inv, &[]);
        let out = map_status(&catalog, &snap, &vue, "now".into());
        let get = |p: &str| out.resources.iter().find(|r| r.path == p).unwrap();
        assert_eq!(get("data2/immich").state, State::Running);
        assert_eq!(get("data2/immich").health, Health::Healthy);
        assert_eq!(get("data2/immich").name, "immich");
        assert_eq!(
            get("data2/immich").domains,
            vec!["https://immich.silvain.eu"]
        );
        let e = &get("data2/immich").exposures[0];
        assert_eq!(
            (e.port.as_deref(), e.service.as_deref(), e.source),
            (Some("2283"), Some("immich-server"), "coolify")
        );
        // pas de compose lu pour la stack : accès inconnu (jamais « public »), non un domaine absent
        assert_eq!(e.acces.etat, "inconnu");
        assert_eq!(get("data2/immich").domaines_lecture, Lecture::Complete);
        // équipe illisible : « non vérifiable », pas « aucun domaine »
        assert!(matches!(
            get("project/hub").domaines_lecture,
            Lecture::NonVerifiable(_)
        ));
        assert!(get("project/hub").exposures.is_empty());
        assert!(get("data2/immich").url.is_some());
        assert_eq!(get("data2/paperless").state, State::Unknown);
        assert_eq!(get("data2/paperless").name, "nom-du-lien");
        assert_eq!(get("project/hub").state, State::Unknown);
        assert!(out.unreachable.contains_key("project"));
    }
}
