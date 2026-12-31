//! Lecture seule d'un dépôt cloud-infra monté sur disque. N'écrit jamais.

use async_trait::async_trait;
use deployer_application::{AppError, InfraRepo};
use deployer_domain::{
    Catalog, CoolifyLink, DockerImageDeclaration, DockerImageUpdatePolicy, MinAgeSource,
    NetworkDiagram, Node,
};
use serde::Deserialize;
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
    for name in [
        "compose.yaml",
        "compose.yml",
        "docker-compose.yaml",
        "docker-compose.yml",
    ] {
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

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DockerImageRules {
    version: u8,
    #[serde(default)]
    defaults: DockerImageDefaults,
    #[serde(default)]
    images: BTreeMap<String, DockerImageRule>,
}

#[derive(Deserialize, Default)]
#[serde(deny_unknown_fields)]
struct DockerImageDefaults {
    min_age: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct DockerImageRule {
    #[serde(default)]
    max_update: DockerImageUpdatePolicy,
    min_age: Option<String>,
    scan: Option<bool>,
}

/// Réglage résolu d'une image (dépôt OCI).
#[derive(Clone, Copy)]
struct ImageSetting {
    policy: DockerImageUpdatePolicy,
    min_age: i64,
    min_age_source: MinAgeSource,
    scan: bool,
}

struct ImageSettings {
    by_repository: BTreeMap<String, ImageSetting>,
    fallback: ImageSetting,
}

impl ImageSettings {
    fn for_repository(&self, repository: &str) -> ImageSetting {
        self.by_repository
            .get(repository)
            .copied()
            .unwrap_or(self.fallback)
    }
}

fn parse_rule_duration(path: &Path, field: &str, raw: &str) -> Result<i64, AppError> {
    deployer_domain::docker_images::duration::parse_duration(raw, true)
        .map(|d| d.num_seconds())
        .map_err(|e| AppError::Repo(format!("{} : {field} invalide : {e}", path.display())))
}

fn read_image_settings(root: &Path) -> Result<ImageSettings, AppError> {
    let rules_path = root.join("docker-images.yaml");
    let builtin = ImageSetting {
        policy: DockerImageUpdatePolicy::default(),
        min_age: deployer_domain::docker_images::duration::DEFAULT_MIN_AGE_SECONDS,
        min_age_source: MinAgeSource::BuiltIn,
        scan: true,
    };
    if !rules_path.is_file() {
        return Ok(ImageSettings {
            by_repository: BTreeMap::new(),
            fallback: builtin,
        });
    }
    let text = std::fs::read_to_string(&rules_path).map_err(|e| io(e, &rules_path))?;
    let config: DockerImageRules = serde_path_to_error::deserialize(
        serde_yaml::Deserializer::from_str(&text),
    )
    .map_err(|e| {
        AppError::Repo(format!(
            "{} : règles d'images invalides ({}) : {}",
            rules_path.display(),
            e.path(),
            e.inner()
        ))
    })?;
    if config.version != 1 {
        return Err(AppError::Repo(format!(
            "{} : version {} inconnue (version 1 attendue)",
            rules_path.display(),
            config.version
        )));
    }
    let mut fallback = builtin;
    if let Some(raw) = &config.defaults.min_age {
        fallback.min_age = parse_rule_duration(&rules_path, "defaults.min_age", raw)?;
        fallback.min_age_source = MinAgeSource::Default;
    }
    let mut by_repository = BTreeMap::new();
    for (reference, rule) in config.images {
        let repository = image_repository(&reference);
        let mut setting = fallback;
        setting.policy = rule.max_update;
        if let Some(raw) = &rule.min_age {
            setting.min_age =
                parse_rule_duration(&rules_path, &format!("images.{reference}.min_age"), raw)?;
            setting.min_age_source = MinAgeSource::Image;
        }
        if let Some(scan) = rule.scan {
            setting.scan = scan;
        }
        if by_repository.insert(repository.clone(), setting).is_some() {
            return Err(AppError::Repo(format!(
                "{} : l'image {repository} est déclarée plusieurs fois",
                rules_path.display()
            )));
        }
    }
    Ok(ImageSettings {
        by_repository,
        fallback,
    })
}

/// Dépôt normalisé d'une clé de `docker-images.yaml` (`postgres` désigne `docker.io/library/postgres`).
fn image_repository(raw: &str) -> String {
    deployer_domain::docker_images::references::parse_reference(raw).repository
}

fn walk_docker_images(
    dir: &Path,
    rel: &str,
    rules: &ImageSettings,
    out: &mut Vec<DockerImageDeclaration>,
) -> Result<(), AppError> {
    for name in [
        "compose.yaml",
        "compose.yml",
        "docker-compose.yaml",
        "docker-compose.yml",
    ] {
        let p = dir.join(name);
        if !p.is_file() {
            continue;
        }
        let text = std::fs::read_to_string(&p).map_err(|e| io(e, &p))?;
        let value: serde_yaml::Value = serde_yaml::from_str(&text)
            .map_err(|e| AppError::Repo(format!("{} : compose illisible : {e}", p.display())))?;
        if let Some(services) = value
            .get("services")
            .and_then(serde_yaml::Value::as_mapping)
        {
            for (service, definition) in services {
                let Some(image) = definition.get("image") else {
                    continue;
                };
                let image = image.as_str().ok_or_else(|| {
                    AppError::Repo(format!(
                        "{} : image du service {:?} doit être une chaîne",
                        p.display(),
                        service.as_str().unwrap_or("<inconnu>")
                    ))
                })?;
                let service = service.as_str().ok_or_else(|| {
                    AppError::Repo(format!("{} : nom de service invalide", p.display()))
                })?;
                let parsed = deployer_domain::docker_images::references::parse_reference(image);
                let (repository, current_tag) = (parsed.repository, parsed.tag);
                let setting = rules.for_repository(&repository);
                out.push(DockerImageDeclaration {
                    stack: rel.to_string(),
                    service: service.to_string(),
                    file: format!("src/{rel}/{name}"),
                    min_age_seconds: setting.min_age,
                    min_age_source: setting.min_age_source,
                    scan: setting.scan,
                    reference: image.to_string(),
                    repository,
                    current_tag,
                    tag_expression: parsed.tag_expression,
                    digest: parsed.digest,
                    update_policy: setting.policy,
                });
            }
        }
        break;
    }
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
        walk_docker_images(&e.path(), &format!("{rel}/{name}"), rules, out)?;
    }
    Ok(())
}

fn read_docker_images(root: &Path) -> Result<Vec<DockerImageDeclaration>, AppError> {
    let rules = read_image_settings(root)?;
    let src = root.join("src");
    let mut servers: Vec<_> = std::fs::read_dir(&src)
        .map_err(|e| io(e, &src))?
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.'))
        .collect();
    servers.sort_by_key(|e| e.file_name());
    let mut out = Vec::new();
    for server in servers {
        let name = server.file_name().to_string_lossy().to_string();
        walk_docker_images(&server.path(), &name, &rules, &mut out)?;
    }
    Ok(out)
}

/// Labels de routage du compose que Coolify déploie pour chaque stack (le premier des noms usuels), sous `src/`.
fn walk_routage(
    dir: &Path,
    rel: &str,
    out: &mut Vec<deployer_domain::domaines::RoutageCompose>,
) -> Result<(), AppError> {
    for name in [
        "compose.yaml",
        "compose.yml",
        "docker-compose.yaml",
        "docker-compose.yml",
    ] {
        let p = dir.join(name);
        if !p.is_file() {
            continue;
        }
        let fichier = format!("src/{rel}/{name}");
        out.push(match std::fs::read_to_string(&p) {
            Ok(t) => deployer_domain::domaines::lire_routage_compose(rel, &fichier, &t),
            Err(_) => deployer_domain::domaines::RoutageCompose {
                stack: rel.to_string(),
                fichier,
                erreur: Some("fichier illisible".into()),
                ..Default::default()
            },
        });
        break;
    }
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
        walk_routage(&e.path(), &format!("{rel}/{name}"), out)?;
    }
    Ok(())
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

    async fn docker_images(&self) -> Result<Vec<DockerImageDeclaration>, AppError> {
        let root = self.root.clone();
        tokio::task::spawn_blocking(move || read_docker_images(&root))
            .await
            .map_err(|e| AppError::Other(e.to_string()))?
    }

    async fn routage_compose(
        &self,
    ) -> Result<Vec<deployer_domain::domaines::RoutageCompose>, AppError> {
        let src = self.root.join("src");
        tokio::task::spawn_blocking(move || {
            let mut out = vec![];
            let mut servers: Vec<_> = std::fs::read_dir(&src)
                .map_err(|e| io(e, &src))?
                .filter_map(Result::ok)
                .filter(|e| e.path().is_dir() && !e.file_name().to_string_lossy().starts_with('.'))
                .collect();
            servers.sort_by_key(|e| e.file_name());
            for s in servers {
                let name = s.file_name().to_string_lossy().to_string();
                walk_routage(&s.path(), &name, &mut out)?;
            }
            Ok(out)
        })
        .await
        .map_err(|e| AppError::Other(e.to_string()))?
    }

    async fn headscale(&self) -> deployer_domain::domaines::Headscale {
        let p = self.root.join(deployer_domain::domaines::FICHIER_HEADSCALE);
        let text = tokio::fs::read_to_string(&p).await.ok();
        deployer_domain::domaines::lire_headscale(text.as_deref())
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

    #[tokio::test]
    async fn docker_images_collect_compose_refs_and_apply_exact_repository_rules() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        write(
            root,
            "src/data2/immich/compose.yaml",
            "services:\n  server:\n    image: ghcr.io/immich-app/immich-server:v3\n  db:\n    image: postgres:16.2\n  variable:\n    image: \"example/app:${VERSION}\"\n",
        );
        write(
            root,
            "docker-images.yaml",
            "version: 1\nimages:\n  postgres:\n    max_update: minor\n",
        );
        let images = FsInfraRepo::new(root).docker_images().await.unwrap();
        assert_eq!(images.len(), 3);
        let server = images
            .iter()
            .find(|image| image.service == "server")
            .unwrap();
        assert_eq!(server.repository, "ghcr.io/immich-app/immich-server");
        assert_eq!(server.current_tag.as_deref(), Some("v3"));
        let db = images.iter().find(|image| image.service == "db").unwrap();
        assert_eq!(db.repository, "docker.io/library/postgres");
        assert_eq!(db.current_tag.as_deref(), Some("16.2"));
        assert_eq!(db.update_policy, DockerImageUpdatePolicy::Minor);
        let variable = images
            .iter()
            .find(|image| image.service == "variable")
            .unwrap();
        assert_eq!(variable.current_tag, None);
        assert_eq!(
            server.update_policy,
            DockerImageUpdatePolicy::Major,
            "sans règle explicite, aucune restriction ne s'applique"
        );
    }

    #[tokio::test]
    async fn docker_images_config_applies_min_age_and_scan_with_overrides() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        write(
            root,
            "src/data2/immich/compose.yaml",
            "services:\n  db:\n    image: postgres:16.2\n  mongo:\n    image: mongo:7\n  cache:\n    image: redis:7\n",
        );
        write(
            root,
            "docker-images.yaml",
            "version: 1\ndefaults:\n  min_age: 3d\nimages:\n  postgres:\n    max_update: minor\n    min_age: 7d\n    scan: true\n  mongo:\n    scan: false\n    min_age: 0d\n",
        );
        let images = FsInfraRepo::new(root).docker_images().await.unwrap();
        let by = |service: &str| images.iter().find(|i| i.service == service).unwrap();
        assert_eq!(by("db").min_age_seconds, 7 * 86_400);
        assert_eq!(by("db").min_age_source, MinAgeSource::Image);
        assert!(by("db").scan);
        assert_eq!(by("db").file, "src/data2/immich/compose.yaml");
        assert_eq!(by("mongo").min_age_seconds, 0);
        assert!(!by("mongo").scan);
        assert_eq!(by("cache").min_age_seconds, 3 * 86_400);
        assert_eq!(by("cache").min_age_source, MinAgeSource::Default);
        assert!(by("cache").scan, "scan activé par défaut");
    }

    #[tokio::test]
    async fn docker_images_default_min_age_is_two_days_without_file_or_fields() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        write(
            root,
            "src/data2/a/compose.yaml",
            "services:\n  s:\n    image: nginx:1.27\n",
        );
        let images = FsInfraRepo::new(root).docker_images().await.unwrap();
        assert_eq!(images[0].min_age_seconds, 2 * 86_400);
        assert_eq!(images[0].min_age_source, MinAgeSource::BuiltIn);
        write(
            root,
            "docker-images.yaml",
            "version: 1\nimages:\n  nginx:\n    max_update: minor\n",
        );
        let images = FsInfraRepo::new(root).docker_images().await.unwrap();
        assert_eq!(
            images[0].min_age_seconds,
            2 * 86_400,
            "fichier existant sans champs"
        );
        assert!(images[0].scan);
    }

    #[tokio::test]
    async fn docker_images_config_rejects_invalid_values_without_fallback() {
        let d = tempfile::tempdir().unwrap();
        let root = d.path();
        write(
            root,
            "src/data2/a/compose.yaml",
            "services:\n  s:\n    image: nginx:1.27\n",
        );
        for bad in [
            "version: 1\ndefaults:\n  min_age: 2\n",
            "version: 1\ndefaults:\n  min_age: -1d\n",
            "version: 1\ndefaults:\n  min_age: 2d\n  extra: 1\n",
            "version: 1\nimages:\n  nginx:\n    scan: \"oui\"\n",
            "version: 1\nimages:\n  nginx:\n    min_age: 1h30\n",
            "version: 1\nimages:\n  nginx:\n    unknown: true\n",
            "version: 1\nimages:\n  nginx:\n    max_update: sometimes\n",
        ] {
            write(root, "docker-images.yaml", bad);
            let error = FsInfraRepo::new(root).docker_images().await.unwrap_err();
            assert!(
                error.to_string().contains("docker-images.yaml"),
                "{bad:?} -> {error}"
            );
        }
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

    #[tokio::test]
    async fn routing_labels_and_headscale_are_read_from_the_declared_compose_files() {
        let d = tempfile::tempdir().unwrap();
        write(
            d.path(),
            "src/data2/dozzle/compose.yaml",
            "services:\n  tailscale-dozzle:\n    labels:\n      - coolify.traefik.middlewares=private-app@file\n",
        );
        write(d.path(), "src/data2/cassé/compose.yaml", "services: [");
        write(
            d.path(),
            "commun/headscale/ips-tailnet.yaml",
            "domaines:\n  data2:\n    - dozzle.silvain.eu\n",
        );
        let repo = FsInfraRepo::new(d.path());
        let r = repo.routage_compose().await.unwrap();
        let dz = r.iter().find(|c| c.stack == "data2/dozzle").unwrap();
        assert_eq!(dz.fichier, "src/data2/dozzle/compose.yaml");
        assert!(dz.services["tailscale-dozzle"]
            .middlewares_coolify
            .is_some());
        assert!(r
            .iter()
            .find(|c| c.stack == "data2/cassé")
            .unwrap()
            .erreur
            .is_some());
        assert!(matches!(
            repo.headscale().await,
            deployer_domain::domaines::Headscale::Domaines(s) if s.contains("dozzle.silvain.eu")
        ));
        std::fs::remove_file(d.path().join("commun/headscale/ips-tailnet.yaml")).unwrap();
        assert!(matches!(
            repo.headscale().await,
            deployer_domain::domaines::Headscale::NonVerifiable(_)
        ));
    }
}
