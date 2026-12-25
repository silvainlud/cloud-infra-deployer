//! Révision et âge du clone lu, sans dépendre du binaire git (repli) : `.git` dossier, ou fichier `gitdir:` d'un worktree git-sync.

use chrono::{DateTime, Utc};
use deployer_application::depot::RepoRevision;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::SystemTime;

fn gitdir(root: &Path) -> Option<PathBuf> {
    let g = root.join(".git");
    if g.is_dir() {
        return Some(g);
    }
    let text = std::fs::read_to_string(&g).ok()?;
    let p = Path::new(text.trim().strip_prefix("gitdir:")?.trim());
    Some(if p.is_absolute() {
        p.to_path_buf()
    } else {
        root.join(p)
    })
}

/// Dossier commun des références (un worktree partage `refs/` et `packed-refs` avec le dépôt principal).
fn common_dir(gitdir: &Path) -> PathBuf {
    match std::fs::read_to_string(gitdir.join("commondir")) {
        Ok(t) => {
            let p = Path::new(t.trim());
            if p.is_absolute() {
                p.to_path_buf()
            } else {
                gitdir.join(p)
            }
        }
        Err(_) => gitdir.to_path_buf(),
    }
}

fn resolve(gitdir: &Path) -> Option<(String, PathBuf)> {
    let head_path = gitdir.join("HEAD");
    let head = std::fs::read_to_string(&head_path).ok()?;
    let head = head.trim();
    let Some(r) = head.strip_prefix("ref: ") else {
        return Some((head.to_string(), head_path));
    };
    let common = common_dir(gitdir);
    for base in [gitdir, common.as_path()] {
        let f = base.join(r);
        if let Ok(t) = std::fs::read_to_string(&f) {
            return Some((t.trim().to_string(), f));
        }
    }
    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    let sha = packed
        .lines()
        .find(|l| l.ends_with(r))?
        .split(' ')
        .next()?
        .to_string();
    Some((sha, common.join("packed-refs")))
}

fn git_log(root: &Path) -> Option<(DateTime<Utc>, String)> {
    let out = Command::new("git")
        .args(["-c", "safe.directory=*", "-C"])
        .arg(root)
        .args(["log", "-1", "--format=%cI%n%s"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8(out.stdout).ok()?;
    let mut lines = text.lines();
    let date = DateTime::parse_from_rfc3339(lines.next()?).ok()?.to_utc();
    Some((date, lines.next().unwrap_or_default().to_string()))
}

fn modified(p: &Path) -> Option<DateTime<Utc>> {
    let t = std::fs::metadata(p).ok()?.modified().ok()?;
    Some(DateTime::<Utc>::from(t.max(SystemTime::UNIX_EPOCH)))
}

/// Cible du lien `current` quand la racine est un lien symbolique (nom du worktree git-sync).
fn link_target(root: &Path) -> Option<String> {
    if !std::fs::symlink_metadata(root)
        .ok()?
        .file_type()
        .is_symlink()
    {
        return None;
    }
    let real = std::fs::canonicalize(root).ok()?;
    Some(real.file_name()?.to_string_lossy().into_owned())
}

pub fn read_revision(root: &Path) -> Option<RepoRevision> {
    let dir = gitdir(root)?;
    let (sha, source) = resolve(&dir)?;
    if sha.len() < 7 || !sha.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let (date, source_kind, sujet) = match git_log(root) {
        Some((d, s)) => (Some(d), "commit", Some(s).filter(|s| !s.is_empty())),
        None => (
            modified(&source).or_else(|| modified(&dir.join("HEAD"))),
            "fichier",
            None,
        ),
    };
    Some(RepoRevision {
        court: sha.chars().take(7).collect(),
        sha,
        sujet,
        date,
        date_source: source_kind.into(),
        cible: link_target(root),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn reads_a_detached_head_in_a_plain_git_dir() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(d.path().join(".git")).unwrap();
        std::fs::write(d.path().join(".git/HEAD"), format!("{A}\n")).unwrap();
        let r = read_revision(d.path()).unwrap();
        assert_eq!((r.sha.as_str(), r.court.as_str()), (A, "aaaaaaa"));
        assert!(r.date.is_some());
    }

    #[test]
    fn follows_a_worktree_gitdir_file_and_its_common_refs() {
        let d = tempfile::tempdir().unwrap();
        let common = d.path().join("repo/.git");
        let wt = common.join("worktrees/w1");
        std::fs::create_dir_all(&wt).unwrap();
        std::fs::create_dir_all(common.join("refs/heads")).unwrap();
        std::fs::write(common.join("refs/heads/main"), format!("{B}\n")).unwrap();
        std::fs::write(wt.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        std::fs::write(wt.join("commondir"), "../..\n").unwrap();
        let root = d.path().join("w1");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join(".git"), format!("gitdir: {}\n", wt.display())).unwrap();
        assert_eq!(read_revision(&root).unwrap().sha, B);
    }

    #[test]
    fn a_directory_that_is_not_a_clone_has_no_revision() {
        let d = tempfile::tempdir().unwrap();
        assert!(read_revision(d.path()).is_none());
        std::fs::create_dir_all(d.path().join(".git")).unwrap();
        std::fs::write(d.path().join(".git/HEAD"), "pas-un-sha\n").unwrap();
        assert!(read_revision(d.path()).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn the_current_link_target_is_reported() {
        let d = tempfile::tempdir().unwrap();
        let w = d.path().join("worktree-1");
        std::fs::create_dir_all(w.join(".git")).unwrap();
        std::fs::write(w.join(".git/HEAD"), format!("{A}\n")).unwrap();
        let link = d.path().join("current");
        std::os::unix::fs::symlink(&w, &link).unwrap();
        assert_eq!(
            read_revision(&link).unwrap().cible.as_deref(),
            Some("worktree-1")
        );
    }
}
