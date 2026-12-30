//! Synchronisation du clone cloud-infra lu, sans sidecar : `git fetch` en lecture seule à la demande (bouton, tâche, webhook, minuteur).
//!
//! Disposition sous `dir` : `repo.git` (dépôt nu, historique tronqué à 1), `worktrees/<sha>` (une copie par révision lue) et `current`
//! (lien relatif vers le worktree courant). La bascule est atomique (nouveau lien renommé sur `current`) : une lecture voit l'ancien
//! ou le nouveau contenu, jamais un mélange. Les anciens worktrees sont conservés (`keep`) pour les lectures en cours.
//! Le jeton n'est jamais passé en argument ni dans l'adresse : il part dans un en-tête fourni par l'environnement du processus git,
//! et il est retiré de toute erreur renvoyée.

use async_trait::async_trait;
use deployer_application::depot::SyncOutcome;
use deployer_application::RepoSync;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Mutex;

#[derive(Clone)]
pub struct GitCloneConfig {
    pub url: String,
    pub branch: String,
    pub dir: PathBuf,
    pub token: Option<String>,
    /// Nombre de worktrees conservés (au moins 2 : le courant et le précédent).
    pub keep: usize,
}

impl GitCloneConfig {
    /// Variables : `DEPLOYER_REPO_GIT_URL`, `DEPLOYER_REPO_GIT_BRANCH` (main), `CLOUD_INFRA_DIR`, `DEPLOYER_REPO_GIT_TOKEN`.
    /// `Ok(None)` si `DEPLOYER_REPO_GIT_URL` est absent.
    pub fn from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<Option<Self>, String> {
        let Some(url) = env("DEPLOYER_REPO_GIT_URL") else {
            return Ok(None);
        };
        let branch = env("DEPLOYER_REPO_GIT_BRANCH").unwrap_or_else(|| "main".into());
        let dir = env("CLOUD_INFRA_DIR").ok_or(
            "CLOUD_INFRA_DIR est requis avec DEPLOYER_REPO_GIT_URL (dossier de travail du clone ; le dépôt lu est <dossier>/current)",
        )?;
        let cfg = Self {
            url,
            branch,
            dir: dir.into(),
            token: env("DEPLOYER_REPO_GIT_TOKEN"),
            keep: 3,
        };
        cfg.check()?;
        Ok(Some(cfg))
    }

    fn check(&self) -> Result<(), String> {
        let u = url::Url::parse(&self.url)
            .map_err(|_| "DEPLOYER_REPO_GIT_URL n'est pas une adresse valide".to_string())?;
        if !matches!(u.scheme(), "https" | "http" | "ssh" | "file") {
            return Err("DEPLOYER_REPO_GIT_URL : schéma https, ssh ou file attendu".into());
        }
        if !u.username().is_empty() || u.password().is_some() {
            return Err("DEPLOYER_REPO_GIT_URL ne doit pas contenir d'identifiants : utiliser DEPLOYER_REPO_GIT_TOKEN".into());
        }
        let ok = !self.branch.is_empty()
            && !self.branch.starts_with(['-', '/'])
            && !self.branch.contains("..")
            && self
                .branch
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "._/-".contains(c));
        if !ok {
            return Err("DEPLOYER_REPO_GIT_BRANCH invalide".into());
        }
        Ok(())
    }

    /// Dépôt lu : le lien `current` du dossier de travail (`CLOUD_INFRA_DIR`).
    pub fn current(&self) -> PathBuf {
        self.dir.join("current")
    }
}

pub struct GitCloneSync {
    cfg: GitCloneConfig,
    /// Une seule synchronisation à la fois : les demandes simultanées s'enchaînent (la seconde ne fait que constater).
    lock: Mutex<()>,
    /// Fin de la dernière synchronisation réussie : c'est elle, pas la date du commit, qui dit si le clone est frais.
    last_ok: std::sync::Mutex<Option<chrono::DateTime<chrono::Utc>>>,
}

impl GitCloneSync {
    pub fn new(cfg: GitCloneConfig) -> Self {
        Self {
            cfg,
            lock: Mutex::new(()),
            last_ok: std::sync::Mutex::new(None),
        }
    }

    fn redact(&self, s: &str) -> String {
        let mut out = s.to_string();
        if let Some(t) = self.cfg.token.as_deref().filter(|t| t.len() >= 4) {
            out = out.replace(t, "***");
            let b = base64_basic(t);
            out = out.replace(&b, "***");
        }
        out.trim().chars().take(400).collect()
    }

    async fn git(&self, args: &[&str], git_dir: Option<&Path>) -> Result<String, String> {
        let mut c = Command::new("git");
        c.args(["-c", "safe.directory=*"]);
        if let Some(d) = git_dir {
            c.arg("--git-dir").arg(d);
        }
        c.args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .stdin(Stdio::null())
            .kill_on_drop(true);
        if let Some(t) = &self.cfg.token {
            c.env("GIT_CONFIG_COUNT", "1")
                .env("GIT_CONFIG_KEY_0", "http.extraHeader")
                .env(
                    "GIT_CONFIG_VALUE_0",
                    format!("Authorization: Basic {}", base64_basic(t)),
                );
        }
        let out = tokio::time::timeout(Duration::from_secs(120), c.output())
            .await
            .map_err(|_| "git : délai dépassé".to_string())?
            .map_err(|e| format!("git indisponible ({e})"))?;
        if out.status.success() {
            Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
        } else {
            Err(format!(
                "git {} a échoué : {}",
                args.first().copied().unwrap_or(""),
                self.redact(&String::from_utf8_lossy(&out.stderr))
            ))
        }
    }

    fn worktree_of_current(&self) -> Option<String> {
        let real = std::fs::canonicalize(self.cfg.current()).ok()?;
        Some(real.file_name()?.to_string_lossy().into_owned())
    }

    async fn run(&self) -> Result<SyncOutcome, String> {
        let _g = self.lock.lock().await;
        let root = &self.cfg.dir;
        let repo = root.join("repo.git");
        let wts = root.join("worktrees");
        std::fs::create_dir_all(&wts)
            .map_err(|e| format!("dossier de synchronisation inutilisable ({e})"))?;
        if !repo.join("HEAD").exists() {
            self.git(
                &["init", "--bare", "--quiet", &repo.to_string_lossy()],
                None,
            )
            .await?;
        }
        let refspec = format!("+refs/heads/{}:refs/sync/head", self.cfg.branch);
        // Historique complet (la page Images Docker lit l'historique Git des fichiers). Un dépôt devenu superficiel par une
        // ancienne synchronisation (`--depth 1`) est complété une fois par `--unshallow`, puis les récupérations restent incrémentales.
        let mut fetch = vec!["fetch", "--quiet", "--no-tags"];
        if repo.join("shallow").exists() {
            fetch.push("--unshallow");
        }
        fetch.extend(["--", self.cfg.url.as_str(), refspec.as_str()]);
        self.git(&fetch, Some(&repo)).await?;
        let sha = self
            .git(
                &["rev-parse", "--verify", "refs/sync/head^{commit}"],
                Some(&repo),
            )
            .await?;
        if sha.len() < 40 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
            return Err("git a renvoyé une révision illisible".into());
        }
        let target = wts.join(&sha);
        if self.worktree_of_current().as_deref() == Some(sha.as_str()) && target.is_dir() {
            return Ok(SyncOutcome {
                sha: Some(sha),
                changed: Some(false),
            });
        }
        if !target.join(".git").exists() {
            let _ = std::fs::remove_dir_all(&target);
            if let Err(e) = self
                .git(
                    &[
                        "worktree",
                        "add",
                        "--detach",
                        "--force",
                        &target.to_string_lossy(),
                        &sha,
                    ],
                    Some(&repo),
                )
                .await
            {
                let _ = std::fs::remove_dir_all(&target);
                let _ = self.git(&["worktree", "prune"], Some(&repo)).await;
                return Err(e);
            }
        }
        switch_link(root, &sha).map_err(|e| format!("bascule du lien current impossible ({e})"))?;
        self.prune(&repo, &wts, &sha).await;
        Ok(SyncOutcome {
            sha: Some(sha),
            changed: Some(true),
        })
    }

    /// Supprime les worktrees les plus anciens au-delà de `keep`, sans jamais toucher au courant.
    async fn prune(&self, repo: &Path, wts: &Path, current: &str) {
        let Ok(rd) = std::fs::read_dir(wts) else {
            return;
        };
        let mut all: Vec<(std::time::SystemTime, PathBuf)> = rd
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy() != current)
            .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
            .collect();
        all.sort_by_key(|a| std::cmp::Reverse(a.0));
        for (_, p) in all.into_iter().skip(self.cfg.keep.max(2) - 1) {
            let r = self
                .git(
                    &["worktree", "remove", "--force", &p.to_string_lossy()],
                    Some(repo),
                )
                .await;
            if r.is_err() {
                let _ = std::fs::remove_dir_all(&p);
            }
        }
        let _ = self.git(&["worktree", "prune"], Some(repo)).await;
    }
}

/// Bascule atomique : un lien relatif temporaire est renommé sur `current`.
fn switch_link(root: &Path, sha: &str) -> std::io::Result<()> {
    let tmp = root.join("current.new");
    let _ = std::fs::remove_file(&tmp);
    #[cfg(unix)]
    std::os::unix::fs::symlink(Path::new("worktrees").join(sha), &tmp)?;
    #[cfg(not(unix))]
    return Err(std::io::Error::other("liens symboliques requis (Unix)"));
    #[cfg(unix)]
    std::fs::rename(&tmp, root.join("current"))
}

fn base64_basic(token: &str) -> String {
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"))
}

/// Aucune synchronisation configurée (`DEPLOYER_REPO_GIT_URL` absent) : le clone lu est géré à la main ou lu en direct.
pub struct NoSync;

#[async_trait]
impl RepoSync for NoSync {
    fn unavailable(&self) -> Option<String> {
        Some("DEPLOYER_REPO_GIT_URL n'est pas défini : aucune synchronisation du dépôt n'est configurée".into())
    }

    fn target(&self) -> Option<String> {
        None
    }

    async fn trigger(&self) -> Result<SyncOutcome, String> {
        Err(self.unavailable().unwrap_or_default())
    }
}

#[async_trait]
impl RepoSync for GitCloneSync {
    fn unavailable(&self) -> Option<String> {
        None
    }

    fn target(&self) -> Option<String> {
        url::Url::parse(&self.cfg.url)
            .ok()
            .map(|u| u.origin().ascii_serialization())
            .filter(|o| o != "null")
    }

    async fn trigger(&self) -> Result<SyncOutcome, String> {
        let out = self.run().await?;
        *self.last_ok.lock().unwrap() = Some(chrono::Utc::now());
        Ok(out)
    }

    fn last_success(&self) -> Option<chrono::DateTime<chrono::Utc>> {
        *self.last_ok.lock().unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command as Std;

    fn git(dir: &Path, args: &[&str]) {
        let s = Std::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "commit.gpgsign=false",
                "-C",
            ])
            .arg(dir)
            .args(args)
            .status()
            .unwrap();
        assert!(s.success(), "{args:?}");
    }

    fn origin_with(file: &str, content: &str, msg: &str) -> tempfile::TempDir {
        let o = tempfile::tempdir().unwrap();
        git(o.path(), &["init", "-q", "-b", "main"]);
        std::fs::create_dir_all(o.path().join("src")).unwrap();
        std::fs::write(o.path().join(file), content).unwrap();
        git(o.path(), &["add", "."]);
        git(o.path(), &["commit", "-q", "-m", msg]);
        o
    }

    fn cfg(origin: &Path, dir: &Path) -> GitCloneConfig {
        GitCloneConfig {
            url: format!("file://{}", origin.display()),
            branch: "main".into(),
            dir: dir.into(),
            token: None,
            keep: 2,
        }
    }

    #[test]
    fn configuration_is_checked_and_secrets_stay_out_of_the_url() {
        fn env<'a>(m: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
            move |k: &str| m.iter().find(|(a, _)| *a == k).map(|(_, v)| v.to_string())
        }
        assert!(GitCloneConfig::from_env(&env(&[])).unwrap().is_none());
        assert!(
            GitCloneConfig::from_env(&env(&[("DEPLOYER_REPO_GIT_URL", "https://h/r.git")]))
                .is_err()
        );
        let ok = [
            ("DEPLOYER_REPO_GIT_URL", "https://github.com/o/r.git"),
            ("CLOUD_INFRA_DIR", "/data/repo"),
        ];
        let c = GitCloneConfig::from_env(&env(&ok)).unwrap().unwrap();
        assert_eq!(c.current(), PathBuf::from("/data/repo/current"));
        let creds = [
            ("DEPLOYER_REPO_GIT_URL", "https://u:p@github.com/o/r.git"),
            ("CLOUD_INFRA_DIR", "/d"),
        ];
        assert!(GitCloneConfig::from_env(&env(&creds)).is_err());
        let bad = [
            ("DEPLOYER_REPO_GIT_URL", "https://h/r.git"),
            ("CLOUD_INFRA_DIR", "/d"),
            ("DEPLOYER_REPO_GIT_BRANCH", "--upload-pack=x"),
        ];
        assert!(GitCloneConfig::from_env(&env(&bad)).is_err());
    }

    #[tokio::test]
    async fn first_sync_clones_then_follows_new_commits_atomically() {
        let origin = origin_with("src/a.txt", "un", "premier");
        let dir = tempfile::tempdir().unwrap();
        let s = GitCloneSync::new(cfg(origin.path(), dir.path()));
        let first = s.trigger().await.unwrap();
        assert_eq!(first.changed, Some(true));
        let cur = dir.path().join("current");
        assert_eq!(
            std::fs::read_to_string(cur.join("src/a.txt")).unwrap(),
            "un"
        );
        let rev = crate::repo_revision::read_revision(&cur).unwrap();
        assert_eq!(Some(rev.sha.clone()), first.sha);
        assert_eq!(rev.cible.as_deref(), Some(rev.sha.as_str()));

        // rien de neuf : aucune bascule
        assert_eq!(s.trigger().await.unwrap().changed, Some(false));

        // un nouveau commit est repris, l'ancien worktree reste lisible
        std::fs::write(origin.path().join("src/a.txt"), "deux").unwrap();
        git(origin.path(), &["commit", "-q", "-am", "second"]);
        let second = s.trigger().await.unwrap();
        assert_eq!(second.changed, Some(true));
        assert_ne!(second.sha, first.sha);
        assert_eq!(
            std::fs::read_to_string(cur.join("src/a.txt")).unwrap(),
            "deux"
        );
        let old = dir.path().join("worktrees").join(first.sha.unwrap());
        assert_eq!(
            std::fs::read_to_string(old.join("src/a.txt")).unwrap(),
            "un"
        );
    }

    #[tokio::test]
    async fn old_worktrees_are_pruned_and_concurrent_calls_agree() {
        let origin = origin_with("src/a.txt", "0", "c0");
        let dir = tempfile::tempdir().unwrap();
        let s = std::sync::Arc::new(GitCloneSync::new(cfg(origin.path(), dir.path())));
        let (a, b) = tokio::join!(s.trigger(), s.trigger());
        let (a, b) = (a.unwrap(), b.unwrap());
        assert_eq!(a.sha, b.sha);
        assert_eq!(
            [a.changed, b.changed]
                .iter()
                .filter(|c| **c == Some(true))
                .count(),
            1
        );
        for i in 1..=4 {
            std::fs::write(origin.path().join("src/a.txt"), i.to_string()).unwrap();
            git(origin.path(), &["commit", "-q", "-am", "c"]);
            tokio::time::sleep(Duration::from_millis(15)).await;
            s.trigger().await.unwrap();
        }
        let n = std::fs::read_dir(dir.path().join("worktrees"))
            .unwrap()
            .count();
        assert_eq!(n, 2, "le courant et un précédent seulement");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("current/src/a.txt")).unwrap(),
            "4"
        );
    }

    #[tokio::test]
    async fn a_failing_fetch_keeps_the_current_clone_and_hides_the_token() {
        let origin = origin_with("src/a.txt", "un", "premier");
        let dir = tempfile::tempdir().unwrap();
        let mut c = cfg(origin.path(), dir.path());
        let s = GitCloneSync::new(c.clone());
        s.trigger().await.unwrap();
        c.url = "file:///n/existe/pas".into();
        c.token = Some("jeton-secret-123".into());
        let bad = GitCloneSync::new(c);
        let e = bad.trigger().await.unwrap_err();
        assert!(
            e.contains("fetch") && !e.contains("jeton-secret-123"),
            "{e}"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("current/src/a.txt")).unwrap(),
            "un"
        );
    }
}
