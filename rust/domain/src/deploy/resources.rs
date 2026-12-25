//! Fichier d'autorisation `deploy/ressources.yaml` (version 1) : décodage strict puis validation.

use super::backups_config::{BackupsConfig, CronsConfig};
use regex::Regex;
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::OnceLock;

/// Refs acceptées quand `refs` est omise.
pub const DEFAULT_REFS: [&str; 2] = ["refs/heads/main", "refs/heads/master"];

const DEFAULT_DEPLOY_DELAY: u64 = 1200;
const DEFAULT_HEALTH_DELAY: u64 = 600;
const MAX_DELAY: u64 = 7200;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        fn $name() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| Regex::new($pat).unwrap())
        }
    };
}
macro_rules! pub_re {
    ($name:ident, $pat:expr) => {
        pub(crate) fn $name() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| Regex::new($pat).unwrap())
        }
    };
}
re!(re_alias, r"^[a-z0-9-]{3,64}$");
pub_re!(re_uuid, r"^[A-Za-z0-9-]{8,64}$");
pub_re!(re_repo, r"^[A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+$");
re!(re_var_name, r"^[A-Za-z_][A-Za-z0-9_]{0,127}$");
pub_re!(re_coolify, r"^[A-Z][A-Z0-9_]*$");
pub_re!(re_ref, r"^refs/[A-Za-z0-9_./*-]+$");

/// Erreurs de validation, une par ligne.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError(pub Vec<String>);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0.join("\n"))
    }
}
impl std::error::Error for ConfigError {}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ServerRef {
    /// Nom de la paire `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN`.
    #[serde(default)]
    pub coolify: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawVariable {
    #[serde(default, rename = "nom")]
    name: String,
    #[serde(default, rename = "valeur")]
    value: String,
    #[serde(default)]
    rollback: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawResource {
    #[serde(default, rename = "serveur")]
    server: String,
    #[serde(default)]
    uuid: String,
    #[serde(default, rename = "depots")]
    repositories: Vec<String>,
    #[serde(default)]
    refs: Vec<String>,
    #[serde(default, rename = "environnements")]
    environments: Vec<String>,
    #[serde(default, rename = "variable")]
    variable: RawVariable,
    #[serde(default, rename = "delai_deploiement")]
    deploy_delay: i64,
    #[serde(default, rename = "delai_sante")]
    health_delay: i64,
    #[serde(default, rename = "url_sante")]
    health_url: String,
    #[serde(default)]
    crons: Option<CronsConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawConfig {
    #[serde(default)]
    version: i64,
    #[serde(default, rename = "serveurs")]
    servers: BTreeMap<String, ServerRef>,
    #[serde(default, rename = "ressources")]
    resources: BTreeMap<String, RawResource>,
    #[serde(default, rename = "sauvegardes")]
    backups: Option<BackupsConfig>,
}

/// Variable écrite dans Coolify : son nom, la regex ancrée que la valeur doit respecter, et le droit de rollback.
#[derive(Debug, Clone)]
pub struct Variable {
    pub name: String,
    pub value_pattern: String,
    pub rollback: bool,
    regex: Regex,
}

impl Variable {
    pub fn accepts(&self, value: &str) -> bool {
        self.regex.is_match(value)
    }
}

#[derive(Debug, Clone)]
pub struct Resource {
    /// Nom du serveur déclaré dans `serveurs`.
    pub server: String,
    pub uuid: String,
    pub repositories: Vec<String>,
    pub refs: Vec<String>,
    pub environments: Vec<String>,
    pub variable: Variable,
    pub deploy_delay_s: u64,
    pub health_delay_s: u64,
    pub health_url: String,
    /// Bloc facultatif : absent = ce dépôt ne peut pas déclarer de crons Healthchecks.
    pub crons: Option<CronsConfig>,
}

impl Resource {
    /// Nom exact, insensible à la casse (GitHub l'est).
    pub fn allows_repository(&self, repo: &str) -> bool {
        self.repositories
            .iter()
            .any(|d| d.eq_ignore_ascii_case(repo))
    }

    pub fn allows_environment(&self, env: &str) -> bool {
        self.environments.iter().any(|e| e == env)
    }

    /// Motif exact, ou avec `*` valant n'importe quelle suite de caractères.
    pub fn allows_ref(&self, git_ref: &str) -> bool {
        !git_ref.is_empty() && !git_ref.contains("..") && self.refs.iter().any(|m| glob(m, git_ref))
    }
}

fn glob(pattern: &str, s: &str) -> bool {
    if !pattern.contains('*') {
        return pattern == s;
    }
    let parts: Vec<&str> = pattern.split('*').collect();
    let Some(mut rest) = s.strip_prefix(parts[0]) else {
        return false;
    };
    for p in &parts[1..parts.len() - 1] {
        match rest.find(p) {
            Some(i) => rest = &rest[i + p.len()..],
            None => return false,
        }
    }
    rest.ends_with(parts[parts.len() - 1])
}

#[derive(Debug, Clone)]
pub struct ResourcesConfig {
    pub servers: BTreeMap<String, ServerRef>,
    pub resources: BTreeMap<String, Resource>,
    /// Volet « synchronisation des sauvegardes » ; absent = routes `/v1/sauvegardes` désactivées.
    pub backups: Option<BackupsConfig>,
    /// Empreinte du fichier, journalisée au démarrage.
    pub sha256: String,
}

impl ResourcesConfig {
    /// Décode en mode strict (clés inconnues refusées, un seul document) puis applique les règles de validation.
    pub fn parse(text: &str) -> Result<Self, ConfigError> {
        let err = |m: String| ConfigError(vec![m]);
        if text.trim().is_empty() {
            return Err(err("fichier vide".into()));
        }
        let raw: RawConfig =
            serde_yaml::from_str(text).map_err(|e| err(format!("décodage YAML: {e}")))?;
        let sha256: String = Sha256::digest(text.as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        Self::validate(raw, sha256)
    }

    fn validate(mut raw: RawConfig, sha256: String) -> Result<Self, ConfigError> {
        let mut errs: Vec<String> = vec![];
        if raw.version != 1 {
            errs.push(format!(
                "version {} non prise en charge (attendu 1)",
                raw.version
            ));
        }
        for (name, s) in &raw.servers {
            if !re_coolify().is_match(&s.coolify) {
                errs.push(format!(
                    "serveur {name:?}: nom de paire Coolify invalide {:?}",
                    s.coolify
                ));
            }
        }
        if raw.resources.is_empty() {
            errs.push("aucune ressource déclarée".into());
        }
        let mut seen_uuids: BTreeMap<String, String> = BTreeMap::new();
        let mut resources = BTreeMap::new();
        let mut backup_errs = vec![];
        if let Some(b) = raw.backups.as_mut() {
            backup_errs = b.validate();
        }
        for (alias, r) in raw.resources.iter_mut() {
            let p = format!("ressource {alias}: ");
            let mut add = |m: String| errs.push(format!("{p}{m}"));
            if !re_alias().is_match(alias) {
                add("alias invalide (^[a-z0-9-]{3,64}$)".into());
            }
            if !raw.servers.contains_key(&r.server) {
                add(format!("serveur {:?} non déclaré", r.server));
            }
            if !re_uuid().is_match(&r.uuid) {
                add("uuid mal formé".into());
            } else if let Some(other) = seen_uuids.get(&r.uuid) {
                add(format!("uuid déjà utilisé par {other}"));
            } else {
                seen_uuids.insert(r.uuid.clone(), alias.clone());
            }
            if r.repositories.is_empty() {
                add("aucun dépôt".into());
            }
            for d in &r.repositories {
                if d.contains('*') || !re_repo().is_match(d) {
                    add(format!(
                        "dépôt {d:?} invalide (nom exact proprietaire/depot, pas de joker)"
                    ));
                }
            }
            for rf in &r.refs {
                if rf == "refs/*" || !re_ref().is_match(rf) || rf.contains("..") {
                    add(format!("ref {rf:?} invalide"));
                }
            }
            let refs = if r.refs.is_empty() {
                DEFAULT_REFS.iter().map(|s| s.to_string()).collect()
            } else {
                r.refs.clone()
            };
            if r.environments.is_empty() {
                add("aucun environnement".into());
            }
            for e in &r.environments {
                if e.is_empty() || e.contains('*') {
                    add(format!("environnement {e:?} invalide"));
                }
            }
            if !re_var_name().is_match(&r.variable.name) {
                add("variable: nom invalide".into());
            }
            let pattern = &r.variable.value;
            let mut compiled = None;
            if pattern.is_empty() {
                add("variable: regex de valeur absente".into());
            } else if !pattern.starts_with('^')
                || !pattern.ends_with('$')
                || pattern.ends_with("\\$")
            {
                add("variable: la regex doit être ancrée (^…$)".into());
            } else {
                match Regex::new(pattern) {
                    Ok(re) => compiled = Some(re),
                    Err(e) => add(format!("variable: regex non compilable: {e}")),
                }
            }
            let delay = |v: i64, default: u64| if v == 0 { default as i64 } else { v };
            let (dd, hd) = (
                delay(r.deploy_delay, DEFAULT_DEPLOY_DELAY),
                delay(r.health_delay, DEFAULT_HEALTH_DELAY),
            );
            if dd < 0 || hd < 0 || dd > MAX_DELAY as i64 || hd > MAX_DELAY as i64 {
                add(format!("délais hors bornes (1..{MAX_DELAY} s)"));
            }
            if !r.health_url.is_empty() && !r.health_url.starts_with("https://") {
                add("url_sante doit être en https".into());
            }
            if let Some(c) = r.crons.as_mut() {
                for m in c.validate(raw.backups.as_ref()) {
                    add(format!("crons : {m}"));
                }
            }
            if let Some(re) = compiled {
                resources.insert(
                    alias.clone(),
                    Resource {
                        server: r.server.clone(),
                        uuid: r.uuid.clone(),
                        repositories: r.repositories.clone(),
                        refs,
                        environments: r.environments.clone(),
                        variable: Variable {
                            name: r.variable.name.clone(),
                            value_pattern: pattern.clone(),
                            rollback: r.variable.rollback,
                            regex: re,
                        },
                        deploy_delay_s: dd.max(0) as u64,
                        health_delay_s: hd.max(0) as u64,
                        health_url: r.health_url.clone(),
                        crons: r.crons.clone(),
                    },
                );
            }
        }
        errs.extend(backup_errs);
        if !errs.is_empty() {
            return Err(ConfigError(errs));
        }
        Ok(Self {
            servers: raw.servers,
            resources,
            backups: raw.backups,
            sha256,
        })
    }

    /// Au moins une ressource cible ce serveur.
    pub fn server_in_use(&self, name: &str) -> bool {
        self.resources.values().any(|r| r.server == name)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BASE: &str = r#"
version: 1
serveurs:
  project: { coolify: PROJECT }
  data2:   { coolify: DATA2 }
ressources:
  riftbound-api:
    serveur: project
    uuid: "abcdefghijklmnop12345678"
    depots: [silvainlud/riftbound-api]
    environnements: [production]
    variable:
      nom: IMAGE_TAG
      valeur: '^[A-Za-z0-9._-]{1,128}$'
      rollback: true
"#;

    #[test]
    fn valid_file_gets_defaults_and_a_digest() {
        let c = ResourcesConfig::parse(BASE).unwrap();
        let r = &c.resources["riftbound-api"];
        assert_eq!(r.refs, ["refs/heads/main", "refs/heads/master"]);
        assert_eq!((r.deploy_delay_s, r.health_delay_s), (1200, 600));
        assert_eq!(c.sha256.len(), 64);
        assert!(r.variable.accepts("1.4.2"));
        assert!(!r.variable.accepts("1.4.2\n$(id)"));
    }

    #[test]
    fn explicit_refs_are_kept() {
        let y = BASE.replace(
            "    environnements:",
            "    refs: [refs/tags/v*]\n    environnements:",
        );
        let c = ResourcesConfig::parse(&y).unwrap();
        assert_eq!(c.resources["riftbound-api"].refs, ["refs/tags/v*"]);
    }

    #[test]
    fn invalid_files_are_refused() {
        let variable = "    variable:\n      nom: IMAGE_TAG\n      valeur: '^[A-Za-z0-9._-]{1,128}$'\n      rollback: true\n";
        let other = BASE
            .replace("riftbound-api:\n", "autre-api:\n")
            .split_once("ressources:\n")
            .unwrap()
            .1
            .to_string();
        let cases: Vec<(&str, String)> = vec![
            (
                "clé inconnue",
                BASE.replace("serveur: project", "serveur: project\n    truc: 1"),
            ),
            (
                "regex non ancrée",
                BASE.replace("'^[A-Za-z0-9._-]{1,128}$'", "'[a-z]+'"),
            ),
            (
                "regex début seul",
                BASE.replace("'^[A-Za-z0-9._-]{1,128}$'", "'^[a-z]+'"),
            ),
            (
                "regex non compilable",
                BASE.replace("'^[A-Za-z0-9._-]{1,128}$'", "'^([a-z$'"),
            ),
            (
                "serveur inconnu",
                BASE.replace("serveur: project", "serveur: nulle"),
            ),
            (
                "dépôt joker",
                BASE.replace("silvainlud/riftbound-api", "'*'"),
            ),
            (
                "dépôt avec joker",
                BASE.replace("silvainlud/riftbound-api", "silvainlud/*"),
            ),
            (
                "dépôt sans owner",
                BASE.replace("silvainlud/riftbound-api", "riftbound-api"),
            ),
            (
                "alias invalide",
                BASE.replace("riftbound-api:\n", "Rift_API:\n"),
            ),
            (
                "alias trop court",
                BASE.replace("riftbound-api:\n", "ab:\n"),
            ),
            ("version inconnue", BASE.replace("version: 1", "version: 2")),
            ("sans environnement", BASE.replace("[production]", "[]")),
            (
                "sans dépôt",
                BASE.replace("[silvainlud/riftbound-api]", "[]"),
            ),
            ("sans variable", BASE.replace(variable, "")),
            (
                "nom variable invalide",
                BASE.replace("IMAGE_TAG", "IMAGE TAG"),
            ),
            (
                "uuid invalide",
                BASE.replace("abcdefghijklmnop12345678", "x y"),
            ),
            (
                "ref hors refs/",
                BASE.replace(
                    "    environnements:",
                    "    refs: [main]\n    environnements:",
                ),
            ),
            (
                "ref joker seule",
                BASE.replace(
                    "    environnements:",
                    "    refs: ['*']\n    environnements:",
                ),
            ),
            (
                "délai négatif",
                BASE.replace(
                    "    environnements:",
                    "    delai_deploiement: -1\n    environnements:",
                ),
            ),
            (
                "délai trop grand",
                BASE.replace(
                    "    environnements:",
                    "    delai_sante: 9000\n    environnements:",
                ),
            ),
            (
                "url santé http",
                BASE.replace(
                    "    environnements:",
                    "    url_sante: http://x.org/h\n    environnements:",
                ),
            ),
            (
                "alias en double",
                format!("{BASE}  riftbound-api:\n    serveur: project\n"),
            ),
            ("uuid en double", format!("{BASE}{other}")),
            ("fichier vide", String::new()),
            ("deux documents", format!("{BASE}---\nversion: 1\n")),
        ];
        for (name, y) in cases {
            assert!(
                ResourcesConfig::parse(&y).is_err(),
                "{name} : une erreur est attendue"
            );
        }
    }

    #[test]
    fn ref_matching_supports_a_wildcard() {
        let mut c = ResourcesConfig::parse(BASE).unwrap();
        let r = c.resources.get_mut("riftbound-api").unwrap();
        r.refs = vec!["refs/heads/main".into(), "refs/tags/v*".into()];
        for (git_ref, ok) in [
            ("refs/heads/main", true),
            ("refs/heads/main2", false),
            ("refs/heads/feature", false),
            ("refs/tags/v1.2.3", true),
            ("refs/tags/x1", false),
            ("refs/pull/1/merge", false),
            ("", false),
            ("refs/heads/main/../x", false),
        ] {
            assert_eq!(r.allows_ref(git_ref), ok, "{git_ref:?}");
        }
    }

    #[test]
    fn example_files_of_the_repository_are_accepted() {
        let valid = include_str!("../../testdata/valide.yaml");
        assert!(ResourcesConfig::parse(valid).is_ok());
        let pilot =
            ResourcesConfig::parse(include_str!("../../testdata/cloud-infra-pilote.yaml")).unwrap();
        assert!(!pilot.server_in_use("data2") && pilot.server_in_use("project"));
    }
}
