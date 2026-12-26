//! Sonde du service sur lui-même et identité Coolify (redéploiement du deployer par lui-même).

use async_trait::async_trait;
use deployer_application::deploy::{SelfIdentity, SelfProbe};
use std::sync::Arc;

/// Interroge le `/healthz` de l'écoute de l'interface (`DEPLOYER_LISTEN`) en local et en lit la version.
pub struct LocalHealthz {
    pub port: u16,
}

#[async_trait]
impl SelfProbe for LocalHealthz {
    async fn healthz_version(&self) -> Result<String, String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let probe = async {
            let mut s = tokio::net::TcpStream::connect(format!("127.0.0.1:{}", self.port))
                .await
                .map_err(|e| e.to_string())?;
            s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")
                .await
                .map_err(|e| e.to_string())?;
            let mut buf = String::new();
            s.read_to_string(&mut buf)
                .await
                .map_err(|e| e.to_string())?;
            let (head, body) = buf.split_once("\r\n\r\n").unwrap_or((&buf, ""));
            let line = head.lines().next().unwrap_or("");
            if !line.contains(" 200") {
                return Err(format!("HTTP : {line}"));
            }
            let v: serde_json::Value = serde_json::from_str(body).map_err(|e| e.to_string())?;
            v["version"]
                .as_str()
                .map(str::to_string)
                .ok_or_else(|| "/healthz sans version".to_string())
        };
        tokio::time::timeout(std::time::Duration::from_secs(4), probe)
            .await
            .map_err(|_| "délai dépassé".to_string())?
    }
}

/// Identité du service : l'uuid de la ressource Coolify que Coolify injecte (`COOLIFY_RESOURCE_UUID`), à défaut le nom du conteneur
/// (`COOLIFY_CONTAINER_NAME`, qui contient cet uuid). Sans l'un ni l'autre, aucune ressource n'est reconnue comme « soi-même ».
pub fn identity(
    env: &dyn Fn(&str) -> Option<String>,
    listen: &str,
    version: &str,
) -> Option<SelfIdentity> {
    let resource_uuid = env("COOLIFY_RESOURCE_UUID").filter(|v| !v.trim().is_empty());
    let container_name = env("COOLIFY_CONTAINER_NAME").filter(|v| !v.trim().is_empty());
    if resource_uuid.is_none() && container_name.is_none() {
        return None;
    }
    let port = listen.rsplit(':').next()?.parse().ok()?;
    Some(SelfIdentity {
        resource_uuid,
        container_name,
        version: version.to_string(),
        probe: Arc::new(LocalHealthz { port }),
    })
}
