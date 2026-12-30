//! Publication d'une pull request sur GitHub (API REST) : branche, **un seul commit** (API « git data ») et pull request.
//!
//! Garanties : aucun push sur la branche de base (la branche proposée doit être sous `liens-coolify/`, `liens-keycloak/`, `confirmations/` (ou l'ancien `conformite/`) et différer de la base) ; le
//! jeton ne vit que dans ce client (jamais dans une erreur, un journal ni `status`) ; avant d'écrire, chaque fichier est relu sur la
//! base distante et doit être identique à ce que l'interface a lu, sinon rien n'est créé (`Diverged`).

use crate::backup_http::{client, path_escape, truncate};
use async_trait::async_trait;
use deployer_application::confirmations::{
    Proposal, ProposedPullRequest, PublishError, PublisherStatus, PullRequestPublisher,
};
use reqwest::{Method, StatusCode};
use serde_json::{json, Value};
use std::time::Duration;

pub const DEFAULT_API: &str = "https://api.github.com";
/// Préfixes autorisés : liens Coolify, confirmations, et `conformite/` (anciennes branches, compatibilité). Pas de joker.
const BRANCH_PREFIXES: [&str; 5] = [
    "images-docker/",
    "liens-coolify/",
    "liens-keycloak/",
    "confirmations/",
    "conformite/",
];

pub struct GithubPullRequests {
    api: String,
    repo: String,
    base: String,
    token: Option<String>,
    http: reqwest::Client,
}

impl GithubPullRequests {
    /// `repo` : « propriétaire/nom » ; `token` absent = publication désactivée (voir `status`).
    pub fn new(api: &str, repo: &str, base: &str, token: Option<String>) -> Self {
        Self {
            api: api.trim().trim_end_matches('/').to_string(),
            repo: repo.trim().to_string(),
            base: base.trim().to_string(),
            token: token
                .map(|t| t.trim().to_string())
                .filter(|t| !t.is_empty()),
            http: client(Duration::from_secs(30)),
        }
    }

    fn repo_problem(&self) -> Option<String> {
        let ok = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        match self.repo.split_once('/') {
            Some((o, n)) if ok(o) && ok(n) => None,
            _ => Some("DEPLOY_GITHUB_REPO doit valoir « propriétaire/dépôt »".into()),
        }
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        raw: bool,
        body: Option<Value>,
    ) -> Result<(StatusCode, String), PublishError> {
        let token = self.token.as_deref().unwrap_or_default();
        let mut req = self
            .http
            .request(method, format!("{}/repos/{}{path}", self.api, self.repo))
            .bearer_auth(token)
            .header("User-Agent", "cloud-infra-deployer")
            .header("X-GitHub-Api-Version", "2022-11-28")
            .header(
                "Accept",
                if raw {
                    "application/vnd.github.raw+json"
                } else {
                    "application/vnd.github+json"
                },
            );
        if let Some(b) = body {
            req = req.json(&b);
        }
        let r = req
            .send()
            .await
            .map_err(|_| PublishError::Remote("GitHub injoignable".into()))?;
        let status = r.status();
        let text = r.text().await.unwrap_or_default();
        Ok((status, text))
    }

    /// Appel qui doit réussir : sinon une erreur lisible, sans corps de requête ni jeton.
    async fn ok(
        &self,
        what: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, PublishError> {
        let (status, text) = self.call(method, path, false, body).await?;
        if status.is_success() {
            return serde_json::from_str(&text)
                .map_err(|_| PublishError::Remote(format!("{what} : réponse GitHub illisible")));
        }
        Err(PublishError::Remote(failure(what, status, &text)))
    }
}

fn failure(what: &str, status: StatusCode, text: &str) -> String {
    let msg = serde_json::from_str::<Value>(text)
        .ok()
        .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(String::from))
        .unwrap_or_default();
    let hint = match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            " (jeton refusé : droits Contents et Pull requests en écriture requis sur le dépôt)"
        }
        StatusCode::NOT_FOUND => " (dépôt ou ressource introuvable, ou jeton sans accès au dépôt)",
        _ => "",
    };
    format!(
        "{what} : GitHub a répondu {}{hint} {}",
        status.as_u16(),
        truncate(&msg, 200)
    )
    .trim()
    .to_string()
}

fn field<'a>(v: &'a Value, path: &[&str], what: &str) -> Result<&'a str, PublishError> {
    path.iter()
        .try_fold(v, |v, k| v.get(*k))
        .and_then(|v| v.as_str())
        .ok_or_else(|| PublishError::Remote(format!("{what} : réponse GitHub inattendue")))
}

#[async_trait]
impl PullRequestPublisher for GithubPullRequests {
    fn status(&self) -> PublisherStatus {
        let raison = if self.token.is_none() {
            Some("DEPLOY_GITHUB_TOKEN n'est pas défini (jeton fine-grained avec Contents et Pull requests en écriture sur le dépôt)".to_string())
        } else {
            self.repo_problem()
        };
        PublisherStatus {
            disponible: raison.is_none(),
            raison,
            depot: self.repo.clone(),
            base: self.base.clone(),
        }
    }

    async fn propose(&self, p: &Proposal) -> Result<ProposedPullRequest, PublishError> {
        let st = self.status();
        if !st.disponible {
            return Err(PublishError::Unavailable(st.raison.unwrap_or_default()));
        }
        if !BRANCH_PREFIXES.iter().any(|x| p.branch.starts_with(x))
            || p.branch == self.base
            || p.branch.contains("..")
        {
            return Err(PublishError::Remote(format!(
                "branche refusée : « {} » (les propositions vivent sous {})",
                p.branch,
                BRANCH_PREFIXES.join(" ou ")
            )));
        }
        // 1. Tête de la base et son arbre.
        let base = self
            .ok(
                "branche de base",
                Method::GET,
                &format!("/git/ref/heads/{}", path_escape(&self.base)),
                None,
            )
            .await?;
        let base_sha = field(&base, &["object", "sha"], "branche de base")?.to_string();
        let commit = self
            .ok(
                "commit de base",
                Method::GET,
                &format!("/git/commits/{base_sha}"),
                None,
            )
            .await?;
        let tree_sha = field(&commit, &["tree", "sha"], "commit de base")?.to_string();
        // 2. Les fichiers distants sont ceux que l'interface a lus.
        for c in &p.changes {
            let path: String = c
                .path
                .split('/')
                .map(path_escape)
                .collect::<Vec<_>>()
                .join("/");
            let (status, text) = self
                .call(
                    Method::GET,
                    &format!("/contents/{path}?ref={base_sha}"),
                    true,
                    None,
                )
                .await?;
            // Création d'un fichier : absent de la base distante, `before` vide.
            if status == reqwest::StatusCode::NOT_FOUND && c.before.is_empty() {
                continue;
            }
            if !status.is_success() {
                return Err(PublishError::Remote(failure(&c.path, status, &text)));
            }
            if text != c.before {
                return Err(PublishError::Diverged(format!(
                    "{} a changé sur GitHub depuis la lecture du dépôt monté : mettez le clone à jour (git pull) puis recommencez",
                    c.path
                )));
            }
        }
        // 3. Un arbre, un commit, une branche, une pull request.
        let entries: Vec<Value> = p
            .changes
            .iter()
            .map(|c| json!({"path": c.path, "mode": "100644", "type": "blob", "content": c.after}))
            .collect();
        let tree = self
            .ok(
                "arbre",
                Method::POST,
                "/git/trees",
                Some(json!({"base_tree": tree_sha, "tree": entries})),
            )
            .await?;
        let new_tree = field(&tree, &["sha"], "arbre")?.to_string();
        let new_commit = self
            .ok(
                "commit",
                Method::POST,
                "/git/commits",
                Some(json!({"message": p.commit_message, "tree": new_tree, "parents": [base_sha]})),
            )
            .await?;
        let commit_sha = field(&new_commit, &["sha"], "commit")?.to_string();
        self.ok(
            "branche",
            Method::POST,
            "/git/refs",
            Some(json!({"ref": format!("refs/heads/{}", p.branch), "sha": commit_sha})),
        )
        .await?;
        let pr = self
            .ok(
                "pull request",
                Method::POST,
                "/pulls",
                Some(
                    json!({"title": p.title, "head": p.branch, "base": self.base, "body": p.body}),
                ),
            )
            .await;
        match pr {
            Ok(pr) => Ok(ProposedPullRequest {
                url: field(&pr, &["html_url"], "pull request")?.to_string(),
                number: pr
                    .get("number")
                    .and_then(|n| n.as_u64())
                    .unwrap_or_default(),
                branch: p.branch.clone(),
            }),
            Err(e) => {
                // Branche orpheline : on la retire pour qu'un nouvel essai reparte propre (au mieux).
                let _ = self
                    .call(
                        Method::DELETE,
                        &format!(
                            "/git/refs/heads/{}",
                            p.branch
                                .split('/')
                                .map(path_escape)
                                .collect::<Vec<_>>()
                                .join("/")
                        ),
                        false,
                        None,
                    )
                    .await;
                Err(e)
            }
        }
    }
}
