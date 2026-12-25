//! Lecture minimale d'un `compose.yaml` : seulement ce qui sert à résoudre une source (image, réseaux et alias, `network_mode`, ports
//! publiés, environnement, `env_file`, `hostname`, volumes). Aucune interprétation de ce qui n'est pas listé.

use super::depot::{dir_of, join, Depot};
use super::lazy_re;
use serde_yaml::Value;
use std::collections::BTreeMap;

/// Réseau Docker externe partagé par Databasus et les bases sauvegardables.
pub const BACKUP_NETWORK: &str = "db-backup";

lazy_re!(
    re_interp,
    r"\$\{([A-Za-z_][A-Za-z0-9_]*)(?:(:?[-?])([^}]*))?\}"
);

#[derive(Debug, Clone, Default)]
pub struct Service {
    pub image: String,
    pub network_mode: String,
    /// Réseau → alias.
    pub networks: BTreeMap<String, Vec<String>>,
    /// Ports publiés (hôte, conteneur).
    pub ports: Vec<(u16, u16)>,
    pub environment: BTreeMap<String, String>,
    pub env_file: Vec<String>,
    pub hostname: String,
    pub volumes: Vec<Value>,
}

#[derive(Debug, Clone, Default)]
pub struct Compose {
    pub services: BTreeMap<String, Service>,
    pub dir: String,
    pub path: String,
}

fn scalar(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Bool(b) => b.to_string(),
        _ => String::new(),
    }
}

/// `environment` : liste `K=V` (ou `K` seul) ou table.
fn variables(v: &Value, what: &str) -> Result<BTreeMap<String, String>, String> {
    let mut out = BTreeMap::new();
    match v {
        Value::Null => {}
        Value::Sequence(l) => {
            for c in l {
                let s = scalar(c);
                let (k, val) = s.split_once('=').unwrap_or((&s, ""));
                out.insert(k.to_string(), val.to_string());
            }
        }
        Value::Mapping(m) => {
            for (k, val) in m {
                out.insert(scalar(k), scalar(val));
            }
        }
        _ => return Err(format!("{what} : liste ou table attendue")),
    }
    Ok(out)
}

fn parse_port(c: &Value) -> Option<(u16, u16)> {
    if let Value::Mapping(m) = c {
        let n = |k: &str| m.get(k).and_then(|v| v.as_u64()).unwrap_or(0) as u16;
        let (host, cont) = (n("published"), n("target"));
        return (host > 0).then_some((host, cont));
    }
    let s = scalar(c);
    let s = s.split('/').next().unwrap_or("");
    let parts: Vec<&str> = s.split(':').collect();
    let (host, cont) = match parts.len() {
        1 => ("", parts[0]),
        2 => (parts[0], parts[1]),
        n => (parts[n - 2], parts[n - 1]),
    };
    let host: u16 = host.parse().unwrap_or(0);
    (host > 0).then(|| (host, cont.parse().unwrap_or(0)))
}

fn parse_service(v: &Value) -> Result<Service, String> {
    let get = |k: &str| v.get(k).cloned().unwrap_or(Value::Null);
    let mut s = Service {
        image: scalar(&get("image")),
        network_mode: scalar(&get("network_mode")),
        hostname: scalar(&get("hostname")),
        ..Default::default()
    };
    match get("networks") {
        Value::Null => {}
        Value::Sequence(l) => {
            for c in l {
                s.networks.insert(scalar(&c), vec![]);
            }
        }
        Value::Mapping(m) => {
            for (k, val) in m {
                let aliases = val
                    .get("aliases")
                    .and_then(|a| a.as_sequence())
                    .map(|a| a.iter().map(scalar).collect())
                    .unwrap_or_default();
                s.networks.insert(scalar(&k), aliases);
            }
        }
        _ => return Err("networks : liste ou table attendue".into()),
    }
    if let Value::Sequence(l) = get("ports") {
        s.ports = l.iter().filter_map(parse_port).collect();
    }
    s.environment = variables(&get("environment"), "environment")?;
    match get("env_file") {
        Value::Null => {}
        Value::String(f) => s.env_file = vec![f],
        Value::Sequence(l) => {
            for c in l {
                s.env_file.push(match c {
                    Value::Mapping(m) => m.get("path").map(scalar).unwrap_or_default(),
                    c => scalar(&c),
                });
            }
        }
        _ => return Err("env_file : liste attendue".into()),
    }
    if let Value::Sequence(l) = get("volumes") {
        s.volumes = l;
    }
    Ok(s)
}

impl Compose {
    /// Charge `<dossier>/compose.yaml` (ou `.yml`, ou `docker-compose.*`).
    pub fn read(d: &dyn Depot, dir: &str) -> Result<Compose, String> {
        for name in [
            "compose.yaml",
            "compose.yml",
            "docker-compose.yaml",
            "docker-compose.yml",
        ] {
            let path = join(&[dir, name]);
            let Some(text) = d.read(&path) else { continue };
            let doc: Value = serde_yaml::from_str(&text).map_err(|e| format!("{path} : {e}"))?;
            let mut c = Compose {
                dir: dir.into(),
                path: path.clone(),
                ..Default::default()
            };
            if let Some(Value::Mapping(m)) = doc.get("services") {
                for (k, v) in m {
                    let svc = parse_service(v).map_err(|e| format!("{path} : {e}"))?;
                    c.services.insert(scalar(k), svc);
                }
            }
            return Ok(c);
        }
        Err(format!("aucun compose.yaml dans {dir}"))
    }

    /// Variables d'un service : `env_file` (dans l'ordre), puis `environment`. Les références `${VAR}`, `${VAR:-def}` sont résolues avec
    /// `.env` et les `env_file` du dossier (jamais `.env.example`), sans jamais lire le processus. Une clé non résoluble est omise.
    pub fn env(&self, d: &dyn Depot, s: &Service) -> BTreeMap<String, String> {
        let mut base = BTreeMap::new();
        read_env_file(d, &join(&[&self.dir, ".env"]), &mut base);
        let mut env = BTreeMap::new();
        for f in &s.env_file {
            let p = join(&[&self.dir, f]);
            read_env_file(d, &p, &mut env);
            read_env_file(d, &p, &mut base); // stack.env sert aussi aux ${...}
        }
        env.extend(s.environment.clone());
        env.into_iter()
            .filter_map(|(k, v)| interpolate(&v, &base).map(|r| (k, r)))
            .collect()
    }

    /// Variables d'interpolation : `.env` du dossier, puis `env_file` du service.
    fn base(&self, d: &dyn Depot, s: &Service) -> BTreeMap<String, String> {
        let mut base = BTreeMap::new();
        read_env_file(d, &join(&[&self.dir, ".env"]), &mut base);
        for f in &s.env_file {
            read_env_file(d, &join(&[&self.dir, f]), &mut base);
        }
        base
    }

    /// Variables du service sans interpolation, pour retrouver les références `${X}`.
    pub fn raw_env(&self, d: &dyn Depot, s: &Service) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        for f in &s.env_file {
            read_env_file(d, &join(&[&self.dir, f]), &mut env);
        }
        env.extend(s.environment.clone());
        env
    }

    /// Service dont l'espace réseau est utilisé (`network_mode: service:X`, éventuellement en chaîne).
    pub fn owner<'a>(&'a self, name: &str) -> Result<(String, &'a Service), String> {
        let mut name = name.to_string();
        for _ in 0..5 {
            let s = self
                .services
                .get(&name)
                .ok_or_else(|| format!("service {name:?} absent de {}", self.path))?;
            match s.network_mode.strip_prefix("service:") {
                Some(next) => name = next.to_string(),
                None => return Ok((name, s)),
            }
        }
        Err(format!("network_mode : chaîne trop longue pour {name:?}"))
    }

    /// Montages d'un service, `${X}` interpolées par `.env` et `env_file` de la stack. Un montage sans destination absolue est ignoré.
    pub fn mounts(&self, d: &dyn Depot, s: &Service) -> Vec<Mount> {
        let base = self.base(d, s);
        let interp = |v: &str| interpolate(v, &base).unwrap_or_else(|| v.to_string());
        let mut out = vec![];
        for v in &s.volumes {
            let m = match v {
                Value::String(x) => {
                    let parts: Vec<&str> = x.split(':').collect();
                    if parts.len() < 2 {
                        continue;
                    }
                    let (src, dst) = (interp(parts[0]), interp(parts[1]));
                    Mount {
                        kind: mount_kind(&src),
                        host: src,
                        container: dst,
                        read_only: parts[2..].contains(&"ro"),
                    }
                }
                Value::Mapping(m) => {
                    let g = |k: &str| interp(&m.get(k).map(scalar).unwrap_or_default());
                    let (src, dst) = (g("source"), g("target"));
                    let ro = m
                        .get("read_only")
                        .and_then(|b| b.as_bool())
                        .unwrap_or(false);
                    let kind = match m.get("type").map(scalar).unwrap_or_default().as_str() {
                        "tmpfs" => MountKind::Tmpfs,
                        "volume" => MountKind::Named,
                        _ => mount_kind(&src),
                    };
                    Mount {
                        kind,
                        host: src,
                        container: dst,
                        read_only: ro,
                    }
                }
                _ => continue,
            };
            if m.container.starts_with('/') {
                out.push(m);
            }
        }
        out
    }
}

/// Valeur interpolée ; `None` si une référence reste non résolue ou si le résultat est vide.
pub fn interpolate(v: &str, base: &BTreeMap<String, String>) -> Option<String> {
    let mut ok = true;
    let r = re_interp().replace_all(v, |c: &regex::Captures| {
        let val = base.get(&c[1]).cloned().unwrap_or_default();
        if !val.is_empty() {
            return val;
        }
        match c.get(2).map(|m| m.as_str()) {
            Some(":-") | Some("-") => c.get(3).map_or(String::new(), |m| m.as_str().to_string()),
            _ => {
                ok = false;
                String::new()
            }
        }
    });
    if r.contains('$') && !ok {
        return None;
    }
    (ok && !r.is_empty()).then(|| r.into_owned())
}

/// Références `${X}` d'une valeur brute, dans l'ordre.
pub fn references(raw: &str) -> Vec<String> {
    re_interp()
        .captures_iter(raw)
        .map(|c| c[1].to_string())
        .collect()
}

pub fn read_env_file(d: &dyn Depot, path: &str, dst: &mut BTreeMap<String, String>) {
    let Some(text) = d.read(path) else { return };
    for l in text.lines() {
        let l = l.trim();
        if l.is_empty() || l.starts_with('#') {
            continue;
        }
        let l = l.strip_prefix("export ").unwrap_or(l);
        let Some((k, v)) = l.split_once('=') else {
            continue;
        };
        let mut v = v.trim();
        let b = v.as_bytes();
        if b.len() >= 2 && (b[0] == b'"' || b[0] == b'\'') && b[b.len() - 1] == b[0] {
            v = &v[1..v.len() - 1];
        }
        if !v.is_empty() {
            dst.insert(k.trim().to_string(), v.to_string());
        }
    }
}

// ---- montages ----

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MountKind {
    /// Chemin hôte absolu.
    Bind,
    /// `./config` : fichier du dépôt déployé par Coolify.
    Relative,
    /// Volume nommé Docker.
    Named,
    Tmpfs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mount {
    pub kind: MountKind,
    /// Chemin hôte (bind), nom du volume (nommé) ou source relative.
    pub host: String,
    pub container: String,
    pub read_only: bool,
}

fn mount_kind(src: &str) -> MountKind {
    if src.starts_with('/') {
        MountKind::Bind
    } else if src.starts_with("./") || src.starts_with("../") || src == "." || src.starts_with('~')
    {
        MountKind::Relative
    } else {
        MountKind::Named
    }
}

/// Chemin de l'hôte d'un chemin de conteneur : le montage bind le plus spécifique qui le couvre. Un volume nommé ou un montage relatif au
/// dépôt est refusé avec un message qui dit quoi faire.
pub fn host_path(mounts: &[Mount], container_path: &str) -> Result<String, String> {
    let cp = super::clean_path(container_path);
    let (mut best, mut named, mut relative): (Option<&Mount>, Option<&Mount>, Option<&Mount>) =
        (None, None, None);
    for m in mounts {
        if !(cp == m.container
            || cp.starts_with(&format!("{}/", m.container.trim_end_matches('/'))))
        {
            continue;
        }
        match m.kind {
            MountKind::Bind => {
                if best.is_none_or(|b| m.container.len() > b.container.len()) {
                    best = Some(m);
                }
            }
            MountKind::Named => named = Some(m),
            MountKind::Relative => relative = Some(m),
            MountKind::Tmpfs => {}
        }
    }
    if let Some(m) = best {
        let rest = cp
            .strip_prefix(m.container.trim_end_matches('/'))
            .unwrap_or("");
        return Ok(super::clean_path(&format!("{}{rest}", m.host)));
    }
    if let Some(m) = named {
        return Err(format!("{cp} est sur le volume nommé Docker {:?} : Zerobyte ne peut pas l'atteindre ; remplacez-le par un bind mount (chemin hôte sous /app-data ou /mnt/hdd)", m.host));
    }
    if let Some(m) = relative {
        return Err(format!("{cp} est monté depuis {:?} (relatif à la stack : fichier du dépôt déployé par Coolify, pas une donnée persistante) ; utilisez un bind mount absolu", m.host));
    }
    Err(format!("aucun montage du service ne couvre {cp}"))
}

/// Moteur de base de données d'une image ; `""` si inconnue.
pub fn engine_of_image(image: &str) -> &'static str {
    let lower = image.to_lowercase();
    let name = lower.rsplit('/').next().unwrap_or("");
    if ["postgres", "pgvecto", "pgvector", "timescaledb"]
        .iter()
        .any(|p| name.starts_with(p))
    {
        "postgres"
    } else if name.starts_with("mongo") {
        "mongodb"
    } else {
        ""
    }
}

/// Port par défaut d'un type de job.
pub fn engine_port(kind: &str) -> Option<u16> {
    match kind {
        "postgres" => Some(5432),
        "mongodb" => Some(27017),
        _ => None,
    }
}

/// Dossier d'un service compose (parent du fichier).
pub fn compose_dir(c: &Compose) -> String {
    dir_of(&c.path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::backups::depot::MemDepot;

    const COMPOSE: &str = r#"
services:
  db:
    image: postgres:16
    hostname: db-host
    env_file: [stack.env]
    environment:
      POSTGRES_USER: ${DB_USER:-pg}
      POSTGRES_PASSWORD: ${DB_PASS}
      POSTGRES_DB: app
    networks:
      db-backup: { aliases: [app-db] }
    ports: ["127.0.0.1:54930:5432/tcp", "5432"]
    volumes:
      - /app-data/db:/var/lib/postgresql/data
      - ./config:/etc/cfg:ro
      - named:/named
      - { type: bind, source: /mnt/hdd/x, target: /x, read_only: true }
  side:
    image: alpine
    network_mode: service:db
"#;

    fn depot() -> MemDepot {
        MemDepot::default()
            .with("s/compose.yaml", COMPOSE)
            .with("s/stack.env", "DB_USER=\"admin\"\n# commentaire\nOTHER=1\n")
    }

    #[test]
    fn env_resolves_references_with_env_files_only() {
        let d = depot();
        let c = Compose::read(&d, "s").unwrap();
        let svc = &c.services["db"];
        let env = c.env(&d, svc);
        assert_eq!(env["POSTGRES_USER"], "admin");
        assert_eq!(env["POSTGRES_DB"], "app");
        assert!(
            !env.contains_key("POSTGRES_PASSWORD"),
            "référence non résolue : clé omise"
        );
        let raw = c.raw_env(&d, svc);
        assert_eq!(references(&raw["POSTGRES_PASSWORD"]), vec!["DB_PASS"]);
        assert_eq!(svc.networks["db-backup"], vec!["app-db"]);
        assert_eq!(svc.ports, vec![(54930, 5432)]);
        assert_eq!(c.owner("side").unwrap().0, "db");
        assert!(c.owner("nulle").unwrap_err().contains("absent"));
    }

    #[test]
    fn mounts_map_container_paths_to_the_host() {
        let d = depot();
        let c = Compose::read(&d, "s").unwrap();
        let m = c.mounts(&d, &c.services["db"]);
        assert_eq!(
            host_path(&m, "/var/lib/postgresql/data/base").unwrap(),
            "/app-data/db/base"
        );
        assert_eq!(host_path(&m, "/x/sub").unwrap(), "/mnt/hdd/x/sub");
        assert!(host_path(&m, "/named/y")
            .unwrap_err()
            .contains("volume nommé"));
        assert!(host_path(&m, "/etc/cfg/a")
            .unwrap_err()
            .contains("relatif à la stack"));
        assert!(host_path(&m, "/ailleurs")
            .unwrap_err()
            .contains("aucun montage"));
        assert!(m.iter().any(|x| x.kind == MountKind::Bind && x.read_only));
    }

    #[test]
    fn engines_are_recognized_from_the_image() {
        for (i, e) in [
            ("postgres:16", "postgres"),
            ("ghcr.io/x/pgvecto-rs:1", "postgres"),
            ("timescale/timescaledb:2", "postgres"),
            ("mongo:7", "mongodb"),
            ("redis", ""),
        ] {
            assert_eq!(engine_of_image(i), e, "{i}");
        }
        assert_eq!(engine_port("mongodb"), Some(27017));
    }

    #[test]
    fn missing_compose_is_reported() {
        assert!(Compose::read(&MemDepot::default(), "s")
            .unwrap_err()
            .contains("aucun compose.yaml dans s"));
    }
}
