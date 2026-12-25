//! État Coolify des stacks pour le diagramme (`GET /api/diagram/status`), en lecture seule.
//!
//! Le diagramme s'affiche toujours : si Coolify est injoignable, les ressources concernées sont en
//! « état inconnu » et l'équipe figure dans `unreachable`.

use deployer_adapters::coolify_http::{HttpCoolify, StatusItem, StatusSnapshot};
use deployer_application::InfraRepo;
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
    /// Domaines d'exposition (`fqdn` Coolify), vides si Coolify n'en renvoie pas.
    pub domains: Vec<String>,
    /// Domaines d'exposition fusionnés : Coolify (`fqdn`) en priorité, sinon `endpoint.md`.
    pub exposures: Vec<Exposure>,
    /// Middlewares Traefik documentés dans `endpoint.md` (vide si le fichier n'existe pas).
    pub middlewares: Vec<String>,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Exposure {
    pub url: String,
    pub port: Option<String>,
    /// Service Docker routé (colonne « Service » de l'endpoint.md) ; inconnu pour les domaines venant de Coolify.
    pub service: Option<String>,
    /// `coolify` ou `endpoint.md`.
    pub source: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiagramStatus {
    pub generated_at: String,
    pub unreachable: BTreeMap<String, String>,
    pub resources: Vec<ResourceStatus>,
}

fn kind_name(k: CoolifyKind) -> &'static str {
    match k {
        CoolifyKind::Application => "application",
        CoolifyKind::Service => "service",
        CoolifyKind::Database => "database",
    }
}

/// Rattache les ressources lues dans Coolify aux dossiers du dépôt qui les déclarent (`.coolify.yaml`).
pub fn map_status(catalog: &Catalog, snap: &StatusSnapshot, now: String) -> DiagramStatus {
    map_status_with(catalog, snap, now, None)
}

/// Comme `map_status`, avec un repli sur les `endpoint.md` du dépôt (`racine`) pour les domaines.
pub fn map_status_with(
    catalog: &Catalog,
    snap: &StatusSnapshot,
    now: String,
    racine: Option<&std::path::Path>,
) -> DiagramStatus {
    let by_key: BTreeMap<(&str, &str), &StatusItem> = snap
        .items
        .iter()
        .map(|i| ((i.team.as_str(), i.uuid.as_str()), i))
        .collect();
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
        let domains: Vec<String> = found.map(|i| i.domains.clone()).unwrap_or_default();
        let doc = racine.and_then(|r| crate::endpoints::read_endpoint(r, &node.path));
        let middlewares = doc
            .as_ref()
            .map(|d| d.middlewares.clone())
            .unwrap_or_default();
        let exposures = if !domains.is_empty() {
            domains
                .iter()
                .map(|d| {
                    let (url, port) = crate::endpoints::split_url_port(d);
                    Exposure {
                        url,
                        port,
                        service: None,
                        source: "coolify",
                    }
                })
                .collect()
        } else {
            doc.map(|d| {
                d.domains
                    .into_iter()
                    .map(|x| Exposure {
                        url: x.url,
                        port: x.port,
                        service: Some(x.service),
                        source: "endpoint.md",
                    })
                    .collect()
            })
            .unwrap_or_default()
        };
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
            middlewares,
        });
    }
    DiagramStatus {
        generated_at: now,
        unreachable: snap.unreachable.clone(),
        resources,
    }
}

pub struct StatusService {
    repo: Arc<dyn InfraRepo>,
    coolify: Arc<HttpCoolify>,
    cache: Mutex<Option<(Instant, Option<String>, DiagramStatus)>>,
    endpoints_root: Option<std::path::PathBuf>,
}

impl StatusService {
    pub fn new(repo: Arc<dyn InfraRepo>, coolify: Arc<HttpCoolify>) -> Self {
        Self {
            repo,
            coolify,
            cache: Mutex::new(None),
            endpoints_root: None,
        }
    }

    /// Racine du dépôt cloud-infra : active le repli sur les `endpoint.md`.
    pub fn with_endpoints_root(mut self, root: impl Into<std::path::PathBuf>) -> Self {
        self.endpoints_root = Some(root.into());
        self
    }

    /// Ne renvoie jamais d'erreur Coolify : elle est reportée dans `unreachable`. Seul le dépôt illisible échoue.
    pub async fn status(&self) -> Result<DiagramStatus, deployer_application::AppError> {
        // Le verrou reste tenu pendant la lecture : des requêtes simultanées n'interrogent Coolify qu'une fois.
        let mut cache = self.cache.lock().await;
        // Le cache est invalidé dès que le clone lu change de révision (bascule du lien `current` de git-sync).
        let sha = self.repo.revision().await?.map(|r| r.sha);
        if let Some((at, cached_sha, s)) = cache.as_ref() {
            if at.elapsed() < CACHE_TTL && *cached_sha == sha {
                return Ok(s.clone());
            }
        }
        let catalog = self.repo.catalog().await?;
        let teams: Vec<String> = catalog
            .nodes
            .values()
            .filter_map(|n| n.link.as_ref())
            .map(|l| l.coolify.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let snap = self.coolify.snapshot(&teams).await;
        let status = map_status_with(
            &catalog,
            &snap,
            chrono::Utc::now().to_rfc3339(),
            self.endpoints_root.as_deref(),
        );
        *cache = Some((Instant::now(), sha, status.clone()));
        Ok(status)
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
            domains: vec!["https://immich.silvain.eu:2283".into()],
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

        let out = map_status(&catalog, &snap, "now".into());
        let get = |p: &str| out.resources.iter().find(|r| r.path == p).unwrap();
        assert_eq!(get("data2/immich").state, State::Running);
        assert_eq!(get("data2/immich").health, Health::Healthy);
        assert_eq!(get("data2/immich").name, "immich");
        assert_eq!(
            get("data2/immich").domains,
            vec!["https://immich.silvain.eu:2283"]
        );
        assert!(get("data2/immich").url.is_some());
        assert_eq!(get("data2/paperless").state, State::Unknown);
        assert_eq!(get("data2/paperless").name, "nom-du-lien");
        assert_eq!(get("project/hub").state, State::Unknown);
        assert!(out.unreachable.contains_key("project"));
    }
}
