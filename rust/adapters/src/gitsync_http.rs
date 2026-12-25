//! Déclenchement d'une synchronisation immédiate : POST sur le webhook interne de git-sync (ou d'un sidecar qui le relaie).
//! L'adresse peut contenir un jeton : elle n'est jamais journalisée ni renvoyée, seule son origine l'est.

use async_trait::async_trait;
use deployer_application::depot::SyncOutcome;
use deployer_application::RepoSync;
use std::time::Duration;

pub struct HttpGitSync {
    url: Option<url::Url>,
    problem: Option<String>,
    http: reqwest::Client,
}

impl HttpGitSync {
    pub fn new(raw: Option<&str>) -> Self {
        let (url, problem) = match raw.map(str::trim).filter(|s| !s.is_empty()) {
            None => (
                None,
                Some("DEPLOY_GITSYNC_URL n'est pas défini : aucun webhook de synchronisation immédiate n'est configuré".into()),
            ),
            Some(u) => match url::Url::parse(u) {
                Ok(p) if matches!(p.scheme(), "http" | "https") && p.host().is_some() => {
                    (Some(p), None)
                }
                _ => (None, Some("DEPLOY_GITSYNC_URL n'est pas une adresse http(s) valide".into())),
            },
        };
        Self {
            url,
            problem,
            http: reqwest::Client::builder()
                .timeout(Duration::from_secs(15))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .expect("client http"),
        }
    }
}

#[async_trait]
impl RepoSync for HttpGitSync {
    fn unavailable(&self) -> Option<String> {
        self.problem.clone()
    }

    fn target(&self) -> Option<String> {
        self.url.as_ref().map(|u| u.origin().ascii_serialization())
    }

    async fn trigger(&self) -> Result<SyncOutcome, String> {
        let url = self
            .url
            .clone()
            .ok_or_else(|| self.problem.clone().unwrap_or_default())?;
        let origin = url.origin().ascii_serialization();
        match self.http.post(url).send().await {
            Ok(r) if r.status().is_success() => Ok(SyncOutcome::default()),
            Ok(r) => Err(format!("{origin} a répondu {}", r.status().as_u16())),
            Err(e) => Err(format!(
                "{origin} injoignable ({})",
                if e.is_timeout() {
                    "délai dépassé"
                } else {
                    "connexion refusée ou interrompue"
                }
            )),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn without_a_valid_url_it_is_disabled_with_a_reason() {
        for raw in [None, Some(""), Some("ftp://x"), Some("pas une url")] {
            let s = HttpGitSync::new(raw);
            assert!(s.unavailable().is_some(), "{raw:?}");
            assert!(s.target().is_none());
        }
    }

    #[test]
    fn only_the_origin_is_exposed_never_the_path_or_token() {
        let s = HttpGitSync::new(Some("http://git-sync:8080/sync?token=secret"));
        assert!(s.unavailable().is_none());
        assert_eq!(s.target().as_deref(), Some("http://git-sync:8080"));
    }

    #[tokio::test]
    async fn a_refusal_names_the_origin_without_the_token() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        std::thread::spawn(move || {
            use std::io::{Read, Write};
            let (mut c, _) = l.accept().unwrap();
            let mut b = [0u8; 1024];
            let _ = c.read(&mut b);
            let _ =
                c.write_all(b"HTTP/1.1 500 X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
        });
        let s = HttpGitSync::new(Some(&format!("http://127.0.0.1:{port}/x?token=secret")));
        let e = s.trigger().await.unwrap_err();
        assert!(
            e.contains("500") && !e.contains("secret") && !e.contains("/x"),
            "{e}"
        );
    }
}
