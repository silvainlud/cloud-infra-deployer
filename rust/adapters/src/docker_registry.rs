//! Lecture anonyme de tags OCI publics ; aucune image n'est téléchargée ni modifiée.

use async_trait::async_trait;
use deployer_application::DockerImageRegistry;
use serde::Deserialize;
use std::collections::HashMap;
use std::time::Duration;
use url::Url;

const MAX_RESPONSE: usize = 2 * 1024 * 1024;
const TAG_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
const ERROR_CACHE_TTL: Duration = Duration::from_secs(60);
const MAX_CACHE_ENTRIES: usize = 2048;

pub struct HttpDockerImageRegistry {
    http: reqwest::Client,
    concurrent: std::sync::Arc<tokio::sync::Semaphore>,
    cache: tokio::sync::Mutex<HashMap<String, CachedTags>>,
    inflight: tokio::sync::Mutex<HashMap<String, std::sync::Arc<tokio::sync::Mutex<()>>>>,
}

struct CachedTags {
    expires_at: tokio::time::Instant,
    result: Result<Vec<String>, String>,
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

impl HttpDockerImageRegistry {
    pub fn new() -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(8))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .expect("client HTTP");
        Self {
            http,
            concurrent: std::sync::Arc::new(tokio::sync::Semaphore::new(4)),
            cache: tokio::sync::Mutex::new(HashMap::new()),
            inflight: tokio::sync::Mutex::new(HashMap::new()),
        }
    }

    async fn get_tags(&self, registry: &str, repository: &str) -> Result<Vec<String>, String> {
        let host = match registry {
            "docker.io" => "registry-1.docker.io",
            "ghcr.io" | "quay.io" => registry,
            _ => {
                return Err(format!(
                    "registre {registry} non pris en charge pour la consultation anonyme"
                ))
            }
        };
        let repository_path = repository
            .strip_prefix(&format!("{registry}/"))
            .ok_or_else(|| "référence de dépôt invalide".to_string())?;
        if repository_path.is_empty()
            || repository_path.split('/').any(|part| {
                part.is_empty()
                    || part == "."
                    || part == ".."
                    || !part.bytes().all(valid_repository_byte)
            })
        {
            return Err("nom de dépôt OCI invalide".into());
        }
        let mut next = Some(
            Url::parse(&format!(
                "https://{host}/v2/{repository_path}/tags/list?n=1000"
            ))
            .map_err(|_| "URL de registre invalide".to_string())?,
        );
        let mut tags = Vec::new();
        for _ in 0..10 {
            let page = next.take().expect("page demandée");
            let (mut current, following) =
                self.get_tag_page(&page, host, registry, repository).await?;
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
        Err("le registre contient trop de pages de tags (limite de 10)".into())
    }

    async fn get_tag_page(
        &self,
        url: &Url,
        host: &str,
        registry: &str,
        repository: &str,
    ) -> Result<(Vec<String>, Option<Url>), String> {
        let mut response = self
            .http
            .get(url.clone())
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|e| format!("registre injoignable ({e})"))?;
        if response.status() == reqwest::StatusCode::UNAUTHORIZED {
            let challenge = response
                .headers()
                .get(reqwest::header::WWW_AUTHENTICATE)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(|| "registre privé ou accès anonyme refusé".to_string())?;
            let token = self.bearer_token(challenge, registry, repository).await?;
            response = self
                .http
                .get(url.clone())
                .bearer_auth(token)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|e| format!("registre injoignable ({e})"))?;
        }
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
                || next.host_str() != Some(host)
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
        let realm_host = url.host_str().unwrap_or_default();
        let allowed_realm = realm_host == registry
            || matches!(realm_host, "auth.docker.io" | "ghcr.io" | "quay.io");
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
        let response = self
            .http
            .get(url)
            .header("Accept", "application/json")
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

#[async_trait]
impl DockerImageRegistry for HttpDockerImageRegistry {
    async fn tags(&self, repository: &str) -> Result<Vec<String>, String> {
        if let Some(result) = self.cached(repository).await {
            return result;
        }
        let request_lock = {
            let mut inflight = self.inflight.lock().await;
            inflight
                .entry(repository.to_string())
                .or_insert_with(|| std::sync::Arc::new(tokio::sync::Mutex::new(())))
                .clone()
        };
        let _request_guard = request_lock.lock().await;
        if let Some(result) = self.cached(repository).await {
            return result;
        }
        let _permit = self
            .concurrent
            .acquire()
            .await
            .map_err(|_| "lecture des registres arrêtée".to_string())?;
        let (registry, _) = repository
            .split_once('/')
            .ok_or_else(|| "référence de dépôt invalide".to_string())?;
        let result = self.get_tags(registry, repository).await;
        let ttl = if result.is_ok() {
            TAG_CACHE_TTL
        } else {
            ERROR_CACHE_TTL
        };
        let mut cache = self.cache.lock().await;
        let now = tokio::time::Instant::now();
        cache.retain(|_, value| value.expires_at > now);
        if cache.len() >= MAX_CACHE_ENTRIES {
            if let Some(oldest) = cache
                .iter()
                .min_by_key(|(_, value)| value.expires_at)
                .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            }
        }
        cache.insert(
            repository.to_string(),
            CachedTags {
                expires_at: now + ttl,
                result: result.clone(),
            },
        );
        result
    }
}

impl HttpDockerImageRegistry {
    async fn cached(&self, repository: &str) -> Option<Result<Vec<String>, String>> {
        let now = tokio::time::Instant::now();
        let mut cache = self.cache.lock().await;
        match cache.get(repository) {
            Some(entry) if entry.expires_at > now => Some(entry.result.clone()),
            Some(_) => {
                cache.remove(repository);
                None
            }
            None => None,
        }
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

    #[tokio::test]
    async fn reutilise_les_tags_en_cache_puis_les_invalide_a_expiration() {
        let registry = HttpDockerImageRegistry::new();
        let repository = "ghcr.io/example/image";
        let result = Ok(vec!["1.2.3".to_string()]);
        registry.cache.lock().await.insert(
            repository.to_string(),
            CachedTags {
                expires_at: tokio::time::Instant::now() + Duration::from_secs(10),
                result: result.clone(),
            },
        );
        assert_eq!(registry.cached(repository).await, Some(result));

        registry.cache.lock().await.insert(
            repository.to_string(),
            CachedTags {
                expires_at: tokio::time::Instant::now() - Duration::from_secs(1),
                result: Ok(vec!["9.9.9".into()]),
            },
        );
        assert_eq!(registry.cached(repository).await, None);
    }
}
