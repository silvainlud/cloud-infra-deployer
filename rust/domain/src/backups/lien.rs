//! `.coolify.yaml` : liaison d'une stack avec ses ressources Coolify (écrit par l'outil local interactif, aucun secret).

use super::depot::{join, stack_dir, stacks_root, Depot};
use super::lazy_re;
use super::plan::ResourceLink;
use serde::Deserialize;
use std::collections::BTreeMap;

pub const LINK_FILE: &str = ".coolify.yaml";

lazy_re!(re_uuid, r"^[A-Za-z0-9-]{8,64}$");
lazy_re!(re_name, r"^[A-Za-z0-9 ._:/@()+-]{1,100}$");
lazy_re!(re_srv, r"^[a-z0-9-]{1,32}$");
lazy_re!(re_key, r"^(\.|[A-Za-z0-9._-]+(/[A-Za-z0-9._-]+)*)$");

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct NameUuid {
    #[serde(rename = "nom", default)]
    name: String,
    #[serde(default)]
    uuid: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct LinkResource {
    #[serde(default)]
    uuid: String,
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(rename = "nom", default)]
    name: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Link {
    #[serde(default)]
    version: u32,
    #[serde(rename = "serveur", default)]
    server: String,
    #[serde(default)]
    coolify: String,
    #[serde(rename = "projet", default)]
    project: NameUuid,
    #[serde(rename = "environnement", default)]
    environment: NameUuid,
    #[serde(rename = "ressources", default)]
    resources: BTreeMap<String, LinkResource>,
}

fn read_link(text: &str) -> Result<Link, String> {
    let l: Link = serde_yaml::from_str(text).map_err(|e| format!("{LINK_FILE} invalide : {e}"))?;
    let e = |m: String| Err(format!("{LINK_FILE} : {m}"));
    if l.version != 1 {
        return e("version 1 attendue".into());
    }
    if !re_srv().is_match(&l.server) || !re_srv().is_match(&l.coolify) {
        return e("serveur et coolify (alias) attendus".into());
    }
    if !re_name().is_match(&l.project.name) || !re_uuid().is_match(&l.project.uuid) {
        return e("projet {nom, uuid} invalide".into());
    }
    if !re_name().is_match(&l.environment.name) || !re_uuid().is_match(&l.environment.uuid) {
        return e("environnement {nom, uuid} invalide".into());
    }
    if l.resources.is_empty() {
        return e("ressources vide".into());
    }
    for (k, r) in &l.resources {
        if !re_key().is_match(k) {
            return e(format!("clé de ressource {k:?} invalide (chemin relatif de la sous-stack, « . » pour la stack elle-même)"));
        }
        if !["application", "service", "database"].contains(&r.kind.as_str()) {
            return e(format!(
                "ressource {k:?} : type application, service ou database attendu"
            ));
        }
        if !re_uuid().is_match(&r.uuid) || !re_name().is_match(&r.name) {
            return e(format!("ressource {k:?} : uuid ou nom invalide"));
        }
    }
    Ok(l)
}

/// Ressource Coolify d'une stack `<serveur>/<stack>` : fichier `.coolify.yaml` de la stack (clé `.`), sinon d'un dossier parent (clé =
/// chemin relatif de la stack sous ce dossier), jusqu'au dossier du serveur.
pub fn read_link_of(d: &dyn Depot, server: &str, stack: &str) -> Result<ResourceLink, String> {
    let root = join(&[&stacks_root(d), server]);
    let origin = stack_dir(d, server, stack);
    let mut dir = origin.clone();
    let mut seen = false;
    loop {
        let key = if dir == origin {
            ".".to_string()
        } else {
            origin
                .strip_prefix(&format!("{dir}/"))
                .unwrap_or(".")
                .to_string()
        };
        if let Some(text) = d.read(&join(&[&dir, LINK_FILE])) {
            let l = read_link(&text)?;
            seen = true;
            if let Some(r) = l.resources.get(&key) {
                if l.server != server {
                    return Err(format!(
                        "{LINK_FILE} de {dir} : serveur {:?} différent de {server:?}",
                        l.server
                    ));
                }
                return Ok(ResourceLink {
                    stack: format!("{server}/{stack}"),
                    server: l.server,
                    kind: r.kind.clone(),
                    uuid: r.uuid.clone(),
                });
            }
        }
        if dir == root || !dir.starts_with(&root) || dir.is_empty() {
            break;
        }
        dir = super::depot::dir_of(&dir);
    }
    if seen {
        return Err(format!("{LINK_FILE} trouvé mais sans entrée pour la stack {server}/{stack} : relancez l'outil local de liaison Coolify"));
    }
    Err(format!("{LINK_FILE} absent pour la stack {server}/{stack} : lancez l'outil local de liaison Coolify"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backups::depot::MemDepot;

    fn link(res: &str) -> String {
        format!("version: 1\nserveur: data2\ncoolify: data2\nprojet: {{ nom: P, uuid: aaaaaaaa }}\nenvironnement: {{ nom: production, uuid: bbbbbbbb }}\nressources:\n{res}")
    }

    #[test]
    fn the_link_is_found_in_the_stack_or_a_parent() {
        let d = MemDepot::default()
            .with("src/data2/keycloak/.coolify.yaml", &link("  database: { uuid: cccccccc, type: service, nom: kc-db }\n  keycloak: { uuid: dddddddd, type: service, nom: kc }\n"))
            .with("src/data2/keycloak/database/compose.yaml", "services: {}")
            .with("src/data2/immich/.coolify.yaml", &link("  \".\": { uuid: eeeeeeee, type: application, nom: im }\n"));
        let r = read_link_of(&d, "data2", "keycloak/database").unwrap();
        assert_eq!(
            (r.uuid.as_str(), r.kind.as_str(), r.stack.as_str()),
            ("cccccccc", "service", "data2/keycloak/database")
        );
        assert_eq!(
            read_link_of(&d, "data2", "immich").unwrap().uuid,
            "eeeeeeee"
        );
        let e = read_link_of(&d, "data2", "keycloak/autre").unwrap_err();
        assert!(
            e.contains("sans entrée pour la stack data2/keycloak/autre"),
            "{e}"
        );
        let e = read_link_of(&d, "data2", "nulle").unwrap_err();
        assert!(e.contains("absent pour la stack data2/nulle"), "{e}");
    }

    #[test]
    fn an_invalid_link_is_refused_with_its_reason() {
        let d = MemDepot::default().with(
            "src/data2/x/.coolify.yaml",
            &link("  \".\": { uuid: x, type: service, nom: n }\n"),
        );
        assert!(read_link_of(&d, "data2", "x")
            .unwrap_err()
            .contains("uuid ou nom invalide"));
        let d = MemDepot::default().with("src/data2/x/.coolify.yaml", "version: 2\n");
        assert!(read_link_of(&d, "data2", "x")
            .unwrap_err()
            .contains("version 1 attendue"));
        let d = MemDepot::default().with(
            "src/project/x/.coolify.yaml",
            &link("  \".\": { uuid: eeeeeeee, type: service, nom: n }\n"),
        );
        assert!(read_link_of(&d, "project", "x")
            .unwrap_err()
            .contains("différent"));
    }
}
