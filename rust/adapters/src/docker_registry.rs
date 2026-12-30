//! Lecture anonyme de registres OCI publics : tags, dates de publication et digests de plateforme.
//! Aucune image n'est téléchargée ni modifiée ; aucun identifiant de registre n'est configuré ni demandé.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_application::DockerImageRegistry;
use deployer_domain::docker_images::versions::RegistryTag;
use deployer_domain::docker_images::view::{RepositoryTags, ResolvedImage};
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

/// Pages de tags lues par dépôt (1000 tags la page) : les gros dépôts (postgres, node…) dépassent largement 10 000 tags.
const MAX_TAG_PAGES: usize = 60;
/// Nouvelles tentatives après une limitation de débit (429) et attente maximale entre deux essais (secondes).
const RATE_LIMIT_RETRIES: u32 = 4;
const RATE_LIMIT_MAX_WAIT: u64 = 30;
const MAX_RESPONSE: usize = 2 * 1024 * 1024;
/// Pages de dates lues par dépôt (100 tags la page, des plus récemment poussés aux plus anciens).
const MAX_DATE_PAGES: usize = 10;
const MANIFEST_ACCEPT: &str = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json, application/vnd.oci.image.manifest.v1+json, application/vnd.docker.distribution.manifest.v2+json";

/// Prédicat d'appartenance d'un tag à une plage alphabétique lue.
type TagRange = fn(&str) -> bool;

pub struct HttpDockerImageRegistry {
    http: reqwest::Client,
    concurrent: std::sync::Arc<tokio::sync::Semaphore>,
    /// Jeton de lecture de ghcr.io : envoyé uniquement au service de jetons de ghcr.io, jamais journalisé.
    ghcr_token: Option<String>,
    /// Compte Docker Hub (identifiant, jeton) : relève la limite de requêtes anonymes ; envoyé uniquement à auth.docker.io.
    dockerhub: Option<(String, String)>,
}

#[derive(Deserialize)]
struct TagList {
    tags: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct TokenResponse {
    token: Option<String>,
    access_token: Option<String>,
}

impl Default for HttpDockerImageRegistry {
    fn default() -> Self {
        Self::new()
    }
}

/// Dépôt découpé et contrôlé pour construire les URL du registre.
#[derive(Debug)]
struct Target<'a> {
    registry: &'a str,
    host: &'static str,
    path: &'a str,
}

fn target(repository: &str) -> Result<Target<'_>, String> {
    let (registry, path) = repository
        .split_once('/')
        .ok_or_else(|| "référence de dépôt invalide".to_string())?;
    let host = match registry {
        "docker.io" => "registry-1.docker.io",
        "ghcr.io" => "ghcr.io",
        "quay.io" => "quay.io",
        _ => {
            return Err(format!(
                "registre {registry} non pris en charge pour la consultation anonyme"
            ))
        }
    };
    if path.is_empty()
        || path.split('/').any(|part| {
            part.is_empty()
                || part == "."
                || part == ".."
                || !part.bytes().all(valid_repository_byte)
        })
    {
        return Err("nom de dépôt OCI invalide".into());
    }
    Ok(Target {
        registry,
        host,
        path,
    })
}

impl HttpDockerImageRegistry {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            // L'API GitHub refuse (403) toute requête sans User-Agent.
            .user_agent("deployer-images-docker")
            .timeout(Duration::from_secs(20))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client HTTP");
        Self {
            http,
            concurrent: std::sync::Arc::new(tokio::sync::Semaphore::new(3)),
            ghcr_token: None,
            dockerhub: None,
        }
    }

    /// Active la lecture authentifiée de Docker Hub (limite de requêtes plus haute qu'en anonyme).
    pub fn with_dockerhub(mut self, account: Option<(String, String)>) -> Self {
        self.dockerhub = account;
        self
    }

    /// Active la lecture authentifiée de ghcr.io.
    pub fn with_ghcr_token(mut self, token: Option<String>) -> Self {
        self.ghcr_token = token.filter(|t| !t.is_empty());
        self
    }

    async fn get_tags(&self, repository: &str) -> Result<Vec<String>, String> {
        let t = target(repository)?;
        let mut next = Some(
            Url::parse(&format!(
                "https://{}/v2/{}/tags/list?n=1000",
                t.host, t.path
            ))
            .map_err(|_| "URL de registre invalide".to_string())?,
        );
        let mut tags = Vec::new();
        for _ in 0..MAX_TAG_PAGES {
            let page = next.take().expect("page demandée");
            let (mut current, following) = self.get_tag_page(&page, &t, repository).await?;
            tags.append(&mut current);
            next = following;
            if next.is_none() {
                return if tags.is_empty() {
                    Err("aucun tag accessible dans le registre".into())
                } else {
                    Ok(tags)
                };
            }
        }
        Err("le registre contient trop de tags (plus de 60 000) : liste tronquée par prudence, la version ne peut pas être choisie de façon fiable".into())
    }

    /// Dépôt énorme sans classement par date : le registre liste les tags par ordre alphabétique, mais permet de reprendre après un tag
    /// donné (`last=`). Seules les plages utiles aux versions sont lues : les tags qui commencent par un chiffre, puis ceux qui
    /// commencent par `v`. Chaque plage est bornée à `MAX_TAG_PAGES` pages.
    async fn get_version_tags(&self, repository: &str) -> Result<Vec<String>, String> {
        let t = target(repository)?;
        let mut tags = Vec::new();
        // (tag après lequel reprendre, tag appartenant à la plage). `/` précède `0` ; `u~` suit tout tag en `u…` et précède `v…`.
        let ranges: [(&str, TagRange); 2] = [
            ("/", |n| n.starts_with(|c: char| c.is_ascii_digit())),
            ("u~", |n| n.starts_with('v')),
        ];
        for (after, in_range) in ranges {
            let mut next = Some(
                Url::parse_with_params(
                    &format!("https://{}/v2/{}/tags/list", t.host, t.path),
                    [("n", "1000"), ("last", after)],
                )
                .map_err(|_| "URL de registre invalide".to_string())?,
            );
            for _ in 0..MAX_TAG_PAGES {
                let Some(page) = next.take() else { break };
                let (current, following) = self.get_tag_page(&page, &t, repository).await?;
                let past = current.iter().any(|name| !in_range(name));
                tags.extend(current.into_iter().filter(|name| in_range(name)));
                if past {
                    break;
                }
                next = following;
            }
        }
        if tags.is_empty() {
            return Err("aucun tag de version trouvé dans le registre".into());
        }
        Ok(tags)
    }

    /// GET avec le jeton anonyme du registre si celui-ci le demande. Une limitation de débit (HTTP 429) ou une indisponibilité
    /// passagère (503) est retentée après l'attente demandée par le registre (`Retry-After`, plafonnée), puis abandonnée.
    async fn authed_get(
        &self,
        url: &Url,
        t: &Target<'_>,
        repository: &str,
        accept: &str,
    ) -> Result<reqwest::Response, String> {
        let mut attempt = 0;
        loop {
            let response = self.authed_get_once(url, t, repository, accept).await?;
            let status = response.status();
            if (status == reqwest::StatusCode::TOO_MANY_REQUESTS
                || status == reqwest::StatusCode::SERVICE_UNAVAILABLE)
                && attempt < RATE_LIMIT_RETRIES
            {
                let wait = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .unwrap_or(2u64 << attempt)
                    .clamp(1, RATE_LIMIT_MAX_WAIT);
                attempt += 1;
                tracing::debug!(
                    registre = t.registry,
                    essai = attempt,
                    attente_s = wait,
                    "registre : limitation de débit, nouvel essai"
                );
                tokio::time::sleep(Duration::from_secs(wait)).await;
                continue;
            }
            return Ok(response);
        }
    }

    async fn authed_get_once(
        &self,
        url: &Url,
        t: &Target<'_>,
        repository: &str,
        accept: &str,
    ) -> Result<reqwest::Response, String> {
        let mut response = self
            .http
            .get(url.clone())
            .header("Accept", accept)
            .send()
            .await
            .map_err(|e| format!("registre injoignable ({})", e.without_url()))?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            let challenge = response
                .headers()
                .get(reqwest::header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "registre privé ou accès anonyme refusé".to_string())?;
            let token = self.bearer_token(challenge, t.registry, repository).await?;
            response = self
                .http
                .get(url.clone())
                .bearer_auth(token)
                .header("Accept", accept)
                .send()
                .await
                .map_err(|e| format!("registre injoignable ({})", e.without_url()))?;
        }
        Ok(response)
    }

    async fn get_tag_page(
        &self,
        url: &Url,
        t: &Target<'_>,
        repository: &str,
    ) -> Result<(Vec<String>, Option<Url>), String> {
        let response = self
            .authed_get(url, t, repository, "application/json")
            .await?;
        if !response.status().is_success() {
            return Err(format!("réponse HTTP {} du registre", response.status()));
        }
        let following = response
            .headers()
            .get(reqwest::header::LINK)
            .and_then(|v| v.to_str().ok())
            .and_then(next_link)
            .map(|link| {
                url.join(&link)
                    .map_err(|_| "lien de pagination invalide".to_string())
            })
            .transpose()?;
        if let Some(next) = &following {
            if next.scheme() != "https"
                || next.host_str() != Some(t.host)
                || next.port_or_known_default() != url.port_or_known_default()
                || next.path() != url.path()
                || next.username() != ""
                || next.password().is_some()
            {
                return Err("lien de pagination OCI hors du registre attendu".into());
            }
        }
        let tags: TagList = read_json(response).await?;
        Ok((tags.tags.unwrap_or_default(), following))
    }

    /// Dates de publication des tags les plus récemment publiés. Docker Hub et Quay les exposent ; ghcr.io via l'API GitHub Packages (jeton).
    async fn publication_dates(
        &self,
        repository: &str,
    ) -> Result<HashMap<String, DateTime<Utc>>, String> {
        let t = target(repository)?;
        let mut dates = HashMap::new();
        match t.registry {
            "docker.io" => {
                let mut next = Some(
                    Url::parse(&format!(
                        "https://hub.docker.com/v2/repositories/{}/tags?page_size=100&ordering=last_updated",
                        t.path
                    ))
                    .map_err(|_| "URL Docker Hub invalide".to_string())?,
                );
                for _ in 0..MAX_DATE_PAGES {
                    let Some(url) = next.take() else { break };
                    let response = self
                        .http
                        .get(url.clone())
                        .header("Accept", "application/json")
                        .send()
                        .await
                        .map_err(|e| format!("Docker Hub injoignable ({})", e.without_url()))?;
                    if !response.status().is_success() {
                        return Err(format!(
                            "API Docker Hub : réponse HTTP {}",
                            response.status()
                        ));
                    }
                    let page: HubPage = read_json(response).await?;
                    for tag in page.results {
                        if let Some(date) = tag.tag_last_pushed.or(tag.last_updated) {
                            dates.insert(tag.name, date);
                        }
                    }
                    next = page.next.and_then(|n| Url::parse(&n).ok()).filter(|n| {
                        n.scheme() == "https" && n.host_str() == Some("hub.docker.com")
                    });
                }
            }
            "quay.io" => {
                for page in 1..=MAX_DATE_PAGES {
                    let url = Url::parse(&format!(
                        "https://quay.io/api/v1/repository/{}/tag/?limit=100&page={page}&onlyActiveTags=true",
                        t.path
                    ))
                    .map_err(|_| "URL Quay invalide".to_string())?;
                    let response = self
                        .http
                        .get(url)
                        .header("Accept", "application/json")
                        .send()
                        .await
                        .map_err(|e| format!("Quay injoignable ({})", e.without_url()))?;
                    if !response.status().is_success() {
                        return Err(format!("API Quay : réponse HTTP {}", response.status()));
                    }
                    let body: QuayPage = read_json(response).await?;
                    for tag in body.tags {
                        if let Some(date) = tag
                            .start_ts
                            .and_then(|ts| DateTime::<Utc>::from_timestamp(ts, 0))
                        {
                            dates.insert(tag.name, date);
                        }
                    }
                    if !body.has_additional {
                        break;
                    }
                }
            }
            "ghcr.io" => {
                let Some(token) = self.ghcr_token.clone() else {
                    return Err("ghcr.io n'expose pas la date de publication des tags sans jeton GitHub (DEPLOYER_GHCR_TOKEN)".into());
                };
                dates = self.github_package_dates(t.path, &token).await?;
            }
            other => {
                return Err(format!(
                    "{other} n'expose pas la date de publication des tags en accès anonyme"
                ))
            }
        }
        Ok(dates)
    }

    /// Dates de publication des tags d'un paquet ghcr.io d'après l'API GitHub Packages (versions du paquet, les plus récentes
    /// d'abord). Le jeton (`read:packages`) n'est envoyé qu'à api.github.com. Le propriétaire est une organisation ou un
    /// utilisateur : les deux sont essayés.
    async fn github_package_dates(
        &self,
        path: &str,
        token: &str,
    ) -> Result<HashMap<String, DateTime<Utc>>, String> {
        let (owner, package) = path
            .split_once('/')
            .ok_or_else(|| "dépôt ghcr.io sans propriétaire".to_string())?;
        let package = package.replace('/', "%2F");
        let mut last_error = String::new();
        for kind in ["orgs", "users"] {
            let mut dates = HashMap::new();
            let mut found = true;
            for page in 1..=MAX_DATE_PAGES {
                let url = Url::parse(&format!(
                    "https://api.github.com/{kind}/{owner}/packages/container/{package}/versions?per_page=100&page={page}"
                ))
                .map_err(|_| "URL GitHub Packages invalide".to_string())?;
                let response = self
                    .http
                    .get(url)
                    .header("Accept", "application/vnd.github+json")
                    .header("X-GitHub-Api-Version", "2022-11-28")
                    .bearer_auth(token)
                    .send()
                    .await
                    .map_err(|e| format!("API GitHub injoignable ({})", e.without_url()))?;
                let status = response.status();
                if status == reqwest::StatusCode::NOT_FOUND {
                    last_error = format!("paquet introuvable côté {kind} (HTTP 404)");
                    found = false;
                    break;
                }
                if status == reqwest::StatusCode::UNAUTHORIZED
                    || status == reqwest::StatusCode::FORBIDDEN
                {
                    let detail = response
                        .json::<serde_json::Value>()
                        .await
                        .ok()
                        .and_then(|v| {
                            v["message"]
                                .as_str()
                                .map(|m| m.chars().take(160).collect::<String>())
                        })
                        .map(|m| format!(" : « {m} »"))
                        .unwrap_or_default();
                    return Err(format!("API GitHub Packages : accès refusé (HTTP {status}){detail} ; le jeton doit avoir read:packages et le droit de lire ce paquet (paquet d'une organisation : membre de l'organisation, jeton autorisé pour son SSO)"));
                }
                if !status.is_success() {
                    return Err(format!("API GitHub Packages : réponse HTTP {status}"));
                }
                let versions: Vec<GithubVersion> = read_json(response).await?;
                let count = versions.len();
                for version in versions {
                    let Some(date) = version.created_at else {
                        continue;
                    };
                    for tag in version.metadata.container.tags {
                        dates.entry(tag).or_insert(date);
                    }
                }
                if count < 100 {
                    break;
                }
            }
            if found {
                return Ok(dates);
            }
        }
        Err(last_error)
    }

    async fn manifest(
        &self,
        t: &Target<'_>,
        repository: &str,
        reference: &str,
    ) -> Result<(String, serde_json::Value, Option<String>), String> {
        let url = Url::parse(&format!(
            "https://{}/v2/{}/manifests/{reference}",
            t.host, t.path
        ))
        .map_err(|_| "URL de manifeste invalide".to_string())?;
        let response = self
            .authed_get(&url, t, repository, MANIFEST_ACCEPT)
            .await?;
        if !response.status().is_success() {
            return Err(format!(
                "manifeste {reference} : réponse HTTP {}",
                response.status()
            ));
        }
        let header_digest = response
            .headers()
            .get("docker-content-digest")
            .and_then(|v| v.to_str().ok())
            .map(str::to_string);
        let content_type = response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
            .to_string();
        let body: serde_json::Value = read_json(response).await?;
        Ok((content_type, body, header_digest))
    }

    async fn get_blob_json(
        &self,
        t: &Target<'_>,
        repository: &str,
        digest: &str,
    ) -> Result<serde_json::Value, String> {
        if !is_digest(digest) {
            return Err("digest de configuration invalide".into());
        }
        let url = Url::parse(&format!("https://{}/v2/{}/blobs/{digest}", t.host, t.path))
            .map_err(|_| "URL de blob invalide".to_string())?;
        // Les blobs sont servis par redirection vers un CDN : on suit une seule redirection HTTPS sans renvoyer le jeton.
        let response = self
            .authed_get(&url, t, repository, "application/json")
            .await?;
        let response = if response.status().is_redirection() {
            let location = response
                .headers()
                .get(reqwest::header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .and_then(|l| Url::parse(l).ok())
                .filter(|l| l.scheme() == "https" && l.username().is_empty())
                .ok_or_else(|| "redirection de blob refusée".to_string())?;
            self.http
                .get(location)
                .send()
                .await
                .map_err(|e| format!("blob injoignable ({})", e.without_url()))?
        } else {
            response
        };
        if !response.status().is_success() {
            return Err(format!(
                "blob de configuration : réponse HTTP {}",
                response.status()
            ));
        }
        read_json(response).await
    }

    async fn resolve_platform(
        &self,
        repository: &str,
        reference: &str,
        platform: &str,
    ) -> Result<ResolvedImage, String> {
        let t = target(repository)?;
        let reference = reference.strip_prefix('@').unwrap_or(reference);
        if reference.is_empty()
            || !reference
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-' | b':'))
        {
            return Err("référence d'image invalide".into());
        }
        let wanted: Vec<&str> = platform.split('/').collect();
        let (os, arch, variant) = (
            wanted[0],
            wanted.get(1).copied().unwrap_or(""),
            wanted.get(2).copied(),
        );
        let (content_type, body, header_digest) = self.manifest(&t, repository, reference).await?;
        let is_index = content_type.contains("index")
            || content_type.contains("manifest.list")
            || body.get("manifests").is_some();
        if is_index {
            let manifests = body["manifests"].as_array().cloned().unwrap_or_default();
            let mut found: Vec<(String, String)> = Vec::new();
            for manifest in &manifests {
                let (m_os, m_arch, m_variant) = (
                    manifest["platform"]["os"].as_str().unwrap_or(""),
                    manifest["platform"]["architecture"].as_str().unwrap_or(""),
                    manifest["platform"]["variant"].as_str(),
                );
                if m_os == os && m_arch == arch && variant.is_none_or(|v| m_variant == Some(v)) {
                    if let Some(digest) = manifest["digest"].as_str().filter(|d| is_digest(d)) {
                        found.push((digest.to_string(), m_variant.unwrap_or("").to_string()));
                    }
                }
            }
            return match found.first() {
                Some((digest, _)) => Ok(ResolvedImage {
                    digest: digest.clone(),
                    platform: platform.to_string(),
                }),
                None => {
                    let available: Vec<String> = manifests
                        .iter()
                        .filter_map(|m| {
                            let p = &m["platform"];
                            Some(format!(
                                "{}/{}",
                                p["os"].as_str()?,
                                p["architecture"].as_str()?
                            ))
                        })
                        .filter(|p| p != "unknown/unknown")
                        .collect();
                    Err(format!(
                        "plateforme {platform} indisponible (publiées : {})",
                        if available.is_empty() {
                            "aucune identifiable".into()
                        } else {
                            available.join(", ")
                        }
                    ))
                }
            };
        }
        // Manifeste unique : la plateforme n'est connue que par la configuration de l'image.
        let digest = header_digest
            .filter(|d| is_digest(d))
            .or_else(|| is_digest(reference).then(|| reference.to_string()))
            .ok_or_else(|| "le registre n'a pas indiqué le digest du manifeste".to_string())?;
        let config_digest = body["config"]["digest"].as_str().ok_or_else(|| {
            "plateforme non identifiée : configuration d'image absente".to_string()
        })?;
        let config = self
            .get_blob_json(&t, repository, config_digest)
            .await
            .map_err(|e| format!("plateforme non identifiée : {e}"))?;
        let (c_os, c_arch, c_variant) = (
            config["os"].as_str().unwrap_or(""),
            config["architecture"].as_str().unwrap_or(""),
            config["variant"].as_str(),
        );
        if c_os.is_empty() || c_arch.is_empty() {
            return Err("plateforme non identifiée : la configuration de l'image n'indique pas son architecture".into());
        }
        if c_os == os && c_arch == arch && variant.is_none_or(|v| c_variant == Some(v)) {
            Ok(ResolvedImage {
                digest,
                platform: platform.to_string(),
            })
        } else {
            Err(format!(
                "plateforme {platform} indisponible (l'image est publiée pour {c_os}/{c_arch})"
            ))
        }
    }

    async fn bearer_token(
        &self,
        challenge: &str,
        registry: &str,
        repository: &str,
    ) -> Result<String, String> {
        let fields = challenge
            .strip_prefix("Bearer ")
            .ok_or_else(|| "méthode d'authentification OCI non prise en charge".to_string())?;
        let params: std::collections::BTreeMap<String, String> = fields
            .split(',')
            .filter_map(|field| {
                let (key, value) = field.trim().split_once('=')?;
                Some((key.to_string(), value.trim().trim_matches('"').to_string()))
            })
            .collect();
        let realm = params
            .get("realm")
            .ok_or_else(|| "défi OCI sans realm".to_string())?;
        let mut url = Url::parse(realm).map_err(|_| "realm OCI invalide".to_string())?;
        let realm_host = url.host_str().unwrap_or_default().to_string();
        let allowed_realm = realm_host == registry
            || matches!(
                realm_host.as_str(),
                "auth.docker.io" | "ghcr.io" | "quay.io"
            );
        if url.scheme() != "https"
            || !allowed_realm
            || url.port_or_known_default() != Some(443)
            || url.username() != ""
            || url.password().is_some()
        {
            return Err("realm OCI HTTPS non autorisé".into());
        }
        {
            let mut query = url.query_pairs_mut();
            if let Some(service) = params.get("service") {
                query.append_pair("service", service);
            }
            let scope = params
                .get("scope")
                .cloned()
                .unwrap_or_else(|| format!("repository:{repository}:pull"));
            query.append_pair("scope", &scope);
        }
        let mut request = self.http.get(url).header("Accept", "application/json");
        if registry == "ghcr.io" && realm_host == "ghcr.io" {
            if let Some(token) = &self.ghcr_token {
                request = request.basic_auth("token", Some(token));
            }
        }
        if registry == "docker.io" && realm_host == "auth.docker.io" {
            if let Some((user, secret)) = &self.dockerhub {
                request = request.basic_auth(user, Some(secret));
            }
        }
        let response = request
            .send()
            .await
            .map_err(|e| format!("service de jetons injoignable ({e})"))?;
        let token: TokenResponse = read_json(response).await?;
        token
            .token
            .or(token.access_token)
            .filter(|t| !t.is_empty())
            .ok_or_else(|| "le registre n'a pas délivré de jeton anonyme".into())
    }
}

fn valid_repository_byte(byte: u8) -> bool {
    byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'.' | b'_' | b'-')
}

fn next_link(header: &str) -> Option<String> {
    header.split(',').find_map(|link| {
        let (target, relation) = link.split_once(';')?;
        if !relation.contains("rel=\"next\"") && !relation.contains("rel=next") {
            return None;
        }
        target
            .trim()
            .strip_prefix('<')?
            .strip_suffix('>')
            .map(str::to_string)
    })
}

async fn read_json<T: for<'de> Deserialize<'de>>(
    mut response: reqwest::Response,
) -> Result<T, String> {
    if response
        .content_length()
        .is_some_and(|n| n > MAX_RESPONSE as u64)
    {
        return Err("réponse du registre trop volumineuse".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|e| format!("réponse de registre illisible ({e})"))?
    {
        if bytes.len().saturating_add(chunk.len()) > MAX_RESPONSE {
            return Err("réponse du registre trop volumineuse".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "réponse JSON du registre invalide".into())
}

#[derive(Deserialize)]
struct HubPage {
    next: Option<String>,
    #[serde(default)]
    results: Vec<HubTag>,
}

#[derive(Deserialize)]
struct HubTag {
    name: String,
    tag_last_pushed: Option<DateTime<Utc>>,
    last_updated: Option<DateTime<Utc>>,
}

#[derive(Deserialize)]
struct GithubVersion {
    created_at: Option<DateTime<Utc>>,
    #[serde(default)]
    metadata: GithubMetadata,
}

#[derive(Deserialize, Default)]
struct GithubMetadata {
    #[serde(default)]
    container: GithubContainer,
}

#[derive(Deserialize, Default)]
struct GithubContainer {
    #[serde(default)]
    tags: Vec<String>,
}

#[derive(Deserialize)]
struct QuayPage {
    #[serde(default)]
    tags: Vec<QuayTag>,
    #[serde(default)]
    has_additional: bool,
}

#[derive(Deserialize)]
struct QuayTag {
    name: String,
    start_ts: Option<i64>,
}

fn is_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

#[async_trait]
impl DockerImageRegistry for HttpDockerImageRegistry {
    async fn tags(&self, repository: &str) -> Result<RepositoryTags, String> {
        let _permit = self
            .concurrent
            .acquire()
            .await
            .map_err(|_| "lecture des registres arrêtée".to_string())?;
        // Dépôts énormes (plus de 60 000 tags) : la liste du registre est alphabétique et inutilisable. ghcr.io (avec jeton) et Docker Hub
        // savent classer par date de publication : seuls les tags les plus récemment publiés sont alors lus.
        let by_date = |dates: HashMap<String, DateTime<Utc>>| {
            let names: Vec<String> = dates.keys().cloned().collect();
            (names, dates, None)
        };
        let ghcr = repository.starts_with("ghcr.io/") && self.ghcr_token.is_some();
        let (names, dates, dates_unavailable) = {
            let mut recent = None;
            let mut recent_error = None;
            if ghcr {
                match self.publication_dates(repository).await {
                    Ok(dates) if !dates.is_empty() => recent = Some(by_date(dates)),
                    Ok(_) => {
                        recent_error =
                            Some("l'API GitHub Packages ne renvoie aucun tag".to_string())
                    }
                    Err(error) => recent_error = Some(error),
                }
            }
            match recent {
                Some(found) => found,
                None => match self.get_tags(repository).await {
                    Ok(names) => match self.publication_dates(repository).await {
                        Ok(dates) => (names, dates, None),
                        Err(error) => (names, HashMap::new(), Some(error)),
                    },
                    Err(error) if error.contains("trop de tags") => {
                        if repository.starts_with("ghcr.io/") && self.ghcr_token.is_none() {
                            return Err(format!("{error} ; définir DEPLOYER_GHCR_TOKEN permet de lire les tags les plus récents par l'API GitHub"));
                        }
                        if let Some(reason) = recent_error {
                            return match self.get_version_tags(repository).await {
                                Ok(names) => Ok(RepositoryTags {
                                    tags: names
                                        .into_iter()
                                        .map(|name| RegistryTag { name, published_at: None })
                                        .collect(),
                                    dates_unavailable: Some(format!("lecture par date impossible ({reason}) : liste partielle limitée aux tags de version, sans dates")),
                                }),
                                Err(_) => Err(format!("{error} ; lecture par date (API GitHub Packages) impossible : {reason}")),
                            };
                        }
                        match self.publication_dates(repository).await {
                            Ok(dates) if !dates.is_empty() => by_date(dates),
                            _ => match self.get_version_tags(repository).await {
                                Ok(names) => (
                                    names,
                                    HashMap::new(),
                                    Some(format!("{error} : lecture partielle limitée aux tags de version (chiffres ou « v » en tête), sans dates")),
                                ),
                                Err(_) => return Err(error),
                            },
                        }
                    }
                    Err(error) => return Err(error),
                },
            }
        };
        let tags = names
            .into_iter()
            .map(|name| RegistryTag {
                published_at: dates.get(&name).copied(),
                name,
            })
            .collect();
        Ok(RepositoryTags {
            tags,
            dates_unavailable,
        })
    }

    async fn resolve(
        &self,
        repository: &str,
        reference: &str,
        platform: &str,
    ) -> Result<ResolvedImage, String> {
        let _permit = self
            .concurrent
            .acquire()
            .await
            .map_err(|_| "lecture des registres arrêtée".to_string())?;
        self.resolve_platform(repository, reference, platform).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifie_le_lien_de_page_suivante() {
        assert_eq!(
            next_link("</v2/library/postgres/tags/list?n=1000&last=16.2>; rel=\"next\", </other>; rel=\"last\""),
            Some("/v2/library/postgres/tags/list?n=1000&last=16.2".into())
        );
        assert_eq!(next_link("</page>; rel=\"last\""), None);
    }

    #[test]
    fn controle_le_depot_avant_toute_requete() {
        assert!(target("docker.io/library/postgres").is_ok());
        assert!(target("ghcr.io/a/b").is_ok());
        assert!(target("example.org/a/b")
            .unwrap_err()
            .contains("non pris en charge"));
        assert!(target("docker.io/../etc").is_err());
        assert!(target("docker.io/A/b").is_err());
        assert!(target("docker.io").is_err());
    }

    #[test]
    fn reconnait_un_digest_oci() {
        assert!(is_digest(&format!("sha256:{}", "0".repeat(64))));
        assert!(!is_digest("sha256:abc"));
        assert!(!is_digest("latest"));
    }

    #[tokio::test]
    async fn ghcr_signale_l_absence_de_dates_sans_inventer_de_date() {
        let registry = HttpDockerImageRegistry::new();
        let error = registry.publication_dates("ghcr.io/a/b").await.unwrap_err();
        assert!(error.contains("n'expose pas"), "{error}");
    }
}
