//! Client HTTP Coolify en lecture seule (GET uniquement). Le jeton n'est jamais journalisé.

use async_trait::async_trait;
use deployer_application::CoolifyReader;
use deployer_domain::{CoolifyInventory, CoolifyKind, CoolifyResource};
use serde::Deserialize;
use std::collections::BTreeMap;
use std::time::Duration;

#[derive(Clone)]
pub struct TeamAccess {
    pub base: String,
    pub token: String,
}

pub struct HttpCoolify {
    teams: BTreeMap<String, TeamAccess>,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct Item {
    uuid: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    status: Option<String>,
}

/// Même normalisation que le deployer Go : tolère `/`, `/api` et `/api/v1` en fin d'URL.
pub fn normalize_base(base: &str) -> String {
    let mut b = base.trim().trim_end_matches('/').to_string();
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
        Self { teams, http }
    }

    /// `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN` pour chaque équipe demandée (convention du proxy Go).
    pub fn from_env(team_names: &[String]) -> Self {
        let mut teams = BTreeMap::new();
        for t in team_names {
            let key = t.to_uppercase().replace('-', "_");
            if let (Ok(url), Ok(token)) = (
                std::env::var(format!("COOLIFY_{key}_URL")),
                std::env::var(format!("COOLIFY_{key}_TOKEN")),
            ) {
                teams.insert(
                    t.clone(),
                    TeamAccess {
                        base: normalize_base(&url),
                        token,
                    },
                );
            }
        }
        Self::new(teams)
    }

    async fn list(
        &self,
        a: &TeamAccess,
        path: &str,
        kind: CoolifyKind,
    ) -> Result<Vec<CoolifyResource>, String> {
        let resp = self
            .http
            .get(format!("{}{}", a.base, path))
            .bearer_auth(&a.token)
            .header("Accept", "application/json")
            .send()
            .await
            .map_err(|_| format!("GET {path} : réseau"))?;
        let code = resp.status();
        if !code.is_success() {
            let hint = if code.as_u16() == 403 {
                " (liste d'IP autorisées de Coolify ?)"
            } else {
                ""
            };
            return Err(format!("GET {path} : HTTP {}{hint}", code.as_u16()));
        }
        let items: Vec<Item> = resp
            .json()
            .await
            .map_err(|_| format!("GET {path} : réponse illisible"))?;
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
}

#[async_trait]
impl CoolifyReader for HttpCoolify {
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

#[cfg(test)]
mod tests {
    use super::*;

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
}
