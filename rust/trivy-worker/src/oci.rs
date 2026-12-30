//! Recherche d'un SBOM rattaché à un digest par l'API referrers OCI (lecture anonyme).

use crate::Config;
use deployer_domain::docker_images::scan::ScanTarget;
use sha2::{Digest, Sha256};
use std::time::Duration;

const MAX_SBOM: usize = 50 * 1024 * 1024;
const SBOM_TYPES: [&str; 3] = [
    "application/vnd.cyclonedx+json",
    "application/spdx+json",
    "application/vnd.spdx+json",
];

pub struct Sbom {
    pub content: Vec<u8>,
    pub artifact_type: String,
}

pub enum SbomLookup {
    Found(Sbom),
    Unusable(String),
}

fn base(config: &Config, registry: &str) -> Result<(String, &'static str), String> {
    if let Some(over) = &config.registry_base_override {
        return Ok((over.clone(), "test"));
    }
    match registry {
        "docker.io" => Ok(("https://registry-1.docker.io".into(), "docker.io")),
        "ghcr.io" => Ok(("https://ghcr.io".into(), "ghcr.io")),
        "quay.io" => Ok(("https://quay.io".into(), "quay.io")),
        other => Err(format!("registre {other} non pris en charge")),
    }
}

struct Client {
    http: reqwest::Client,
    base: String,
    registry: &'static str,
    path: String,
    token: Option<String>,
    /// Jeton de lecture de ghcr.io (jamais envoyé à un autre hôte).
    ghcr_token: Option<String>,
    /// Compte Docker Hub (jamais envoyé à un autre hôte que auth.docker.io).
    dockerhub: Option<(String, String)>,
}

impl Client {
    async fn get(
        &self,
        url: &str,
        accept: &str,
        limit: usize,
    ) -> Result<Result<Vec<u8>, u16>, String> {
        let mut token = self.token.clone();
        for attempt in 0..2 {
            let mut request = self.http.get(url).header("Accept", accept);
            if let Some(t) = &token {
                request = request.bearer_auth(t);
            }
            let mut response = request
                .send()
                .await
                .map_err(|e| format!("registre injoignable ({})", e.without_url()))?;
            if response.status() == reqwest::StatusCode::UNAUTHORIZED && attempt == 0 {
                let challenge = response
                    .headers()
                    .get(reqwest::header::WWW_AUTHENTICATE)
                    .and_then(|v| v.to_str().ok())
                    .map(str::to_string)
                    .ok_or_else(|| "accès anonyme refusé".to_string())?;
                token = Some(self.bearer(&challenge).await?);
                continue;
            }
            if !response.status().is_success() {
                return Ok(Err(response.status().as_u16()));
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response
                .chunk()
                .await
                .map_err(|e| format!("lecture interrompue ({})", e.without_url()))?
            {
                if bytes.len() + chunk.len() > limit {
                    return Err("réponse du registre trop volumineuse".into());
                }
                bytes.extend_from_slice(&chunk);
            }
            return Ok(Ok(bytes));
        }
        Err("authentification anonyme refusée".into())
    }

    async fn bearer(&self, challenge: &str) -> Result<String, String> {
        let fields = challenge
            .strip_prefix("Bearer ")
            .ok_or_else(|| "méthode d'authentification non prise en charge".to_string())?;
        let mut realm = None;
        let mut service = None;
        let mut scope = None;
        for field in fields.split(',') {
            if let Some((k, v)) = field.trim().split_once('=') {
                let v = v.trim().trim_matches('"').to_string();
                match k {
                    "realm" => realm = Some(v),
                    "service" => service = Some(v),
                    "scope" => scope = Some(v),
                    _ => {}
                }
            }
        }
        let realm = url::Url::parse(&realm.ok_or("défi sans realm")?)
            .map_err(|_| "realm invalide".to_string())?;
        let host = realm.host_str().unwrap_or_default().to_string();
        let allowed = matches!(host.as_str(), "auth.docker.io" | "ghcr.io" | "quay.io")
            || self.registry == "test";
        if !allowed || (realm.scheme() != "https" && self.registry != "test") {
            return Err("realm d'authentification non autorisé".into());
        }
        let mut url = realm;
        {
            let mut q = url.query_pairs_mut();
            if let Some(s) = service {
                q.append_pair("service", &s);
            }
            q.append_pair(
                "scope",
                &scope.unwrap_or_else(|| format!("repository:{}:pull", self.path)),
            );
        }
        let mut request = self.http.get(url);
        if self.registry == "ghcr.io" && host == "ghcr.io" {
            if let Some(token) = &self.ghcr_token {
                request = request.basic_auth("token", Some(token));
            }
        }
        if self.registry == "docker.io" && host == "auth.docker.io" {
            if let Some((user, secret)) = &self.dockerhub {
                request = request.basic_auth(user, Some(secret));
            }
        }
        let response = request
            .send()
            .await
            .map_err(|e| format!("jeton injoignable ({})", e.without_url()))?;
        let body: serde_json::Value = response
            .json()
            .await
            .map_err(|_| "jeton illisible".to_string())?;
        body["token"]
            .as_str()
            .or_else(|| body["access_token"].as_str())
            .map(str::to_string)
            .ok_or_else(|| "aucun jeton anonyme délivré".to_string())
    }
}

/// Cherche, vérifie et télécharge un SBOM rattaché au digest. Les raisons d'inutilisabilité sont rendues telles quelles.
pub async fn find_sbom(config: &Config, target: &ScanTarget) -> Result<SbomLookup, String> {
    let (registry, path) = target
        .repository
        .split_once('/')
        .ok_or_else(|| "dépôt invalide".to_string())?;
    let (base, registry_kind) = base(config, registry)?;
    let client = Client {
        http: reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .redirect(reqwest::redirect::Policy::limited(3))
            .build()
            .map_err(|e| e.to_string())?,
        base,
        registry: registry_kind,
        path: path.to_string(),
        ghcr_token: config.ghcr_token.clone(),
        dockerhub: config.dockerhub.clone(),
        token: None,
    };
    let url = format!(
        "{}/v2/{}/referrers/{}",
        client.base, client.path, target.digest
    );
    let index = match client
        .get(&url, "application/vnd.oci.image.index.v1+json", 1024 * 1024)
        .await?
    {
        Ok(bytes) => serde_json::from_slice::<serde_json::Value>(&bytes)
            .map_err(|_| "réponse referrers illisible".to_string())?,
        Err(404) => {
            return Ok(SbomLookup::Unusable(
                "aucun SBOM rattaché : API referrers absente ou sans résultat pour ce digest"
                    .into(),
            ))
        }
        Err(status) => {
            return Ok(SbomLookup::Unusable(format!(
                "API referrers indisponible (HTTP {status})"
            )))
        }
    };
    let candidate = index["manifests"].as_array().and_then(|manifests| {
        manifests.iter().find(|m| {
            m["artifactType"]
                .as_str()
                .is_some_and(|t| SBOM_TYPES.contains(&t))
        })
    });
    let Some(candidate) = candidate else {
        return Ok(SbomLookup::Unusable(
            "aucun SBOM (CycloneDX ou SPDX) rattaché à ce digest".into(),
        ));
    };
    let artifact_type = candidate["artifactType"]
        .as_str()
        .unwrap_or_default()
        .to_string();
    let manifest_digest = candidate["digest"].as_str().unwrap_or_default();
    if !is_sha256(manifest_digest) {
        return Ok(SbomLookup::Unusable("référence de SBOM invalide".into()));
    }
    let manifest_url = format!(
        "{}/v2/{}/manifests/{manifest_digest}",
        client.base, client.path
    );
    let manifest_bytes = match client
        .get(
            &manifest_url,
            "application/vnd.oci.image.manifest.v1+json",
            1024 * 1024,
        )
        .await?
    {
        Ok(bytes) => bytes,
        Err(status) => {
            return Ok(SbomLookup::Unusable(format!(
                "manifeste du SBOM illisible (HTTP {status})"
            )))
        }
    };
    if sha256_hex(&manifest_bytes) != manifest_digest.trim_start_matches("sha256:") {
        return Ok(SbomLookup::Unusable(
            "intégrité du manifeste du SBOM non vérifiée : digest différent".into(),
        ));
    }
    let manifest: serde_json::Value = serde_json::from_slice(&manifest_bytes)
        .map_err(|_| "manifeste du SBOM illisible".to_string())?;
    // Correspondance avec le contenu analysé : le sujet du SBOM doit être exactement le digest de la plateforme demandée.
    if manifest["subject"]["digest"].as_str() != Some(target.digest.as_str()) {
        return Ok(SbomLookup::Unusable(
            "le SBOM ne correspond pas au digest et à la plateforme analysés".into(),
        ));
    }
    let layers = manifest["layers"].as_array().cloned().unwrap_or_default();
    let [layer] = layers.as_slice() else {
        return Ok(SbomLookup::Unusable(
            "SBOM sans contenu unique exploitable".into(),
        ));
    };
    let blob_digest = layer["digest"].as_str().unwrap_or_default();
    if !is_sha256(blob_digest) {
        return Ok(SbomLookup::Unusable(
            "contenu du SBOM référencé de façon invalide".into(),
        ));
    }
    let blob_url = format!("{}/v2/{}/blobs/{blob_digest}", client.base, client.path);
    let content = match client
        .get(&blob_url, "application/octet-stream", MAX_SBOM)
        .await
    {
        Ok(Ok(bytes)) => bytes,
        Ok(Err(status)) => {
            return Ok(SbomLookup::Unusable(format!(
                "contenu du SBOM indisponible (HTTP {status})"
            )))
        }
        Err(error) => {
            return Ok(SbomLookup::Unusable(format!(
                "contenu du SBOM illisible : {error}"
            )))
        }
    };
    if sha256_hex(&content) != blob_digest.trim_start_matches("sha256:") {
        return Ok(SbomLookup::Unusable(
            "intégrité du SBOM non vérifiée : digest différent".into(),
        ));
    }
    Ok(SbomLookup::Found(Sbom {
        content,
        artifact_type,
    }))
}

fn is_sha256(value: &str) -> bool {
    value
        .strip_prefix("sha256:")
        .is_some_and(|h| h.len() == 64 && h.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
}

fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
