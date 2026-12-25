//! Aide commune aux clients HTTP des outils de sauvegarde : jamais l'URL ni un secret dans une erreur.

use deployer_application::backups::BackupError;
use reqwest::Method;
use serde_json::Value;
use std::time::Duration;

pub(crate) fn client(timeout: Duration) -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(timeout)
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("client HTTP")
}

/// Erreur de transport sans l'URL (qui pourrait porter un secret).
pub(crate) fn transport(tool: &str, e: reqwest::Error) -> BackupError {
    let e = e.without_url();
    if e.is_timeout() {
        BackupError::Timeout
    } else if e.is_connect() || e.is_request() {
        BackupError::Network(format!("{tool} : service injoignable"))
    } else {
        BackupError::Network(format!("{tool} : {e}"))
    }
}

pub(crate) struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
}

/// Envoie la requête et lit au plus `limit` octets du corps.
pub(crate) async fn send(
    tool: &str,
    req: reqwest::RequestBuilder,
    limit: usize,
) -> Result<Reply, BackupError> {
    let mut resp = req.send().await.map_err(|e| transport(tool, e))?;
    let status = resp.status().as_u16();
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| transport(tool, e))? {
        body.extend_from_slice(&chunk);
        if body.len() >= limit {
            body.truncate(limit);
            break;
        }
    }
    Ok(Reply { status, body })
}

pub(crate) fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// Échappement d'un segment de chemin.
pub(crate) fn path_escape(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

pub(crate) fn json_of<T: serde::de::DeserializeOwned>(
    tool: &str,
    body: &[u8],
) -> Result<T, BackupError> {
    serde_json::from_slice(body)
        .map_err(|_| BackupError::Network(format!("{tool} : réponse illisible")))
}

#[allow(dead_code)]
pub(crate) fn method(m: &str) -> Method {
    Method::from_bytes(m.as_bytes()).expect("méthode HTTP")
}

#[allow(dead_code)]
pub(crate) type Json = Value;
