//! Client HTTP Coolify en lecture seule (GET uniquement). Le jeton n'est jamais journalisé.

use async_trait::async_trait;
use deployer_application::CoolifyReader;
use deployer_domain::coolify_link::{Named, Observed, ObservedInventory};
use deployer_domain::domaines::{
    lire_exposition, DomaineCoolify, InventaireDomaines, Lecture, RessourceDomaines,
};
use deployer_domain::{CoolifyInventory, CoolifyKind, CoolifyResource};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone)]
pub struct TeamAccess {
    /// Adresse utilisée par le deployer pour appeler l'API (VPN, réseau Docker…).
    pub base: String,
    /// Adresse publique, celle que l'utilisateur ouvre dans son navigateur (liens de l'interface). Même valeur que `base` si non configurée.
    pub public: String,
    pub token: String,
}

/// Clé (équipe, type) → lecture et instant de lecture.
type ObservedCache = BTreeMap<(String, &'static str), (std::time::Instant, Vec<Observed>)>;

pub struct HttpCoolify {
    teams: BTreeMap<String, TeamAccess>,
    http: reqwest::Client,
    /// Lecture détaillée par équipe, gardée quelques secondes : la page lance plusieurs lectures à la fois et Coolify limite le débit (429).
    observed_cache: tokio::sync::Mutex<ObservedCache>,
    /// Domaines par équipe, gardés `DOMAINS_TTL` : jamais resservis au-delà (un résultat périmé ne prouve rien) ni conservés après un échec.
    domains_cache:
        tokio::sync::Mutex<BTreeMap<String, (std::time::Instant, Vec<RessourceDomaines>)>>,
    /// Attente de base avant de réessayer après un 429 (doublée à chaque essai, avec un peu de gigue).
    retry_base: Duration,
}

const OBSERVED_TTL: Duration = Duration::from_secs(30);
const DOMAINS_TTL: Duration = Duration::from_secs(20);

#[derive(Deserialize)]
struct Item {
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    updated_at: Option<String>,
    #[serde(default)]
    last_online_at: Option<String>,
    #[serde(default)]
    environment_id: Option<i64>,
    /// Domaines des applications (séparés par des virgules) ; absent pour les services et bases.
    #[serde(default)]
    fqdn: Option<String>,
    /// Applications Git : dossier de base et emplacement du compose (contrôle des `.coolify.yaml`).
    #[serde(default)]
    base_directory: Option<String>,
    #[serde(default)]
    docker_compose_location: Option<String>,
    /// Forme variable selon le type de ressource : lue de façon tolérante (`server.name` ou `destination.server.name`).
    #[serde(default)]
    server: Option<serde_json::Value>,
    #[serde(default)]
    destination: Option<serde_json::Value>,
}

impl Item {
    fn server_name(&self) -> Option<String> {
        let name = |v: &serde_json::Value| v.get("name").and_then(|n| n.as_str()).map(String::from);
        self.server
            .as_ref()
            .and_then(name)
            .or_else(|| self.destination.as_ref()?.get("server").and_then(name))
    }
}

/// Ressource d'une liste Coolify, limitée aux champs utiles à la lecture des domaines (jamais les variables ni le compose brut).
#[derive(Deserialize)]
struct DomainItem {
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    fqdn: Option<String>,
    /// Applications `dockercompose` : `{"service":{"domain":"https://…"}}` (objet, tableau ou texte JSON selon la version).
    #[serde(default)]
    docker_compose_domains: Option<serde_json::Value>,
    #[serde(default)]
    build_pack: Option<String>,
}

/// Détail d'un service Coolify : ses sous-services (`applications`) portent les domaines.
#[derive(Deserialize)]
struct ServiceDetail {
    #[serde(default)]
    applications: Option<Vec<SubService>>,
}

#[derive(Deserialize)]
struct SubService {
    #[serde(default)]
    name: String,
    #[serde(default)]
    fqdn: Option<String>,
}

fn expositions(service: Option<&str>, brut: &[String]) -> Result<Vec<DomaineCoolify>, String> {
    brut.iter()
        .map(|d| {
            lire_exposition(d)
                .map(|exposition| DomaineCoolify {
                    service: service.map(String::from),
                    exposition,
                })
                .map_err(|e| format!("domaine « {d} » : {e}"))
        })
        .collect()
}

/// Domaines d'une application d'après `docker_compose_domains`. `Err` : format non pris en charge par cette version de Coolify.
fn domaines_compose(v: &serde_json::Value) -> Result<Vec<(String, Vec<String>)>, String> {
    let owned;
    let v = match v {
        serde_json::Value::String(t) if t.trim().is_empty() => return Ok(vec![]),
        serde_json::Value::String(t) => {
            owned = serde_json::from_str::<serde_json::Value>(t)
                .map_err(|_| "docker_compose_domains illisible".to_string())?;
            &owned
        }
        other => other,
    };
    let dom = |o: &serde_json::Value| split_domains(o.get("domain").and_then(|d| d.as_str()));
    match v {
        serde_json::Value::Null => Ok(vec![]),
        serde_json::Value::Object(m) => Ok(m.iter().map(|(k, o)| (k.clone(), dom(o))).collect()),
        serde_json::Value::Array(l) => l
            .iter()
            .map(|o| {
                o.get("name")
                    .and_then(|n| n.as_str())
                    .map(|n| (n.to_string(), dom(o)))
                    .ok_or_else(|| "docker_compose_domains : service sans nom".to_string())
            })
            .collect(),
        _ => Err("docker_compose_domains : format inattendu".into()),
    }
}

/// Ressource Coolify avec de quoi afficher son état et son lien dans l'interface web (lecture seule).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusItem {
    pub team: String,
    pub uuid: String,
    pub name: String,
    pub kind: CoolifyKind,
    /// Statut brut Coolify (`running:healthy`…).
    pub status: Option<String>,
    pub updated_at: Option<String>,
    pub last_online_at: Option<String>,
    /// Page de la ressource dans l'interface Coolify (meilleur effort : repli sur la page du projet ou de l'instance).
    pub url: Option<String>,
    /// Domaines d'exposition déclarés dans Coolify (`fqdn`), vides si Coolify n'en donne pas.
    pub domains: Vec<String>,
}

/// Lecture groupée de plusieurs équipes Coolify : les équipes illisibles n'empêchent pas les autres.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StatusSnapshot {
    pub items: Vec<StatusItem>,
    /// Équipe → raison (réseau, HTTP 403, équipe non configurée…).
    pub unreachable: BTreeMap<String, String>,
}

#[derive(Deserialize)]
struct ProjectRef {
    uuid: String,
}

#[derive(Deserialize)]
struct EnvRef {
    id: i64,
    #[serde(default)]
    uuid: Option<String>,
    #[serde(default)]
    name: String,
}

#[derive(Deserialize)]
struct ProjectDetail {
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    environments: Vec<EnvRef>,
}

/// Segment d'URL de l'interface Coolify pour chaque type de ressource.
fn kind_segment(kind: CoolifyKind) -> &'static str {
    match kind {
        CoolifyKind::Application => "application",
        CoolifyKind::Service => "service",
        CoolifyKind::Database => "database",
    }
}

/// `…/project/<projet>/environment/<env>/<type>/<uuid>`, ou un repli quand la correspondance manque.
pub fn resource_url(
    base: &str,
    kind: CoolifyKind,
    uuid: &str,
    env: Option<&(String, Option<String>)>,
) -> String {
    match env {
        Some((project, Some(env_uuid))) => format!(
            "{base}/project/{project}/environment/{env_uuid}/{}/{uuid}",
            kind_segment(kind)
        ),
        Some((project, None)) => format!("{base}/project/{project}"),
        None => base.to_string(),
    }
}

/// Adresse publique d'une instance Coolify : `COOLIFY_<NOM>_PUBLIC_URL` si renseignée (slash final et `/api` retirés), sinon l'adresse d'API.
pub fn public_base(public: Option<&str>, api_base: &str) -> String {
    match public.map(str::trim).filter(|p| !p.is_empty()) {
        Some(p) => normalize_base(p),
        None => api_base.to_string(),
    }
}

/// Même normalisation que le deployer Go : tolère `/`, `/api` et `/api/v1` en fin d'URL.
pub fn normalize_base(base: &str) -> String {
    let mut b = crate::backup_http::normalize_url("COOLIFY_<NOM>_URL", base);
    for suf in ["/api/v1", "/api"] {
        if let Some(s) = b.strip_suffix(suf) {
            b = s.trim_end_matches('/').to_string();
            break;
        }
    }
    b
}

impl HttpCoolify {
    pub fn new(teams: BTreeMap<String, TeamAccess>) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(20))
            .build()
            .expect("client HTTP");
        Self {
            teams,
            http,
            observed_cache: Default::default(),
            domains_cache: Default::default(),
            retry_base: Duration::from_secs(1),
        }
    }

    pub fn with_retry_base(mut self, base: Duration) -> Self {
        self.retry_base = base;
        self
    }

    /// `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN` pour chaque équipe demandée (convention du proxy Go).
    /// L'alias `projet` des `.coolify.yaml` désigne `PROJECT` ; l'ancien nom (`COOLIFY_PROJET_*`) reste lu en repli.
    pub fn from_env(team_names: &[String]) -> Self {
        let mut teams = BTreeMap::new();
        for t in team_names {
            let found = team_env_keys(t).into_iter().find_map(|key| {
                match (
                    std::env::var(format!("COOLIFY_{key}_URL")),
                    std::env::var(format!("COOLIFY_{key}_TOKEN")),
                ) {
                    (Ok(url), Ok(token)) => Some((
                        url,
                        token,
                        std::env::var(format!("COOLIFY_{key}_PUBLIC_URL")).ok(),
                    )),
                    _ => None,
                }
            });
            if let Some((url, token, public)) = found {
                let base = normalize_base(&url);
                teams.insert(
                    t.clone(),
                    TeamAccess {
                        public: public_base(public.as_deref(), &base),
                        base,
                        token,
                    },
                );
            }
        }
        Self::new(teams)
    }

    async fn get_json<T: serde::de::DeserializeOwned>(
        &self,
        a: &TeamAccess,
        path: &str,
    ) -> Result<T, String> {
        let mut attempt = 0;
        let resp = loop {
            let resp = self
                .http
                .get(format!("{}{}", a.base, path))
                .bearer_auth(&a.token)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|e| format!("GET {path} : réseau ({})", crate::backup_http::cause(e)))?;
            // 429 : limite de débit de Coolify. Retry-After (au plus 10 s) sinon attente doublée à chaque essai, avec gigue ; 3 reprises.
            if resp.status().as_u16() == 429 && attempt < 3 {
                let jitter = u64::from(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| d.subsec_nanos()),
                ) % 250;
                let wait = resp
                    .headers()
                    .get("retry-after")
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.parse::<u64>().ok())
                    .map(|s| Duration::from_secs(s.min(10)))
                    .unwrap_or(self.retry_base * 2u32.pow(attempt))
                    + Duration::from_millis(jitter).min(self.retry_base);
                attempt += 1;
                tokio::time::sleep(wait).await;
                continue;
            }
            break resp;
        };
        let code = resp.status();
        if !code.is_success() {
            let hint = if code.as_u16() == 403 {
                " (liste d'IP autorisées de Coolify ?)"
            } else if code.as_u16() == 429 {
                " : Coolify limite le débit des requêtes, attendez quelques secondes avant de réessayer"
            } else {
                ""
            };
            return Err(format!("GET {path} : HTTP {}{hint}", code.as_u16()));
        }
        resp.json()
            .await
            .map_err(|_| format!("GET {path} : réponse illisible"))
    }

    async fn list(
        &self,
        a: &TeamAccess,
        path: &str,
        kind: CoolifyKind,
    ) -> Result<Vec<CoolifyResource>, String> {
        let items: Vec<Item> = self.get_json(a, path).await?;
        Ok(items
            .into_iter()
            .map(|i| CoolifyResource {
                uuid: i.uuid,
                name: i.name,
                kind,
                status: i.status,
            })
            .collect())
    }

    /// `environment_id` → (uuid du projet, uuid de l'environnement), pour fabriquer les liens. Échec = pas de lien précis.
    async fn environments(&self, a: &TeamAccess) -> BTreeMap<i64, (String, Option<String>)> {
        let mut out = BTreeMap::new();
        let Ok(projects) = self
            .get_json::<Vec<ProjectRef>>(a, "/api/v1/projects")
            .await
        else {
            return out;
        };
        for p in projects {
            if let Ok(d) = self
                .get_json::<ProjectDetail>(a, &format!("/api/v1/projects/{}", p.uuid))
                .await
            {
                for e in d.environments {
                    out.insert(e.id, (d.uuid.clone(), e.uuid));
                }
            }
        }
        out
    }

    /// `environment_id` → (projet, environnement) avec leurs noms, pour comparer aux `.coolify.yaml`. Échec = pas de comparaison.
    async fn environment_names(&self, a: &TeamAccess) -> BTreeMap<i64, (Named, Named)> {
        let mut out = BTreeMap::new();
        let Ok(projects) = self
            .get_json::<Vec<ProjectRef>>(a, "/api/v1/projects")
            .await
        else {
            return out;
        };
        for p in projects {
            if let Ok(d) = self
                .get_json::<ProjectDetail>(a, &format!("/api/v1/projects/{}", p.uuid))
                .await
            {
                for e in d.environments {
                    if let Some(eu) = e.uuid {
                        out.insert(
                            e.id,
                            (
                                Named {
                                    nom: d.name.clone(),
                                    uuid: d.uuid.clone(),
                                },
                                Named {
                                    nom: e.name,
                                    uuid: eu,
                                },
                            ),
                        );
                    }
                }
            }
        }
        out
    }

    /// Lit les domaines d'une équipe : applications (`fqdn`, `docker_compose_domains`), services (détail, par sous-service), bases (aucun).
    async fn domains_team(
        &self,
        team: &str,
        a: &TeamAccess,
    ) -> Result<Vec<RessourceDomaines>, String> {
        let apps: Vec<DomainItem> = self.get_json(a, "/api/v1/applications").await?;
        let services: Vec<DomainItem> = self.get_json(a, "/api/v1/services").await?;
        let dbs: Vec<DomainItem> = self.get_json(a, "/api/v1/databases").await?;
        let mk = |i: &DomainItem, kind, lecture, domaines| RessourceDomaines {
            team: team.to_string(),
            uuid: i.uuid.clone(),
            name: i.name.clone(),
            kind,
            lecture,
            domaines,
        };
        let mut out = vec![];
        for i in &apps {
            let res = if i.build_pack.as_deref() == Some("dockercompose") {
                match i.docker_compose_domains.as_ref().map(domaines_compose) {
                    None => Ok(vec![]),
                    Some(Err(e)) => Err(e),
                    Some(Ok(l)) => l
                        .iter()
                        .map(|(svc, d)| expositions(Some(svc), d))
                        .collect::<Result<Vec<_>, _>>()
                        .map(|v| v.into_iter().flatten().collect()),
                }
            } else {
                // Application mono-conteneur : pas de service Compose à désigner.
                expositions(None, &split_domains(i.fqdn.as_deref()))
            };
            out.push(match res {
                Ok(d) => mk(i, CoolifyKind::Application, Lecture::Complete, d),
                Err(e) => mk(
                    i,
                    CoolifyKind::Application,
                    Lecture::NonVerifiable(e),
                    vec![],
                ),
            });
        }
        for i in &services {
            let res: Result<Vec<DomaineCoolify>, String> = async {
                let d: ServiceDetail = self
                    .get_json(a, &format!("/api/v1/services/{}", i.uuid))
                    .await?;
                let subs = d.applications.ok_or_else(|| {
                    "détail du service sans sous-services : version de Coolify non prise en charge".to_string()
                })?;
                let mut v = vec![];
                for sub in subs {
                    v.extend(expositions(Some(&sub.name), &split_domains(sub.fqdn.as_deref()))?);
                }
                Ok(v)
            }
            .await;
            out.push(match res {
                Ok(d) => mk(i, CoolifyKind::Service, Lecture::Complete, d),
                Err(e) => mk(i, CoolifyKind::Service, Lecture::NonVerifiable(e), vec![]),
            });
        }
        for i in &dbs {
            out.push(mk(i, CoolifyKind::Database, Lecture::Complete, vec![]));
        }
        Ok(out)
    }

    /// État de toutes les ressources des équipes demandées (applications, services, bases), en lecture seule.
    pub async fn snapshot(&self, teams: &[String]) -> StatusSnapshot {
        let mut snap = StatusSnapshot::default();
        for t in teams {
            let Some(access) = self.teams.get(t) else {
                snap.unreachable.insert(
                    t.clone(),
                    "équipe non configurée (variables COOLIFY_<NOM>_URL / _TOKEN)".into(),
                );
                continue;
            };
            let mut found = vec![];
            let mut err = None;
            for (path, kind) in [
                ("/api/v1/applications", CoolifyKind::Application),
                ("/api/v1/services", CoolifyKind::Service),
                ("/api/v1/databases", CoolifyKind::Database),
            ] {
                match self.get_json::<Vec<Item>>(access, path).await {
                    Ok(v) => found.extend(v.into_iter().map(|i| (kind, i))),
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                }
            }
            if let Some(e) = err {
                snap.unreachable.insert(t.clone(), e);
                continue;
            }
            let envs = self.environments(access).await;
            for (kind, i) in found {
                let env = i.environment_id.and_then(|id| envs.get(&id));
                snap.items.push(StatusItem {
                    team: t.clone(),
                    url: Some(resource_url(&access.public, kind, &i.uuid, env)),
                    uuid: i.uuid,
                    name: i.name,
                    kind,
                    status: i.status,
                    updated_at: i.updated_at,
                    last_online_at: i.last_online_at,
                    domains: split_domains(i.fqdn.as_deref()),
                });
            }
        }
        snap
    }
}

#[async_trait]
impl CoolifyReader for HttpCoolify {
    fn teams(&self) -> Vec<String> {
        self.teams.keys().cloned().collect()
    }

    async fn observed(&self, teams: &[String]) -> ObservedInventory {
        let mut inv = ObservedInventory::default();
        // Un seul listing par équipe et par type, gardé OBSERVED_TTL et partagé par tous les appelants (contrôle, liste de choix,
        // aperçu). Le verrou est tenu pendant la lecture : deux demandes simultanées n'en font qu'une, sans rafale vers Coolify.
        let mut cache = self.observed_cache.lock().await;
        for t in teams {
            let Some(access) = self.teams.get(t) else {
                inv.unreachable.insert(
                    t.clone(),
                    "équipe non configurée (variables COOLIFY_<NOM>_URL / _TOKEN)".into(),
                );
                continue;
            };
            let mut envs = None;
            let mut failure = None;
            for (path, kind, id) in [
                (
                    "/api/v1/applications",
                    CoolifyKind::Application,
                    "application",
                ),
                ("/api/v1/services", CoolifyKind::Service, "service"),
                ("/api/v1/databases", CoolifyKind::Database, "database"),
            ] {
                let key = (t.clone(), id);
                if let Some((at, res)) = cache.get(&key) {
                    if at.elapsed() < OBSERVED_TTL {
                        inv.resources.extend(res.iter().cloned());
                        continue;
                    }
                }
                match self.get_json::<Vec<Item>>(access, path).await {
                    Ok(items) => {
                        if envs.is_none() {
                            envs = Some(self.environment_names(access).await);
                        }
                        let envs = envs.as_ref().expect("lu ci-dessus");
                        let fresh: Vec<Observed> = items
                            .into_iter()
                            .map(|i| {
                                let (project, environment) =
                                    match i.environment_id.and_then(|id| envs.get(&id)) {
                                        Some((p, e)) => (Some(p.clone()), Some(e.clone())),
                                        None => (None, None),
                                    };
                                Observed {
                                    team: t.clone(),
                                    server: i.server_name(),
                                    base_directory: i
                                        .base_directory
                                        .clone()
                                        .filter(|_| kind == CoolifyKind::Application),
                                    compose_location: i.docker_compose_location.clone(),
                                    uuid: i.uuid,
                                    name: i.name,
                                    kind,
                                    project,
                                    environment,
                                }
                            })
                            .collect();
                        inv.resources.extend(fresh.iter().cloned());
                        cache.insert(key, (std::time::Instant::now(), fresh));
                    }
                    Err(e) => {
                        // Échec d'un type : la dernière lecture réussie (même périmée) vaut mieux que rien ; sans elle, l'équipe
                        // est dite illisible mais les ressources des autres types restent proposées.
                        if let Some((_, res)) = cache.get(&key) {
                            inv.resources.extend(res.iter().cloned());
                        } else {
                            failure.get_or_insert(e);
                        }
                    }
                }
            }
            if let Some(e) = failure {
                inv.unreachable.insert(t.clone(), e);
            }
        }
        inv
    }

    async fn domaines(&self, teams: &[String]) -> InventaireDomaines {
        let mut inv = InventaireDomaines::default();
        // Verrou tenu pendant la lecture : des demandes simultanées n'interrogent Coolify qu'une fois par équipe.
        let mut cache = self.domains_cache.lock().await;
        for t in teams {
            let Some(access) = self.teams.get(t) else {
                inv.equipes_indisponibles.insert(
                    t.clone(),
                    "équipe non configurée (variables COOLIFY_<NOM>_URL / _TOKEN)".into(),
                );
                continue;
            };
            if let Some((at, res)) = cache.get(t) {
                if at.elapsed() < DOMAINS_TTL {
                    inv.ressources.extend(res.iter().cloned());
                    continue;
                }
            }
            cache.remove(t);
            match self.domains_team(t, access).await {
                Ok(res) => {
                    inv.ressources.extend(res.iter().cloned());
                    cache.insert(t.clone(), (std::time::Instant::now(), res));
                }
                Err(e) => {
                    inv.equipes_indisponibles.insert(t.clone(), e);
                }
            }
        }
        inv.lu_a = chrono::Utc::now().to_rfc3339();
        inv
    }

    async fn inventory(&self, teams: &[String]) -> CoolifyInventory {
        let mut inv = CoolifyInventory::default();
        for t in teams {
            let Some(access) = self.teams.get(t) else {
                continue;
            };
            let mut all = vec![];
            let mut err = None;
            for (path, kind) in [
                ("/api/v1/applications", CoolifyKind::Application),
                ("/api/v1/services", CoolifyKind::Service),
                ("/api/v1/databases", CoolifyKind::Database),
            ] {
                match self.list(access, path, kind).await {
                    Ok(mut v) => all.append(&mut v),
                    Err(e) => {
                        err = Some(e);
                        break;
                    }
                }
            }
            match err {
                Some(e) => {
                    inv.unreachable.insert(t.clone(), e);
                }
                None => {
                    inv.teams.insert(t.clone(), all);
                }
            }
        }
        inv
    }
}

/// Suffixes `COOLIFY_<NOM>_*` à essayer pour une équipe, dans l'ordre : nom normalisé (`projet` → `PROJECT`),
/// puis le nom brut en majuscules s'il diffère (ancien `COOLIFY_PROJET_*`).
pub fn team_env_keys(team: &str) -> Vec<String> {
    let clean = |s: &str| s.to_uppercase().replace('-', "_");
    let mut keys = vec![clean(&deployer_domain::deploy::normalize_team(team))];
    let raw = clean(team);
    if !keys.contains(&raw) {
        keys.push(raw);
    }
    keys
}

/// `https://a.example,https://b.example:8080` → liste de domaines propres.
pub fn split_domains(fqdn: Option<&str>) -> Vec<String> {
    fqdn.unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|d| !d.is_empty())
        .map(str::to_string)
        .collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_public_url_falls_back_to_the_api_url_and_is_cleaned() {
        assert_eq!(
            public_base(None, "http://host.docker.internal:8000"),
            "http://host.docker.internal:8000"
        );
        assert_eq!(
            public_base(Some("  "), "http://api:8000"),
            "http://api:8000"
        );
        assert_eq!(
            public_base(Some("https://coolify.silvain.eu/"), "http://api:8000"),
            "https://coolify.silvain.eu"
        );
        assert_eq!(
            public_base(
                Some("https://coolify.silvain.eu/api/v1/"),
                "http://api:8000"
            ),
            "https://coolify.silvain.eu"
        );
    }

    #[test]
    fn resource_links_use_the_public_address() {
        let env = ("proj".to_string(), Some("env".to_string()));
        assert_eq!(
            resource_url(
                "https://coolify.silvain.eu",
                CoolifyKind::Application,
                "u1",
                Some(&env)
            ),
            "https://coolify.silvain.eu/project/proj/environment/env/application/u1"
        );
    }

    #[test]
    fn team_names_map_to_env_suffixes() {
        assert_eq!(team_env_keys("projet"), ["PROJECT", "PROJET"]);
        assert_eq!(team_env_keys("infra"), ["INFRA"]);
        assert_eq!(team_env_keys("Mon-Equipe"), ["MON_EQUIPE"]);
    }

    #[test]
    fn splits_fqdn_list() {
        assert_eq!(
            super::split_domains(Some("https://a.eu, https://b.eu:80,")),
            vec!["https://a.eu", "https://b.eu:80"]
        );
        assert!(super::split_domains(None).is_empty());
    }

    use super::*;

    #[test]
    fn builds_resource_links_with_fallbacks() {
        let env = ("p1".to_string(), Some("e1".to_string()));
        assert_eq!(
            resource_url("https://c", CoolifyKind::Service, "u", Some(&env)),
            "https://c/project/p1/environment/e1/service/u"
        );
        let no_env_uuid = ("p1".to_string(), None);
        assert_eq!(
            resource_url(
                "https://c",
                CoolifyKind::Application,
                "u",
                Some(&no_env_uuid)
            ),
            "https://c/project/p1"
        );
        assert_eq!(
            resource_url("https://c", CoolifyKind::Database, "u", None),
            "https://c"
        );
    }

    #[tokio::test]
    async fn unconfigured_team_is_reported_unreachable() {
        let c = HttpCoolify::new(BTreeMap::new());
        let snap = c.snapshot(&["data2".to_string()]).await;
        assert!(snap.items.is_empty());
        assert!(snap.unreachable["data2"].contains("non configurée"));
    }

    #[test]
    fn normalizes_base_url() {
        assert_eq!(
            normalize_base("https://coolify.example.org/"),
            "https://coolify.example.org"
        );
        assert_eq!(
            normalize_base("https://c.example/api/v1/"),
            "https://c.example"
        );
        assert_eq!(
            normalize_base(" https://c.example/api "),
            "https://c.example"
        );
    }

    /// Serveur HTTP minimal : `GET chemin` → JSON fixe (404 sinon). Retourne l'URL de base.
    fn serve(routes: Vec<(&'static str, &'static str)>) -> String {
        use std::io::{Read, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        std::thread::spawn(move || {
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut buf = [0u8; 4096];
                let n = c.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                let (code, body) = routes
                    .iter()
                    .find(|(p, _)| *p == path)
                    .map_or(("404 Not Found", "{}"), |(_, b)| ("200 OK", *b));
                let _ = c.write_all(
                    format!("HTTP/1.1 {code}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes(),
                );
            }
        });
        base
    }

    #[tokio::test]
    async fn observed_reads_base_directory_server_project_and_environment() {
        let base = serve(vec![
            (
                "/api/v1/applications",
                r#"[{"uuid":"app-1","name":"deployer-ui","environment_id":7,"base_directory":"/src/project/deployer","docker_compose_location":"/ui/compose.yaml","destination":{"server":{"name":"project"}}}]"#,
            ),
            (
                "/api/v1/services",
                r#"[{"uuid":"svc-1","name":"hub","environment_id":7,"server":{"name":"data2"}}]"#,
            ),
            ("/api/v1/databases", "[]"),
            ("/api/v1/projects", r#"[{"uuid":"proj-1"}]"#),
            (
                "/api/v1/projects/proj-1",
                r#"{"uuid":"proj-1","name":"Deployer","environments":[{"id":7,"uuid":"env-1","name":"production"}]}"#,
            ),
        ]);
        let c = HttpCoolify::new(
            [(
                "projet".to_string(),
                TeamAccess {
                    public: "https://public.example".into(),
                    base,
                    token: "t".into(),
                },
            )]
            .into_iter()
            .collect(),
        );
        let inv = c.observed(&["projet".into(), "absente".into()]).await;
        assert!(inv.unreachable.contains_key("absente"));
        let app = inv.resources.iter().find(|o| o.uuid == "app-1").unwrap();
        assert_eq!(app.base_directory.as_deref(), Some("/src/project/deployer"));
        assert_eq!(app.compose_location.as_deref(), Some("/ui/compose.yaml"));
        assert_eq!(app.server.as_deref(), Some("project"));
        assert_eq!(app.project.as_ref().unwrap().nom, "Deployer");
        assert_eq!(app.environment.as_ref().unwrap().uuid, "env-1");
        let svc = inv.resources.iter().find(|o| o.uuid == "svc-1").unwrap();
        assert_eq!(
            (svc.server.as_deref(), svc.base_directory.as_deref()),
            (Some("data2"), None)
        );
    }

    /// Serveur qui répond 429 aux `n` premières requêtes de chaque chemin, puis 200.
    fn serve_limited(
        n: usize,
        routes: Vec<(&'static str, &'static str)>,
    ) -> (String, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
        use std::io::{Read, Write};
        use std::sync::atomic::{AtomicUsize, Ordering};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", l.local_addr().unwrap().port());
        let hits = std::sync::Arc::new(AtomicUsize::new(0));
        let h = hits.clone();
        std::thread::spawn(move || {
            let mut seen: std::collections::HashMap<String, usize> = Default::default();
            for c in l.incoming() {
                let mut c = c.unwrap();
                let mut buf = [0u8; 4096];
                let k = c.read(&mut buf).unwrap_or(0);
                let req = String::from_utf8_lossy(&buf[..k]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
                h.fetch_add(1, Ordering::SeqCst);
                let c_n = seen.entry(path.clone()).or_insert(0);
                *c_n += 1;
                let (code, body) = if *c_n <= n {
                    ("429 Too Many Requests", "{}")
                } else {
                    routes
                        .iter()
                        .find(|(p, _)| *p == path)
                        .map_or(("404 Not Found", "{}"), |(_, b)| ("200 OK", *b))
                };
                let _ = c.write_all(format!("HTTP/1.1 {code}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}", body.len()).as_bytes());
            }
        });
        (base, hits)
    }

    fn client(base: String) -> HttpCoolify {
        HttpCoolify::new(
            [(
                "projet".to_string(),
                TeamAccess {
                    public: "https://public.example".into(),
                    base,
                    token: "t".into(),
                },
            )]
            .into_iter()
            .collect(),
        )
        .with_retry_base(Duration::from_millis(5))
    }

    const LISTINGS: [(&str, &str); 4] = [
        (
            "/api/v1/applications",
            r#"[{"uuid":"app-1","name":"a","environment_id":7}]"#,
        ),
        ("/api/v1/services", "[]"),
        ("/api/v1/databases", "[]"),
        ("/api/v1/projects", "[]"),
    ];

    #[tokio::test]
    async fn a_429_is_retried_with_a_wait_and_the_listing_then_succeeds() {
        let (base, _) = serve_limited(2, LISTINGS.to_vec());
        let inv = client(base).observed(&["projet".into()]).await;
        assert!(inv.unreachable.is_empty(), "{:?}", inv.unreachable);
        assert_eq!(inv.resources.len(), 1);
    }

    #[tokio::test]
    async fn a_persistent_429_names_the_rate_limit_in_french() {
        let (base, _) = serve_limited(usize::MAX, vec![]);
        let inv = client(base).observed(&["projet".into()]).await;
        let m = &inv.unreachable["projet"];
        assert!(m.contains("429") && m.contains("limite le débit"), "{m}");
    }

    #[tokio::test]
    async fn concurrent_and_repeated_reads_share_one_listing_per_type() {
        let (base, hits) = serve_limited(0, LISTINGS.to_vec());
        let c = client(base);
        let t = ["projet".to_string()];
        let _ = tokio::join!(c.observed(&t), c.observed(&t), c.observed(&t));
        let first = hits.load(std::sync::atomic::Ordering::SeqCst);
        let _ = c.observed(&t).await;
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), first);
        assert_eq!(
            first, 4,
            "applications, services, databases et projets, une fois chacun"
        );
    }

    #[tokio::test]
    async fn domains_are_read_per_resource_type_and_sub_service() {
        let base = serve(vec![
            (
                "/api/v1/applications",
                r#"[{"uuid":"a1","name":"api","fqdn":"https://Api.Example.test:8081,https://api.example.test/ws:8081","token":"SECRET"},
                    {"uuid":"a2","name":"stack","build_pack":"dockercompose","docker_compose_domains":"{\"web\":{\"domain\":\"https://w.example.test:80\"}}"},
                    {"uuid":"a3","name":"sans","fqdn":""}]"#,
            ),
            (
                "/api/v1/services",
                r#"[{"uuid":"s1","name":"immich"},{"uuid":"s2","name":"ancien"},{"uuid":"s3","name":"cassé"}]"#,
            ),
            (
                "/api/v1/services/s1",
                r#"{"applications":[{"name":"immich-server","fqdn":"https://immich.example.test:2283"},{"name":"redis","fqdn":null}],"databases":[]}"#,
            ),
            ("/api/v1/services/s2", r#"{"name":"ancien"}"#),
            ("/api/v1/databases", r#"[{"uuid":"d1","name":"pg"}]"#),
        ]);
        let inv = client(base)
            .domaines(&["projet".into(), "absente".into()])
            .await;
        assert!(inv.equipes_indisponibles.contains_key("absente"));
        assert!(!inv.equipes_indisponibles.contains_key("projet"));
        let get = |u: &str| inv.ressources.iter().find(|r| r.uuid == u).unwrap();
        let api = get("a1");
        assert_eq!(api.lecture, Lecture::Complete);
        assert_eq!(api.domaines.len(), 2);
        assert_eq!(api.domaines[0].exposition.hote, "api.example.test");
        assert_eq!(
            api.domaines[0].exposition.port_interne.as_deref(),
            Some("8081")
        );
        assert_eq!(api.domaines[0].service, None);
        let stack = get("a2");
        assert_eq!(stack.domaines[0].service.as_deref(), Some("web"));
        let s1 = get("s1");
        assert_eq!(s1.domaines.len(), 1);
        assert_eq!(s1.domaines[0].service.as_deref(), Some("immich-server"));
        // Complète sans domaine ≠ non vérifiable (version de Coolify sans sous-services, détail en 404).
        assert_eq!(get("a3").lecture, Lecture::Complete);
        assert!(get("a3").domaines.is_empty());
        assert!(matches!(get("s2").lecture, Lecture::NonVerifiable(_)));
        assert!(matches!(get("s3").lecture, Lecture::NonVerifiable(_)));
        assert_eq!(get("d1").lecture, Lecture::Complete);
        assert!(!format!("{inv:?}").contains("SECRET"));
    }

    #[tokio::test]
    async fn a_failing_listing_makes_the_team_unavailable_and_nothing_stale_is_served() {
        let (base, _) = serve_limited(usize::MAX, vec![]);
        let inv = client(base).domaines(&["projet".into()]).await;
        assert!(inv.ressources.is_empty());
        assert!(inv.equipes_indisponibles["projet"].contains("429"));
    }

    #[tokio::test]
    async fn repeated_domain_reads_share_one_reading_per_team() {
        let (base, hits) = serve_limited(
            0,
            vec![
                ("/api/v1/applications", "[]"),
                ("/api/v1/services", "[]"),
                ("/api/v1/databases", "[]"),
            ],
        );
        let c = client(base);
        let t = ["projet".to_string()];
        let _ = tokio::join!(c.domaines(&t), c.domaines(&t));
        let _ = c.domaines(&t).await;
        assert_eq!(hits.load(std::sync::atomic::Ordering::SeqCst), 3);
    }
}
