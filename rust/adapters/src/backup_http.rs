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

/// Adresse de configuration normalisée : espaces, guillemets et retour chariot retirés, schéma `https://` par défaut (avec
/// avertissement : jamais la valeur, seulement le nom de la variable), slash final retiré.
pub fn normalize_url(name: &str, raw: &str) -> String {
    let u = raw
        .trim()
        .trim_matches(|c| c == '"' || c == '\'')
        .trim()
        .trim_end_matches('/');
    if u.is_empty() || u.contains("://") {
        return u.to_string();
    }
    tracing::warn!(
        variable = name,
        "adresse sans schéma (http:// ou https://) : https:// ajouté ; corrigez la configuration"
    );
    format!("https://{u}")
}

/// Étape et cause d'une erreur reqwest, sans URL ni secret (la chaîne `source()` ne porte que des causes système ou de syntaxe).
pub fn cause(e: reqwest::Error) -> String {
    let e = e.without_url();
    let step = if e.is_builder() {
        "construction de la requête"
    } else if e.is_connect() {
        "connexion"
    } else if e.is_timeout() {
        "délai dépassé"
    } else if e.is_redirect() {
        "redirection"
    } else if e.is_decode() {
        "décodage de la réponse"
    } else if e.is_body() {
        "corps de la requête ou de la réponse"
    } else if e.is_request() {
        "envoi de la requête"
    } else {
        "requête"
    };
    let mut out = step.to_string();
    let mut src: Option<&dyn std::error::Error> = std::error::Error::source(&e);
    let mut last = String::new();
    while let Some(c) = src {
        let t = c.to_string();
        if !t.is_empty() && t != last {
            out.push_str(" : ");
            out.push_str(&t);
            last = t;
        }
        src = c.source();
    }
    if out == step {
        // Pas de cause chaînée : le texte propre de l'erreur, sans « builder error » nu.
        let t = e.to_string();
        if !t.is_empty() {
            out.push_str(" : ");
            out.push_str(&t);
        }
    }
    out
}

/// Erreur de transport sans l'URL (qui pourrait porter un secret) : l'étape et la cause sous-jacente.
pub(crate) fn transport(tool: &str, e: reqwest::Error) -> BackupError {
    if e.is_timeout() {
        BackupError::Timeout
    } else if (e.is_connect() || e.is_request()) && !e.is_builder() {
        BackupError::Network(format!("{tool} : service injoignable ({})", cause(e)))
    } else {
        BackupError::Network(format!("{tool} : {}", cause(e)))
    }
}

pub(crate) struct Reply {
    pub status: u16,
    pub body: Vec<u8>,
    /// Paires `nom=valeur` des en-têtes `Set-Cookie` (sans attributs).
    pub cookies: Vec<(String, String)>,
    /// En-têtes de la réponse (noms en minuscules).
    pub headers: Vec<(String, String)>,
}

/// Envoie la requête et lit au plus `limit` octets du corps.
pub(crate) async fn send(
    tool: &str,
    req: reqwest::RequestBuilder,
    limit: usize,
) -> Result<Reply, BackupError> {
    let mut resp = req.send().await.map_err(|e| transport(tool, e))?;
    let status = resp.status().as_u16();
    let headers = resp
        .headers()
        .iter()
        .filter_map(|(n, v)| Some((n.as_str().to_lowercase(), v.to_str().ok()?.to_string())))
        .collect();
    let cookies = resp
        .headers()
        .get_all(reqwest::header::SET_COOKIE)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .filter_map(|c| c.split(';').next())
        .filter_map(|nv| nv.split_once('='))
        .map(|(n, v)| (n.trim().to_string(), v.trim().to_string()))
        .collect();
    let mut body = Vec::new();
    while let Some(chunk) = resp.chunk().await.map_err(|e| transport(tool, e))? {
        body.extend_from_slice(&chunk);
        if body.len() >= limit {
            body.truncate(limit);
            break;
        }
    }
    Ok(Reply {
        status,
        body,
        cookies,
        headers,
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_are_trimmed_unquoted_and_get_https_by_default() {
        assert_eq!(
            normalize_url("X", "databasus.example.test"),
            "https://databasus.example.test"
        );
        assert_eq!(
            normalize_url("X", "  https://d.example.test/ \r"),
            "https://d.example.test"
        );
        assert_eq!(
            normalize_url("X", "\"http://d.example.test:8080/\""),
            "http://d.example.test:8080"
        );
        assert_eq!(
            normalize_url("X", "'d.example.test/'"),
            "https://d.example.test"
        );
        assert_eq!(normalize_url("X", ""), "");
    }

    #[tokio::test]
    async fn a_request_build_error_names_the_step_and_the_cause_without_the_url() {
        let c = client(Duration::from_secs(1));
        let err = c
            .get("databasus.example.test/api/v1/sessions?secret=SECRET-URL")
            .send()
            .await
            .expect_err("sans schéma : erreur de construction");
        assert!(err.is_builder());
        let txt = cause(err);
        assert!(txt.starts_with("construction de la requête"), "{txt}");
        assert!(txt.contains("relative URL without a base"), "{txt}");
        assert!(
            !txt.contains("SECRET-URL") && !txt.contains("databasus.example"),
            "{txt}"
        );
        assert_ne!(txt, "builder error");
    }

    #[tokio::test]
    async fn an_unreachable_service_gives_a_step_not_a_bare_message() {
        let c = client(Duration::from_secs(2));
        let err = c
            .get("http://127.0.0.1:1/x?k=SECRET-URL")
            .send()
            .await
            .unwrap_err();
        let BackupError::Network(m) = transport("databasus", err) else {
            panic!("réseau attendu")
        };
        assert!(
            m.starts_with("databasus : service injoignable (connexion"),
            "{m}"
        );
        assert!(!m.contains("SECRET-URL"), "{m}");
    }
}
