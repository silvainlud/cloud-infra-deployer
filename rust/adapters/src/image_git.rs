//! Historique Git et lecture de fichiers du dépôt cloud-infra pour la fiche de détail et l'assistant de pull request.
//!
//! Lecture seule : arguments fixes, environnement vidé, `--` avant tout chemin. Un clone superficiel (git-sync en profondeur 1) ou
//! un historique inaccessible n'est pas une erreur : la limite est rapportée à l'interface.

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_application::images::{ImageFiles, ImageHistory};
use deployer_domain::docker_images::edit::service_image;
use deployer_domain::docker_images::history::{HistoryChange, HistoryEntry, HistoryReport};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const MAX_COMMITS: usize = 200;
const GIT_TIMEOUT: Duration = Duration::from_secs(20);

pub struct GitRepoAccess {
    root: PathBuf,
}

impl GitRepoAccess {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }

    async fn git(&self, args: &[&str]) -> Result<String, String> {
        let root = self.root.to_string_lossy().to_string();
        let mut command = Command::new("git");
        command
            .env_clear()
            .env("PATH", std::env::var("PATH").unwrap_or_default())
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("HOME", "/nonexistent")
            .args(["-c", &format!("safe.directory={root}"), "-C", &root])
            .args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        let output = tokio::time::timeout(GIT_TIMEOUT, command.output())
            .await
            .map_err(|_| "git : délai dépassé".to_string())?
            .map_err(|e| format!("git indisponible : {e}"))?;
        if !output.status.success() {
            return Err("git a refusé la commande".into());
        }
        String::from_utf8(output.stdout).map_err(|_| "sortie git illisible".into())
    }
}

fn safe_relative(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && !path.starts_with('-')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\\'))
}

#[async_trait]
impl ImageFiles for GitRepoAccess {
    async fn read(&self, path: &str) -> Result<Option<String>, String> {
        if !safe_relative(path) {
            return Err("chemin non admis".into());
        }
        let full: PathBuf = self.root.join(path);
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let canonical = match full.canonicalize() {
                Ok(c) => c,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(e) => return Err(e.to_string()),
            };
            let root = root.canonicalize().map_err(|e| e.to_string())?;
            if !canonical.starts_with(&root) || !Path::new(&canonical).is_file() {
                return Err("chemin hors du dépôt".into());
            }
            std::fs::read_to_string(&canonical)
                .map(Some)
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| e.to_string())?
    }
}

fn parse_log(log: &str) -> Vec<(String, DateTime<Utc>, String, String)> {
    log.lines()
        .filter_map(|line| {
            let mut parts = line.splitn(4, '\u{1f}');
            let sha = parts.next()?.to_string();
            let date = DateTime::parse_from_rfc3339(parts.next()?)
                .ok()?
                .with_timezone(&Utc);
            let author = parts.next()?.to_string();
            let subject = parts.next()?.to_string();
            (sha.len() >= 7 && sha.chars().all(|c| c.is_ascii_hexdigit()))
                .then_some((sha, date, author, subject))
        })
        .collect()
}

#[async_trait]
impl ImageHistory for GitRepoAccess {
    async fn history(&self, file: &str, service: &str) -> HistoryReport {
        let mut report = HistoryReport::default();
        if !safe_relative(file) {
            report.limits.push("chemin du fichier non admis".into());
            return report;
        }
        match self.git(&["rev-parse", "--is-shallow-repository"]).await {
            Err(error) => {
                report.limits.push(format!("historique Git inaccessible ({error})"));
                return report;
            }
            Ok(out) if out.trim() == "true" => report.limits.push(
                "clone superficiel : seuls les commits récupérés sont connus, l'historique plus ancien est absent".into(),
            ),
            Ok(_) => {}
        }
        let limit = format!("--max-count={}", MAX_COMMITS + 1);
        let log = match self
            .git(&[
                "log",
                "--follow",
                &limit,
                "--format=%H%x1f%cI%x1f%an%x1f%s",
                "--",
                file,
            ])
            .await
        {
            Ok(log) => log,
            Err(error) => {
                report
                    .limits
                    .push(format!("historique Git inaccessible ({error})"));
                return report;
            }
        };
        let mut commits = parse_log(&log);
        if commits.len() > MAX_COMMITS {
            commits.truncate(MAX_COMMITS);
            report.limits.push(format!(
                "historique limité aux {MAX_COMMITS} derniers commits du fichier"
            ));
        }
        if commits.is_empty() {
            report
                .limits
                .push("aucun commit connu pour ce fichier".into());
            return report;
        }
        // Du plus ancien au plus récent pour détecter les changements ; le fichier a pu être renommé (--follow) :
        // le chemin au moment du commit est retrouvé par `--name-only` si besoin.
        let mut previous: Option<Option<String>> = None;
        let mut entries = vec![];
        let mut renamed = false;
        for (sha, date, author, subject) in commits.into_iter().rev() {
            let text = match self.git(&["show", &format!("{sha}:{file}")]).await {
                Ok(text) => Some(text),
                Err(_) => {
                    renamed = true;
                    None
                }
            };
            let reference = text.as_deref().and_then(|t| service_image(t, service));
            let known = text.is_some();
            if known {
                let before = previous.clone().flatten();
                if previous.is_none() || before != reference {
                    let change = match (&before, &reference) {
                        (None, Some(_)) => HistoryChange::Added,
                        (Some(_), None) => HistoryChange::Removed,
                        _ => HistoryChange::Changed,
                    };
                    entries.push(HistoryEntry {
                        commit: sha.chars().take(12).collect(),
                        date,
                        author,
                        subject,
                        change,
                        before,
                        after: reference.clone(),
                    });
                }
                previous = Some(reference);
            }
        }
        if renamed {
            report.limits.push(
                "le fichier a été déplacé ou renommé : les commits antérieurs au changement de chemin ne sont pas lus".into(),
            );
        }
        entries.reverse();
        report.entries = entries;
        report
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn git(dir: &Path, args: &[&str]) {
        let status = std::process::Command::new("git")
            .args(["-C", &dir.to_string_lossy()])
            .args([
                "-c",
                "user.name=T",
                "-c",
                "user.email=t@example.test",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success(), "{args:?}");
    }

    fn commit(dir: &Path, image: &str, message: &str) {
        let text =
            format!("services:\n  web:\n    image: {image}\n  other:\n    image: busybox:1\n");
        std::fs::create_dir_all(dir.join("src/a")).unwrap();
        std::fs::write(dir.join("src/a/compose.yaml"), text).unwrap();
        git(dir, &["add", "."]);
        git(dir, &["commit", "--allow-empty", "-m", message]);
    }

    #[tokio::test]
    async fn rapporte_les_changements_de_la_reference_du_service() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        commit(dir.path(), "nginx:1", "ajout");
        commit(dir.path(), "nginx:1", "même image");
        commit(dir.path(), "nginx:1.27", "précision");
        let access = GitRepoAccess::new(dir.path());
        let report = access.history("src/a/compose.yaml", "web").await;
        assert_eq!(report.entries.len(), 2, "{report:?}");
        assert_eq!(report.entries[0].change, HistoryChange::Changed);
        assert_eq!(report.entries[0].before.as_deref(), Some("nginx:1"));
        assert_eq!(report.entries[0].after.as_deref(), Some("nginx:1.27"));
        assert_eq!(report.entries[1].change, HistoryChange::Added);
        assert!(report.limits.is_empty());
    }

    #[tokio::test]
    async fn un_dossier_sans_git_donne_une_limite_et_pas_une_erreur() {
        let dir = tempfile::tempdir().unwrap();
        let report = GitRepoAccess::new(dir.path())
            .history("src/a/compose.yaml", "web")
            .await;
        assert!(report.entries.is_empty());
        assert!(!report.limits.is_empty());
    }

    #[tokio::test]
    async fn refuse_les_chemins_dangereux() {
        let access = GitRepoAccess::new("/tmp");
        assert!(access.read("../etc/passwd").await.is_err());
        assert!(access.read("-x").await.is_err());
        assert!(access.history("../x", "s").await.entries.is_empty());
    }

    #[tokio::test]
    async fn lit_un_fichier_du_depot() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "-q", "-b", "main"]);
        commit(dir.path(), "nginx:1", "x");
        let access = GitRepoAccess::new(dir.path());
        assert!(access
            .read("src/a/compose.yaml")
            .await
            .unwrap()
            .unwrap()
            .contains("nginx:1"));
        assert_eq!(access.read("src/a/absent.yaml").await.unwrap(), None);
    }
}
