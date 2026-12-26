//! Lecture seule d'un dépôt cloud-infra monté sur disque. N'écrit jamais.

use async_trait::async_trait;
use deployer_application::{AppError, InfraRepo};
use deployer_domain::{Catalog, CoolifyLink, NetworkDiagram, Node};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub struct FsInfraRepo {
    root: PathBuf,
}

impl FsInfraRepo {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self { root: root.into() }
    }
}

fn io(e: std::io::Error, p: &Path) -> AppError {
    AppError::Repo(format!("{} : {e}", p.display()))
}

/// Noms de services d'un compose ; les `include:` sont suivis dans le sous-arbre par le parcours de dossiers.
fn compose_services(text: &str) -> Result<BTreeSet<String>, String> {
    let v: serde_yaml::Value = serde_yaml::from_str(text).map_err(|e| e.to_string())?;
    Ok(v.get("services")
        .and_then(|s| s.as_mapping())
        .map(|m| {
            m.keys()
                .filter_map(|k| k.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default())
}

#[derive(Default)]
struct Raw {
    own: BTreeSet<String>,
    has_compose: bool,
    link: Option<(String, CoolifyLink)>, // (dossier du lien, contenu)
}

fn walk(dir: &Path, rel: &str, out: &mut BTreeMap<String, Raw>) -> Result<(), AppError> {
    let mut raw = Raw::default();
    for name in ["compose.yaml", "compose.yml", "docker-compose.yaml"] {
        let p = dir.join(name);
        if p.is_file() {
            let text = std::fs::read_to_string(&p).map_err(|e| io(e, &p))?;
            raw.own = compose_services(&text).map_err(|e| {
                AppError::Repo(format!("{} : compose illisible : {e}", p.display()))
            })?;
            raw.has_compose = true;
            break;
        }
    }
    let link = dir.join(".coolify.yaml");
    if link.is_file() {
        let text = std::fs::read_to_string(&link).map_err(|e| io(e, &link))?;
        raw.link = Some((
            rel.to_string(),
            CoolifyLink::from_yaml(&text)
                .map_err(|e| AppError::Repo(format!("{} : {e}", link.display())))?,
        ));
    }
    out.insert(rel.to_string(), raw);
    let mut subs: Vec<_> = std::fs::read_dir(dir)
        .map_err(|e| io(e, dir))?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();
    subs.sort_by_key(|e| e.file_name());
    for e in subs {
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "config" || name == "node_modules" {
            continue;
        }
        walk(&e.path(), &format!("{rel}/{name}"), out)?;
    }
    Ok(())
}

fn build_catalog(src: &Path) -> Result<Catalog, AppError> {
    let mut raws = BTreeMap::new();
    let mut servers: Vec<_> = std::fs::read_dir(src)
        .map_err(|e| io(e, src))?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .collect();
    servers.sort_by_key(|e| e.file_name());
    for s in servers {
        let name = s.file_name().to_string_lossy().to_string();
        if !name.starts_with('.') {
            walk(&s.path(), &name, &mut raws)?;
        }
    }
    let mut nodes = BTreeMap::new();
    for (path, raw) in &raws {
        let prefix = format!("{path}/");
        let all: BTreeSet<String> = raws
            .iter()
            .filter(|(p, _)| *p == path || p.starts_with(&prefix))
            .flat_map(|(_, r)| r.own.iter().cloned())
            .collect();
        let has_any = raws
            .iter()
            .any(|(p, r)| (p == path || p.starts_with(&prefix)) && r.has_compose);
        if !has_any {
            continue;
        }
        let server = path.split('/').next().unwrap_or_default().to_string();
        // Lien : fichier du dossier lui-même ou du dossier parent.
        let link = raw
            .link
            .as_ref()
            .and_then(|(d, l)| l.entry_for(d, path))
            .or_else(|| {
                let parent = path.rsplit_once('/')?.0;
                let (d, l) = raws.get(parent)?.link.as_ref()?;
                l.entry_for(d, path)
            });
        nodes.insert(
            path.clone(),
            Node {
                path: path.clone(),
                server,
                has_compose: raw.has_compose,
                own_services: raw.own.clone(),
                all_services: all,
                link,
            },
        );
    }
    Ok(Catalog {
        nodes,
        revision: None,
    })
}

/// Révision courte du dépôt, lue dans `.git` (dossier ou worktree) sans lancer git ; `None` si indisponible.
fn revision(root: &Path) -> Option<String> {
    crate::repo_revision::read_revision(root).map(|r| r.sha.chars().take(12).collect())
}

#[async_trait]
impl InfraRepo for FsInfraRepo {
    async fn catalog(&self) -> Result<Catalog, AppError> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || {
            let mut c = build_catalog(&root.join("src"))?;
            c.revision = revision(&root);
            Ok(c)
        })
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
    }

    async fn link_files(&self) -> Result<Vec<deployer_domain::coolify_link::LinkFile>, AppError> {
        let src = self.root.join("src");
        tokio::task::spawn_blocking(move || {
            fn walk(dir: &Path, rel: &str, out: &mut Vec<deployer_domain::coolify_link::LinkFile>) {
                if let Ok(text) = std::fs::read_to_string(dir.join(".coolify.yaml")) {
                    if !rel.is_empty() {
                        out.push(deployer_domain::coolify_link::LinkFile {
                            dir: rel.to_string(),
                            text,
                        });
                    }
                }
                let mut subs: Vec<_> = std::fs::read_dir(dir)
                    .into_iter()
                    .flatten()
                    .filter_map(Result::ok)
                    .filter(|e| {
                        e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.')
                    })
                    .collect();
                subs.sort_by_key(|e| e.file_name());
                for e in subs {
                    let name = e.file_name().to_string_lossy().into_owned();
                    let r = if rel.is_empty() {
                        name
                    } else {
                        format!("{rel}/{name}")
                    };
                    walk(&e.path(), &r, out);
                }
            }
            let mut out = vec![];
            walk(&src, "", &mut out);
            Ok(out)
        })
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
    }

    async fn revision(
        &self,
    ) -> Result<Option<deployer_application::depot::RepoRevision>, AppError> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || crate::repo_revision::read_revision(&root))
            .await
            .map_err(|e| AppError::Other(e.to_string()))
    }

    async fn diagram(&self) -> Result<NetworkDiagram, AppError> {
        let p = self.root.join("diagrammes/reseau.yaml");
        let text = tokio::fs::read_to_string(&p).await.map_err(|e| io(e, &p))?;
        NetworkDiagram::from_yaml(&text).map_err(AppError::Repo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, rel: &str, text: &str) {
        let p = root.join(rel);
        std::fs::create_dir_all(p.parent().unwrap()).unwrap();
        std::fs::write(p, text).unwrap();
    }

    #[tokio::test]
    async fn builds_catalog_with_families_and_links() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(
            r,
            "src/data2/immich/compose.yaml",
            "services:\n  immich-server: {}\n  redis: {}\n",
        );
        write(
            r,
            "src/data2/immich/.coolify.yaml",
            "serveur: data2\ncoolify: data2\nressources:\n  .: {uuid: u-immich-1, type: service}\n",
        );
        write(
            r,
            "src/project/keycloak/database/compose.yaml",
            "services:\n  postgres: {}\n  pgdog: {}\n",
        );
        write(
            r,
            "src/project/keycloak/keycloak/compose.yaml",
            "services:\n  keycloak: {}\n",
        );
        write(
            r,
            "src/project/keycloak/.coolify.yaml",
            "serveur: project\ncoolify: project\nressources:\n  database: {uuid: u-db-0001, type: service}\n  keycloak: {uuid: u-kc-0001, type: service}\n",
        );
        write(r, "src/project/vide/README.md", "rien");
        write(r, "diagrammes/reseau.yaml", "serveurs: {data2: d}\n");
        let repo = FsInfraRepo::new(r);
        let c = repo.catalog().await.unwrap();
        assert!(c.nodes["data2/immich"].link.as_ref().unwrap().uuid == "u-immich-1");
        assert_eq!(
            c.nodes["project/keycloak/database"]
                .link
                .as_ref()
                .unwrap()
                .uuid,
            "u-db-0001"
        );
        assert!(!c.nodes["project/keycloak"].has_compose);
        assert!(c.nodes["project/keycloak"].all_services.contains("pgdog"));
        assert!(!c.nodes.contains_key("project/vide"));
        assert_eq!(repo.diagram().await.unwrap().serveurs.len(), 1);
    }

    /// Le lien `current` de git-sync change de cible : aucune lecture ne doit voir l'ancien contenu (rien n'est mis en cache).
    #[cfg(unix)]
    #[tokio::test]
    async fn switching_the_current_link_is_seen_by_the_next_read() {
        let d = tempfile::tempdir().unwrap();
        let (v1, v2) = (d.path().join("v1"), d.path().join("v2"));
        write(&v1, "src/data2/a/compose.yaml", "services:\n  un: {}\n");
        write(&v2, "src/data2/a/compose.yaml", "services:\n  deux: {}\n");
        for v in [&v1, &v2] {
            write(
                v,
                ".git/HEAD",
                &format!(
                    "{}\n",
                    if v == &v1 {
                        "1".repeat(40)
                    } else {
                        "2".repeat(40)
                    }
                ),
            );
        }
        let current = d.path().join("current");
        std::os::unix::fs::symlink(&v1, &current).unwrap();
        let repo = FsInfraRepo::new(&current);
        let services = |c: &Catalog| c.nodes["data2/a"].own_services.iter().next().cloned();
        let c1 = repo.catalog().await.unwrap();
        assert_eq!(services(&c1).as_deref(), Some("un"));
        assert_eq!(
            repo.revision().await.unwrap().unwrap().cible.as_deref(),
            Some("v1")
        );
        // bascule atomique, comme git-sync : nouveau lien renommé sur `current`
        let tmp = d.path().join("current.tmp");
        std::os::unix::fs::symlink(&v2, &tmp).unwrap();
        std::fs::rename(&tmp, &current).unwrap();
        let c2 = repo.catalog().await.unwrap();
        assert_eq!(services(&c2).as_deref(), Some("deux"));
        assert_eq!(c2.revision.as_deref(), Some(&"2".repeat(12)[..]));
        assert_eq!(
            repo.revision().await.unwrap().unwrap().cible.as_deref(),
            Some("v2")
        );
    }

    #[tokio::test]
    async fn link_files_lists_every_coolify_yaml_with_its_folder() {
        let d = tempfile::tempdir().unwrap();
        let r = d.path();
        write(r, "src/data2/a/.coolify.yaml", "version: 1\n");
        write(r, "src/project/keycloak/.coolify.yaml", "version: 1\n");
        write(
            r,
            "src/project/keycloak/database/compose.yaml",
            "services: {}\n",
        );
        write(r, "src/project/.git/.coolify.yaml", "caché");
        let files = FsInfraRepo::new(r).link_files().await.unwrap();
        assert_eq!(
            files.iter().map(|f| f.dir.as_str()).collect::<Vec<_>>(),
            ["data2/a", "project/keycloak"]
        );
    }

    /// Les `.coolify.yaml` réels du dépôt voisin (lecture seule, sans objet s'il est absent) se relisent et se réécrivent à l'identique (commentaires conservés).
    #[tokio::test]
    async fn real_link_files_parse_and_render_byte_for_byte_when_available() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../cloud-infra");
        if !root.join("src").is_dir() {
            return;
        }
        let files = FsInfraRepo::new(root).link_files().await.unwrap();
        assert!(!files.is_empty());
        for f in files {
            let doc = deployer_domain::coolify_link::LinkDoc::parse(&f.text)
                .unwrap_or_else(|e| panic!("{} : {e}", f.dir));
            // Commentaires inclus : une relecture sans modification ne change pas un octet.
            assert_eq!(
                deployer_domain::coolify_link::render_preserving(&f.text, &doc),
                f.text,
                "{}",
                f.dir
            );
            if !f.text.contains('#') {
                assert_eq!(
                    deployer_domain::coolify_link::render(&doc),
                    f.text,
                    "{}",
                    f.dir
                );
            }
        }
    }
}
