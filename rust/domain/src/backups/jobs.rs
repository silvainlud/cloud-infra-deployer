//! `jobs.yaml` v2 : source de vérité des sauvegardes. Lecture stricte (clés inconnues refusées), valeurs par défaut, noms des variables
//! d'environnement secrètes. Aucun accès disque : la résolution contre le dépôt est dans la couche application.

use super::env as envv;
use super::lazy_re;
use super::plan::Retention;
use serde::{Deserialize, Deserializer};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::time::Duration;

/// Version du format de `jobs.yaml`.
pub const FILE_VERSION: u32 = 2;

pub const MIGRATION_V1_MESSAGE: &str = "jobs.yaml : version 1 (jobs à plat) non prise en charge, la version 2 est obligatoire. Migration : mettez « version: 2 » ; déplacez les jobs actuels sous « jobs.database » (contenu inchangé) ; ajoutez un attribut « nom » (libellé lisible) à chaque job ; ajoutez les sections « zerobyte », « agents » (facultative) et « defauts.fichiers » et les jobs de fichiers sous « jobs.files » (voir docs/specs/sauvegardes.md de cloud-infra)";

lazy_re!(
    re_source,
    r"^([a-z0-9-]+)/([A-Za-z0-9._/-]+)#([A-Za-z0-9._-]+)$"
);
lazy_re!(re_server, r"^[a-z0-9-]+$");

/// Durée « 2h », « 90m », « 1h30m » (syntaxe de Go).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Span(pub Duration);

pub fn parse_duration(s: &str) -> Option<Duration> {
    let mut rest = s.trim();
    if rest.is_empty() {
        return None;
    }
    if rest == "0" {
        return Some(Duration::ZERO);
    }
    let mut total = 0f64;
    while !rest.is_empty() {
        let end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let n: f64 = rest[..end].parse().ok()?;
        rest = &rest[end..];
        let unit_end = rest
            .find(|c: char| c.is_ascii_digit() || c == '.')
            .unwrap_or(rest.len());
        let secs = match &rest[..unit_end] {
            "ns" => 1e-9,
            "us" | "µs" => 1e-6,
            "ms" => 1e-3,
            "s" => 1.0,
            "m" => 60.0,
            "h" => 3600.0,
            _ => return None,
        };
        total += n * secs;
        rest = &rest[unit_end..];
    }
    Some(Duration::from_secs_f64(total))
}

impl<'de> Deserialize<'de> for Span {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let s = String::deserialize(d)?;
        parse_duration(&s)
            .map(Span)
            .ok_or_else(|| serde::de::Error::custom(format!("durée {s:?} invalide (exemple : 2h)")))
    }
}

/// Intégration Healthchecks : `id` (UUID du canal) prioritaire sur le nom.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Channel {
    #[serde(default)]
    pub id: String,
    #[serde(rename = "nom", default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamespaceHc {
    #[serde(rename = "projet", default)]
    pub project: String,
    #[serde(rename = "projet_id", default)]
    pub project_id: String,
    /// Absent (`None`) ≠ liste vide : les canaux d'un check existant ne sont pas touchés / sont retirés.
    #[serde(rename = "canaux", default)]
    pub channels: Option<Vec<Channel>>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NamespaceDb {
    #[serde(default)]
    pub workspace: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Namespace {
    #[serde(rename = "nom", default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub healthchecks: NamespaceHc,
    #[serde(default)]
    pub databasus: NamespaceDb,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Buckets {
    #[serde(default)]
    pub database: String,
    #[serde(default)]
    pub files: String,
}

/// Service du dépôt (`stack` = `<serveur>/<stack>`).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tool {
    #[serde(default)]
    pub stack: String,
    #[serde(default)]
    pub service: String,
    #[serde(default)]
    pub ping_url: String,
    #[serde(default)]
    pub url: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Gateway {
    #[serde(default)]
    pub stack: String,
    #[serde(default)]
    pub service: String,
    #[serde(rename = "serveur", default)]
    pub server: String,
    #[serde(rename = "hote", default)]
    pub host: String,
    /// Clé du nœud dans `commun/headscale/ips-tailnet.yaml` (section `noeuds`).
    #[serde(rename = "ip_cle", default)]
    pub ip_key: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerHost {
    #[serde(rename = "hote", default)]
    pub host: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Storage {
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(default)]
    pub endpoint: String,
    #[serde(default)]
    pub region: String,
    #[serde(default)]
    pub buckets: Buckets,
    #[serde(default)]
    pub prefix: String,
    /// Absent = style path.
    #[serde(default)]
    pub path_style: Option<bool>,
    #[serde(default)]
    pub compression: String,
}

impl Storage {
    /// Mode de compression du dépôt restic de Zerobyte (défaut auto).
    pub fn zerobyte_compression(&self) -> String {
        if self.compression.is_empty() {
            "auto".into()
        } else {
            self.compression.clone()
        }
    }
    pub fn path_style(&self) -> bool {
        self.path_style.unwrap_or(true)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckDefault {
    #[serde(default)]
    pub grace: Span,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PingDefault {
    #[serde(rename = "debut", default)]
    pub start: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DatabaseDefaults {
    /// Fuseau des cron `database` : Databasus les lit toujours en UTC (seule valeur acceptée, `UTC` par défaut).
    #[serde(rename = "fuseau", default)]
    pub timezone: String,
    #[serde(default)]
    pub mode: String,
    #[serde(rename = "compte_lecture_seule", default)]
    pub readonly_account: String,
    #[serde(default)]
    pub retention: Option<Retention>,
    #[serde(default)]
    pub check: Option<CheckDefault>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesDefaults {
    #[serde(default)]
    pub retention: Option<Retention>,
    #[serde(default)]
    pub check: Option<CheckDefault>,
    #[serde(default)]
    pub ping: Option<PingDefault>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    #[serde(rename = "stockage", default)]
    pub storage: String,
    #[serde(rename = "fuseau", default)]
    pub timezone: String,
    #[serde(default)]
    pub database: DatabaseDefaults,
    #[serde(default)]
    pub files: FilesDefaults,
}

/// Noms de variables lus dans la ressource Coolify de la stack de la source (jamais de valeur).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Credentials {
    #[serde(rename = "utilisateur", default)]
    pub user: String,
    #[serde(rename = "mot_de_passe", default)]
    pub password: String,
    /// Stacks sœurs `<serveur>/<stack>` dont la ressource Coolify est cherchée ensuite.
    #[serde(rename = "aussi", default)]
    pub also: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckJob {
    #[serde(default)]
    pub slug: String,
    #[serde(default)]
    pub grace: Option<Span>,
    #[serde(rename = "canaux", default)]
    pub channels: Option<Vec<Channel>>,
}

/// Job `database` (Databasus).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DbJob {
    #[serde(rename = "nom", default)]
    pub name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub source: String,
    #[serde(rename = "type", default)]
    pub kind: String,
    #[serde(rename = "via", default)]
    pub via: String,
    #[serde(default)]
    pub cron: String,
    #[serde(default)]
    pub retention: Option<Retention>,
    #[serde(default)]
    pub check: CheckJob,
    #[serde(rename = "identifiants", default)]
    pub credentials: Option<Credentials>,
    #[serde(rename = "stockage", default)]
    pub storage: String,
    #[serde(rename = "base", default)]
    pub database: String,
    #[serde(rename = "compte_lecture_seule", default)]
    pub readonly_account: String,
    #[serde(default)]
    pub auth_database: String,
    #[serde(rename = "connexion_directe", default)]
    pub direct_connection: bool,
}

/// Job `files` (Zerobyte).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FilesJob {
    #[serde(rename = "nom", default)]
    pub name: String,
    #[serde(default)]
    pub namespace: String,
    #[serde(default)]
    pub sources: Vec<String>,
    #[serde(default)]
    pub cron: String,
    #[serde(default)]
    pub retention: Option<Retention>,
    #[serde(default)]
    pub check: CheckJob,
    #[serde(rename = "stockage", default)]
    pub storage: String,
    #[serde(default)]
    pub agent: String,
    #[serde(rename = "avant", default)]
    pub before: String,
    #[serde(rename = "a_chaud", default)]
    pub hot: bool,
    #[serde(rename = "exclure", default)]
    pub exclude: Vec<String>,
    #[serde(rename = "actif", default)]
    pub active: Option<bool>,
    #[serde(default)]
    pub ping: Option<PingDefault>,
}

impl FilesJob {
    pub fn is_active(&self) -> bool {
        self.active.unwrap_or(true)
    }
    /// Ping `/start` voulu : job, puis défauts, puis oui.
    pub fn start_ping(&self, d: &FilesDefaults) -> bool {
        self.ping
            .as_ref()
            .and_then(|p| p.start)
            .or_else(|| d.ping.as_ref().and_then(|p| p.start))
            .unwrap_or(true)
    }
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Jobs {
    #[serde(default)]
    pub database: BTreeMap<String, DbJob>,
    #[serde(default)]
    pub files: BTreeMap<String, FilesJob>,
}

/// Machine distante (agent Zerobyte).
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Agent {
    #[serde(default)]
    pub stack: String,
    #[serde(default)]
    pub service: String,
    #[serde(default)]
    pub machine: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JobsFile {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub namespaces: BTreeMap<String, Namespace>,
    #[serde(default)]
    pub databasus: Tool,
    #[serde(default)]
    pub healthchecks: Tool,
    /// Service de la gateway dont l'environnement doit déclarer les variables secrètes.
    #[serde(default)]
    pub deployer: Tool,
    #[serde(default)]
    pub zerobyte: Tool,
    #[serde(default)]
    pub agents: BTreeMap<String, Agent>,
    #[serde(rename = "passerelles", default)]
    pub gateways: BTreeMap<String, Gateway>,
    #[serde(rename = "serveurs", default)]
    pub servers: BTreeMap<String, ServerHost>,
    #[serde(rename = "stockages", default)]
    pub storages: BTreeMap<String, Storage>,
    #[serde(rename = "defauts", default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub jobs: Jobs,
    #[serde(skip)]
    pub sha256: String,
}

impl JobsFile {
    /// Lecture stricte : version 1 reconnue avant le décodage (message de migration), anciens agencements refusés avec la correction.
    pub fn decode(text: &str) -> Result<Self, String> {
        let raw: serde_yaml::Value =
            serde_yaml::from_str(text).map_err(|e| format!("jobs.yaml : {e}"))?;
        if raw.is_null() {
            return Err("jobs.yaml : fichier vide".into());
        }
        if raw.get("version").and_then(|v| v.as_u64()) == Some(1) {
            return Err(MIGRATION_V1_MESSAGE.into());
        }
        check_old_defaults(&raw)?;
        check_old_bucket(&raw)?;
        let mut f: JobsFile =
            serde_yaml::from_value(raw).map_err(|e| format!("jobs.yaml : {e}"))?;
        f.sha256 = hex(&Sha256::digest(text.as_bytes()));
        if f.version != FILE_VERSION {
            return Err(format!(
                "jobs.yaml : version {} non prise en charge (attendu {FILE_VERSION})",
                f.version
            ));
        }
        Ok(f)
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn check_old_defaults(raw: &serde_yaml::Value) -> Result<(), String> {
    let Some(d) = raw.get("defauts").and_then(|d| d.as_mapping()) else {
        return Ok(());
    };
    let mut m: Vec<String> = vec![];
    for k in ["mode", "compte_lecture_seule", "retention", "check"] {
        if d.contains_key(k) {
            m.push(format!(
                "defauts.{k} : clé de `jobs.database`, à déplacer dans defauts.database.{k}"
            ));
        }
    }
    if d.contains_key("fichiers") {
        m.push("defauts.fichiers : renommé defauts.files (comme jobs.files)".into());
    }
    for t in ["database", "files"] {
        if d.get(t)
            .and_then(|s| s.get("stockage"))
            .and_then(|s| s.as_str())
            .is_some_and(|s| !s.is_empty())
        {
            m.push(format!("defauts.{t}.stockage : le stockage par défaut est unique, à placer à la racine de defauts (defauts.stockage)"));
        }
    }
    if m.is_empty() {
        return Ok(());
    }
    Err(format!("jobs.yaml : ancien agencement de `defauts` refusé (la racine ne garde que stockage et fuseau, ce dernier étant celui des jobs `files` ; le reste est sous defauts.database et defauts.files) :\n  - {}", m.join("\n  - ")))
}

fn check_old_bucket(raw: &serde_yaml::Value) -> Result<(), String> {
    let Some(s) = raw.get("stockages").and_then(|s| s.as_mapping()) else {
        return Ok(());
    };
    let mut m: Vec<String> = vec![];
    for (k, v) in s {
        if let (Some(k), Some(b)) = (k.as_str(), v.get("bucket").and_then(|b| b.as_str())) {
            if !b.is_empty() {
                m.push(format!("stockages.{k}.bucket : remplacer par « buckets: {{ database: {b}, files: <bucket propre à Zerobyte> }} » (Databasus et Zerobyte ont chacun leur bucket)"));
            }
        }
    }
    if m.is_empty() {
        return Ok(());
    }
    m.sort();
    Err(format!(
        "jobs.yaml : ancien champ `bucket` refusé :\n  - {}",
        m.join("\n  - ")
    ))
}

/// Source décomposée de `<serveur>/<stack>#<service>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Source {
    pub server: String,
    pub stack: String,
    pub service: String,
}

impl std::fmt::Display for Source {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}#{}", self.server, self.stack, self.service)
    }
}

pub fn parse_source(v: &str) -> Result<Source, String> {
    let c = re_source()
        .captures(v)
        .ok_or_else(|| format!("source {v:?} invalide (attendu <serveur>/<stack>#<service>)"))?;
    Ok(Source {
        server: c[1].into(),
        stack: c[2].trim_matches('/').into(),
        service: c[3].into(),
    })
}

/// `<serveur>/<stack>` décomposé.
pub fn parse_stack(v: &str) -> Result<(String, String), String> {
    match v.split_once('/') {
        Some((s, st)) if re_server().is_match(s) && !st.is_empty() => {
            Ok((s.into(), st.trim_matches('/').into()))
        }
        _ => Err(format!("stack {v:?} invalide (attendu <serveur>/<stack>)")),
    }
}

/// Source d'un job `files` : `<serveur>/<stack>#<service>:<chemin dans le conteneur>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileSourceDecl {
    pub source: Source,
    /// Chemin dans le conteneur, nettoyé.
    pub path: String,
}

lazy_re!(
    re_file_source,
    r"^([a-z0-9-]+)/([A-Za-z0-9._/-]+)#([A-Za-z0-9._-]+):(/[^\s:]*)$"
);

pub fn parse_file_source(v: &str) -> Result<FileSourceDecl, String> {
    let c = re_file_source().captures(v).ok_or_else(|| format!("source {v:?} invalide (attendu <serveur>/<stack>#<service>:<chemin dans le conteneur>)"))?;
    let path = super::clean_path(&c[4]);
    if path == "/" {
        return Err(format!(
            "source {v:?} : la racine du conteneur n'est pas une source"
        ));
    }
    Ok(FileSourceDecl {
        source: Source {
            server: c[1].into(),
            stack: c[2].trim_matches('/').into(),
            service: c[3].into(),
        },
        path,
    })
}

/// `<serveur>/<stack>` d'une source `<serveur>/<stack>#<service>`.
pub fn stack_of(source: &str) -> &str {
    source.split_once('#').map_or(source, |(s, _)| s)
}

/// Variables d'environnement secrètes attendues (voir `env`).
pub fn api_hc_var(ns: &str) -> String {
    envv::healthchecks_api_key_var(ns)
}

impl Retention {
    /// Rétention vide ou négative : refusée.
    pub fn is_invalid(&self) -> bool {
        self.is_empty() || self.has_negative()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_follow_go_syntax() {
        assert_eq!(parse_duration("2h"), Some(Duration::from_secs(7200)));
        assert_eq!(parse_duration("90m"), Some(Duration::from_secs(5400)));
        assert_eq!(parse_duration("1h30m"), Some(Duration::from_secs(5400)));
        assert_eq!(parse_duration("30s"), Some(Duration::from_secs(30)));
        assert_eq!(parse_duration("2 jours"), None);
        assert_eq!(parse_duration(""), None);
    }

    #[test]
    fn unknown_keys_and_old_formats_are_refused_with_the_fix() {
        assert!(JobsFile::decode("version: 2\nport: 5432\n").is_err());
        assert_eq!(
            JobsFile::decode("version: 1\njobs: {}\n").unwrap_err(),
            MIGRATION_V1_MESSAGE
        );
        let e = JobsFile::decode(
            "version: 2\ndefauts:\n  retention: { horaires: 1 }\n  fichiers: {}\n",
        )
        .unwrap_err();
        assert!(
            e.contains("defauts.retention") && e.contains("defauts.fichiers"),
            "{e}"
        );
        let e = JobsFile::decode("version: 2\nstockages:\n  s3: { type: s3, bucket: b }\n")
            .unwrap_err();
        assert!(
            e.contains("stockages.s3.bucket") && e.contains("buckets:"),
            "{e}"
        );
        assert!(JobsFile::decode("").unwrap_err().contains("vide"));
        assert!(JobsFile::decode("version: 3\n")
            .unwrap_err()
            .contains("version 3"));
    }

    #[test]
    fn channels_keep_the_absent_versus_empty_distinction() {
        let f = JobsFile::decode("version: 2\nnamespaces:\n  a: { nom: A, healthchecks: { canaux: [] } }\n  b: { nom: B }\n").unwrap();
        assert_eq!(f.namespaces["a"].healthchecks.channels, Some(vec![]));
        assert_eq!(f.namespaces["b"].healthchecks.channels, None);
        assert_eq!(f.sha256.len(), 64);
    }

    #[test]
    fn sources_are_parsed_and_the_container_root_refused() {
        assert_eq!(
            parse_source("data2/immich#postgres").unwrap().to_string(),
            "data2/immich#postgres"
        );
        assert!(parse_source("immich").is_err());
        let s = parse_file_source("data2/paperless#web:/usr/src/./media/").unwrap();
        assert_eq!(
            (s.source.service.as_str(), s.path.as_str()),
            ("web", "/usr/src/media")
        );
        assert!(parse_file_source("data2/x#y:/").is_err());
        assert_eq!(
            parse_stack("data2/backups/databasus").unwrap(),
            ("data2".into(), "backups/databasus".into())
        );
        assert!(parse_stack("data2").is_err());
    }
}
