//! Client du worker Trivy : API HTTP authentifiée par jeton porteur. Le jeton ne figure jamais dans une erreur ni un journal.

use async_trait::async_trait;
use deployer_application::images::ImageScanner;
use deployer_domain::docker_images::scan::{
    SbomOutcome, ScanReport, ScanTarget, WorkerScanRequest,
};
use std::time::Duration;
use url::Url;

const MAX_RESPONSE: usize = 32 * 1024 * 1024;

pub struct HttpTrivyWorker {
    http: reqwest::Client,
    base: Url,
    token: String,
}

impl HttpTrivyWorker {
    /// `url` : origine du worker. HTTPS est exigé, sauf pour une boucle locale ou si `allow_http` reconnaît explicitement que le
    /// réseau traversé est déjà chiffré (VPN Headscale).
    pub fn new(url: &str, token: &str, allow_http: bool) -> Result<Self, String> {
        if token.len() < 32 {
            return Err("DEPLOYER_TRIVY_WORKER_TOKEN trop court (32 caractères au moins)".into());
        }
        let base = Url::parse(url).map_err(|_| "DEPLOYER_TRIVY_WORKER_URL invalide".to_string())?;
        if base.username() != ""
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
        {
            return Err(
                "DEPLOYER_TRIVY_WORKER_URL ne doit contenir ni identifiants, ni paramètres".into(),
            );
        }
        let loopback = matches!(base.host_str(), Some("localhost" | "127.0.0.1" | "[::1]"));
        match base.scheme() {
            "https" => {}
            "http" if loopback || allow_http => {}
            "http" => {
                return Err("DEPLOYER_TRIVY_WORKER_URL en http refusée : utilisez https, ou DEPLOYER_TRIVY_WORKER_ALLOW_HTTP=true si le réseau est déjà chiffré (VPN)".into())
            }
            _ => return Err("DEPLOYER_TRIVY_WORKER_URL : schéma http(s) attendu".into()),
        }
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(25 * 60))
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| e.to_string())?;
        Ok(Self {
            http,
            base,
            token: token.to_string(),
        })
    }

    async fn call<T: serde::de::DeserializeOwned>(
        &self,
        path: &str,
        target: &ScanTarget,
    ) -> Result<T, String> {
        let url = self
            .base
            .join(path)
            .map_err(|_| "URL du worker invalide".to_string())?;
        let mut response = self
            .http
            .post(url)
            .bearer_auth(&self.token)
            .json(&WorkerScanRequest {
                target: target.clone(),
            })
            .send()
            .await
            .map_err(|e| format!("worker Trivy injoignable ({})", e.without_url()))?;
        let status = response.status();
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|e| format!("réponse du worker interrompue ({})", e.without_url()))?
        {
            if bytes.len() + chunk.len() > MAX_RESPONSE {
                return Err("réponse du worker trop volumineuse".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        if !status.is_success() {
            let message = serde_json::from_slice::<serde_json::Value>(&bytes)
                .ok()
                .and_then(|v| v["error"].as_str().map(str::to_string))
                .unwrap_or_default();
            return Err(match status.as_u16() {
                401 => "worker Trivy : authentification refusée (jeton)".to_string(),
                _ if message.is_empty() => format!("worker Trivy : réponse HTTP {status}"),
                _ => format!("worker Trivy : {message}"),
            });
        }
        serde_json::from_slice(&bytes).map_err(|_| "réponse du worker illisible".to_string())
    }
}

#[async_trait]
impl ImageScanner for HttpTrivyWorker {
    async fn scan_sbom(&self, target: &ScanTarget) -> Result<SbomOutcome, String> {
        self.call("v1/sbom-scan", target).await
    }

    async fn scan_image(&self, target: &ScanTarget) -> Result<ScanReport, String> {
        self.call("v1/image-scan", target).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TOKEN: &str = "0123456789abcdef0123456789abcdef";

    #[test]
    fn exige_https_hors_boucle_locale_sauf_reseau_declare_chiffre() {
        assert!(HttpTrivyWorker::new("https://worker.example", TOKEN, false).is_ok());
        assert!(HttpTrivyWorker::new("http://127.0.0.1:8090", TOKEN, false).is_ok());
        assert!(HttpTrivyWorker::new("http://worker.internal:8090", TOKEN, false).is_err());
        assert!(HttpTrivyWorker::new("http://worker.internal:8090", TOKEN, true).is_ok());
        assert!(HttpTrivyWorker::new("https://u:p@worker.example", TOKEN, false).is_err());
        assert!(HttpTrivyWorker::new("https://worker.example", "court", false).is_err());
        assert!(HttpTrivyWorker::new("ftp://worker.example", TOKEN, false).is_err());
    }

    #[tokio::test]
    async fn les_erreurs_ne_contiennent_jamais_le_jeton() {
        use axum::routing::post;
        let app = axum::Router::new().route(
            "/v1/image-scan",
            post(|| async { (axum::http::StatusCode::UNAUTHORIZED, "{}") }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let client = HttpTrivyWorker::new(&format!("http://{addr}"), TOKEN, false).unwrap();
        let target = ScanTarget {
            repository: "docker.io/library/redis".into(),
            digest: format!("sha256:{}", "a".repeat(64)),
            platform: "linux/amd64".into(),
        };
        let error = client.scan_image(&target).await.unwrap_err();
        assert!(
            error.contains("authentification refusée") && !error.contains(TOKEN),
            "{error}"
        );
        let unreachable = HttpTrivyWorker::new("http://127.0.0.1:1", TOKEN, false).unwrap();
        let error = unreachable.scan_sbom(&target).await.unwrap_err();
        assert!(
            !error.contains(TOKEN) && !error.contains("127.0.0.1:1/"),
            "{error}"
        );
    }
}
