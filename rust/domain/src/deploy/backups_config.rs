//! Blocs `sauvegardes` (liste blanche de la synchronisation Databasus / Zerobyte / Healthchecks) et `crons`
//! (périmètre des crons Healthchecks d'une ressource) de `ressources.yaml`.

use super::claims::Claims;
use super::resources::{re_coolify, re_ref, re_repo, re_uuid};
use super::Denied;
use regex::Regex;
use serde::{Deserialize, Deserializer};
use std::collections::BTreeMap;
use std::sync::OnceLock;

pub const CRONS_DEFAULT_MAX: u32 = 20;
pub const CRONS_MAX_MAX: u32 = 200;
const DEFAULT_DELAY_MIN: u32 = 20;

fn re_var() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[A-Z_][A-Z0-9_]{0,99}$").unwrap())
}
pub(crate) fn re_namespace() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| Regex::new(r"^[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?$").unwrap())
}
fn re_workflow() -> &'static Regex {
    static R: OnceLock<Regex> = OnceLock::new();
    R.get_or_init(|| {
        Regex::new(r"^\.github/workflows/[A-Za-z0-9_.-]+\.ya?ml@refs/[A-Za-z0-9_./-]+$").unwrap()
    })
}

/// Nom d'équipe en majuscules, insensible à la casse (`infra` → `INFRA`) ; l'alias `projet` des `.coolify.yaml` désigne `PROJECT`.
pub fn normalize_team(s: &str) -> String {
    let up = s.trim().to_uppercase();
    if up == "PROJET" {
        "PROJECT".into()
    } else {
        up
    }
}

fn http_url_ok(u: &str) -> bool {
    url::Url::parse(u).is_ok_and(|p| {
        matches!(p.scheme(), "http" | "https")
            && p.host_str().is_some()
            && p.username().is_empty()
            && p.password().is_none()
            && p.query().is_none()
    })
}

/// Ressource Coolify (application ou service Docker Compose) dont la gateway peut lire des variables.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CoolifyResource {
    /// Facultatif et indicatif : l'équipe choisit le jeton, jamais le serveur.
    pub server: String,
    /// Équipe Coolify = nom de la paire `COOLIFY_<NOM>_URL` / `_TOKEN`.
    pub team: String,
    pub uuid: String,
    /// `application` ou `service`.
    pub kind: String,
    pub variables: Vec<String>,
    /// Portées des variables partagées `{{project.X}}` / `{{environment.X}}`.
    pub project: String,
    pub environment: String,
    pub shared_variables: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawCoolifyResource {
    #[serde(default)]
    serveur: String,
    #[serde(default)]
    equipe: String,
    /// Ancien nom de `equipe`.
    #[serde(default)]
    coolify: String,
    #[serde(default)]
    uuid: String,
    #[serde(default, rename = "type")]
    kind: String,
    #[serde(default)]
    variables: Vec<String>,
    #[serde(default)]
    projet: String,
    #[serde(default)]
    environnement: String,
    #[serde(default)]
    variables_partagees: Vec<String>,
}

impl<'de> Deserialize<'de> for CoolifyResource {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let r = RawCoolifyResource::deserialize(d)?;
        if !r.equipe.is_empty() && !r.coolify.is_empty() && r.equipe != r.coolify {
            return Err(serde::de::Error::custom(
                "equipe et coolify (ancien nom) divergent : gardez equipe",
            ));
        }
        let team = if r.equipe.is_empty() {
            r.coolify
        } else {
            r.equipe
        };
        Ok(Self {
            server: r.serveur,
            team: normalize_team(&team),
            uuid: r.uuid,
            kind: r.kind,
            variables: r.variables,
            project: r.projet,
            environment: r.environnement,
            shared_variables: r.variables_partagees,
        })
    }
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackupsConfig {
    #[serde(default, rename = "depots")]
    pub repositories: Vec<String>,
    #[serde(default)]
    pub refs: Vec<String>,
    #[serde(default, rename = "environnements")]
    pub environments: Vec<String>,
    #[serde(default)]
    pub workflows: Vec<String>,
    /// Seuls ces namespaces (donc leurs secrets) peuvent être traités.
    #[serde(default)]
    pub namespaces: Vec<String>,
    #[serde(default)]
    pub databasus_url: String,
    #[serde(default, rename = "healthchecks_url")]
    pub healthchecks_url: String,
    /// Interface web de Healthchecks, pour les liens des rapports.
    #[serde(default, rename = "healthchecks_site_url")]
    pub healthchecks_site_url: String,
    /// Domaine de ping vu par Databasus.
    #[serde(default, rename = "healthchecks_ping_url")]
    pub healthchecks_ping_url: String,
    /// Facultatif tant qu'aucun job `files` n'existe.
    #[serde(default)]
    pub zerobyte_url: String,
    #[serde(default, rename = "delai_minutes")]
    pub delay_minutes: u32,
    #[serde(default, rename = "ressources")]
    pub resources: BTreeMap<String, CoolifyResource>,
}

impl BackupsConfig {
    pub(crate) fn validate(&mut self) -> Vec<String> {
        let mut e: Vec<String> = vec![];
        let mut add = |m: String| e.push(format!("sauvegardes : {m}"));
        if self.repositories.is_empty()
            || self.refs.is_empty()
            || self.environments.is_empty()
            || self.workflows.is_empty()
            || self.namespaces.is_empty()
        {
            add("depots, refs, environnements, workflows et namespaces sont obligatoires".into());
        }
        for d in &self.repositories {
            if !re_repo().is_match(d) || d.contains('*') {
                add(format!(
                    "dépôt {d:?} : nom exact proprietaire/depot attendu"
                ));
            }
        }
        for r in &self.refs {
            if r.contains('*') || !re_ref().is_match(r) {
                add(format!("ref {r:?} : ref exacte attendue (pas de joker)"));
            }
        }
        for n in &self.namespaces {
            if !re_namespace().is_match(n) {
                add(format!("namespace {n:?} invalide"));
            }
        }
        for (name, u) in [
            ("databasus_url", &self.databasus_url),
            ("healthchecks_url", &self.healthchecks_url),
            ("healthchecks_ping_url", &self.healthchecks_ping_url),
        ] {
            if !http_url_ok(u) {
                add(format!("{name} : URL http(s) sans identifiants attendue"));
            }
        }
        if !self.zerobyte_url.is_empty() && !http_url_ok(&self.zerobyte_url) {
            add("zerobyte_url : URL http(s) sans identifiants attendue".into());
        }
        if !self.healthchecks_site_url.is_empty() && !http_url_ok(&self.healthchecks_site_url) {
            add("healthchecks_site_url : URL http(s) sans identifiants attendue".into());
        }
        for (alias, r) in &self.resources {
            if !re_namespace().is_match(alias) {
                add(format!("coolify {alias:?} : alias invalide"));
            }
            if !re_uuid().is_match(&r.uuid) {
                add(format!("coolify {alias:?} : uuid mal formé"));
            }
            if r.kind != "application" && r.kind != "service" {
                add(format!(
                    "coolify {alias:?} : type application ou service attendu"
                ));
            }
            if !re_coolify().is_match(&r.team) {
                add(format!("coolify {alias:?} : « equipe » (paire COOLIFY_<NOM> de l'équipe Coolify, ex. INFRA ou PROJECT) obligatoire"));
            }
            if r.variables.is_empty() {
                add(format!(
                    "coolify {alias:?} : liste blanche de variables obligatoire"
                ));
            }
            for v in &r.variables {
                if !re_var().is_match(v) {
                    add(format!(
                        "coolify {alias:?} : nom de variable {v:?} invalide"
                    ));
                }
            }
        }
        if self.delay_minutes == 0 {
            self.delay_minutes = DEFAULT_DELAY_MIN;
        }
        if !(1..=120).contains(&self.delay_minutes) {
            add("delai_minutes : 1 à 120".into());
        }
        e
    }

    /// Applique les revendications épinglées (dépôt, ref, environnement, workflow exact). La raison n'est que pour le journal d'audit.
    pub fn authorize(&self, cl: &Claims) -> Result<(), Denied> {
        let has = |l: &[String], v: &str| l.iter().any(|x| x == v);
        if !has(&self.repositories, &cl.repository) {
            return Err(Denied(format!("dépôt non autorisé : {}", cl.repository)));
        }
        if !has(&self.refs, &cl.git_ref) {
            return Err(Denied(format!("ref non autorisée : {}", cl.git_ref)));
        }
        if !has(&self.environments, &cl.environment) {
            return Err(Denied(format!(
                "environnement non autorisé : {}",
                cl.environment
            )));
        }
        let prefix = format!("{}/", cl.repository.to_lowercase());
        let Some(suffix) = cl
            .job_workflow_ref
            .to_lowercase()
            .strip_prefix(&prefix)
            .map(String::from)
        else {
            return Err(Denied(format!(
                "job_workflow_ref d'un autre dépôt : {}",
                cl.job_workflow_ref
            )));
        };
        if self.workflows.iter().any(|w| w.to_lowercase() == suffix) {
            Ok(())
        } else {
            Err(Denied(format!(
                "workflow non autorisé : {}",
                cl.job_workflow_ref
            )))
        }
    }

    pub fn allows_namespace(&self, ns: &str) -> bool {
        self.namespaces.iter().any(|n| n == ns)
    }

    /// Équipes Coolify (paires `COOLIFY_<NOM>`) désignées par la liste blanche, triées.
    pub fn teams(&self) -> Vec<String> {
        let mut t: Vec<String> = self.resources.values().map(|r| r.team.clone()).collect();
        t.sort();
        t.dedup();
        t
    }
}

/// Périmètre des crons Healthchecks qu'un dépôt peut déclarer pour une ressource. Le namespace (donc le projet Healthchecks et la clé
/// `HC_API_KEY_<NS>`) est imposé ici, jamais choisi par le dépôt appelant.
#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CronsConfig {
    #[serde(default)]
    pub namespace: String,
    /// Maximum de crons par ressource (défaut 20).
    #[serde(default)]
    pub maximum: u32,
    /// Facultatif : restreint `job_workflow_ref` (`.github/workflows/x.yml@refs/heads/main`).
    #[serde(default)]
    pub workflows: Vec<String>,
}

impl CronsConfig {
    pub(crate) fn validate(&mut self, backups: Option<&BackupsConfig>) -> Vec<String> {
        let mut e = vec![];
        match backups {
            None => e.push(
                "la section sauvegardes est obligatoire (clé d'API et URL de Healthchecks)".into(),
            ),
            Some(_) if !re_namespace().is_match(&self.namespace) => {
                e.push(format!("namespace {:?} invalide", self.namespace))
            }
            Some(b) if !b.allows_namespace(&self.namespace) => e.push(format!(
                "namespace {:?} absent de sauvegardes.namespaces",
                self.namespace
            )),
            Some(_) => {}
        }
        if self.maximum == 0 {
            self.maximum = CRONS_DEFAULT_MAX;
        }
        if !(1..=CRONS_MAX_MAX).contains(&self.maximum) {
            e.push(format!("maximum : 1 à {CRONS_MAX_MAX}"));
        }
        for w in &self.workflows {
            if !re_workflow().is_match(w) || w.contains("..") || w.contains('*') {
                e.push(format!(
                    "workflow {w:?} invalide (.github/workflows/<fichier>.yml@<ref exacte>)"
                ));
            }
        }
        e
    }

    /// Sans liste, tout workflow du dépôt (déjà contraint par dépôt, ref et environnement) est accepté ; sinon le
    /// `job_workflow_ref` (`proprio/depot/.github/workflows/x.yml@ref`) doit correspondre exactement, casse ignorée.
    pub fn allows_workflow(&self, repository: &str, job_workflow_ref: &str) -> bool {
        if self.workflows.is_empty() {
            return true;
        }
        let prefix = format!("{}/", repository.to_lowercase());
        let Some(suffix) = job_workflow_ref
            .to_lowercase()
            .strip_prefix(&prefix)
            .map(String::from)
        else {
            return false;
        };
        self.workflows.iter().any(|w| w.to_lowercase() == suffix)
    }
}

#[cfg(test)]
mod tests {
    use super::super::resources::ResourcesConfig;
    use super::*;

    const BASE: &str = r#"
version: 1
serveurs:
  project: { coolify: PROJECT }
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

    const SAUV: &str = r#"
sauvegardes:
  depots: [silvainlud/cloud-infra]
  refs: [refs/heads/main]
  environnements: [infra-sauvegardes]
  workflows: [".github/workflows/sauvegardes.yml@refs/heads/main"]
  namespaces: [silvain-eu-cloud-provider, multimedia]
  databasus_url: https://databasus.example.test
  healthchecks_url: https://ping.example.test
  healthchecks_ping_url: https://ping.example.test/ping
"#;

    type Tweak = Box<dyn Fn(&mut Claims)>;

    fn sauv() -> String {
        format!("{BASE}{SAUV}")
    }

    fn good() -> Claims {
        Claims {
            repository: "silvainlud/cloud-infra".into(),
            git_ref: "refs/heads/main".into(),
            environment: "infra-sauvegardes".into(),
            job_workflow_ref:
                "silvainlud/cloud-infra/.github/workflows/sauvegardes.yml@refs/heads/main".into(),
            ..Claims::default()
        }
    }

    #[test]
    fn backups_block_validates_and_authorizes() {
        let c = ResourcesConfig::parse(&sauv()).unwrap();
        let b = c.backups.as_ref().unwrap();
        assert!(b.authorize(&good()).is_ok());
        let cases: Vec<(&str, Tweak)> = vec![
            ("dépôt", Box::new(|c| c.repository = "autre/depot".into())),
            ("ref", Box::new(|c| c.git_ref = "refs/heads/dev".into())),
            (
                "environnement",
                Box::new(|c| c.environment = "production".into()),
            ),
            (
                "workflow",
                Box::new(|c| {
                    c.job_workflow_ref =
                        "silvainlud/cloud-infra/.github/workflows/autre.yml@refs/heads/main".into()
                }),
            ),
            (
                "workflow d'un autre dépôt",
                Box::new(|c| {
                    c.job_workflow_ref =
                        "autre/depot/.github/workflows/sauvegardes.yml@refs/heads/main".into()
                }),
            ),
        ];
        for (name, f) in cases {
            let mut cl = good();
            f(&mut cl);
            assert!(b.authorize(&cl).is_err(), "{name} : doit être refusé");
        }
        assert!(b.allows_namespace("multimedia") && !b.allows_namespace("riftbound"));
        assert_eq!(b.delay_minutes, 20);
    }

    #[test]
    fn invalid_backups_blocks_are_rejected() {
        let cases = [
            (
                "sans namespaces",
                sauv().replace(
                    "  namespaces: [silvain-eu-cloud-provider, multimedia]\n",
                    "",
                ),
            ),
            (
                "ref avec joker",
                sauv().replace("refs/heads/main]", "refs/heads/*]"),
            ),
            (
                "URL avec identifiants",
                sauv().replace(
                    "https://databasus.example.test",
                    "https://u:p@databasus.example.test",
                ),
            ),
            (
                "URL absente",
                sauv().replace("  databasus_url: https://databasus.example.test\n", ""),
            ),
            (
                "clé inconnue",
                sauv().replace("  namespaces:", "  truc: 1\n  namespaces:"),
            ),
        ];
        for (name, y) in cases {
            assert!(
                ResourcesConfig::parse(&y).is_err(),
                "{name} : doit être refusé"
            );
        }
        assert!(ResourcesConfig::parse(BASE).unwrap().backups.is_none());
    }

    #[test]
    fn coolify_resources_whitelist() {
        let ok = format!(
            "{}  ressources:\n    keycloak-db: {{ equipe: INFRA, uuid: abcdef12, type: service, variables: [POSTGRES_PASSWORD] }}\n    keycloak-app: {{ coolify: INFRA, uuid: abcdef34, type: application, variables: [KC_DB_USERNAME] }}\n",
            sauv()
        );
        assert!(ResourcesConfig::parse(&ok).is_ok());
        let c = ResourcesConfig::parse(&ok.replace(
            "equipe: INFRA, uuid: abcdef12",
            "equipe: infra, uuid: abcdef12",
        ))
        .unwrap();
        assert_eq!(c.backups.unwrap().resources["keycloak-db"].team, "INFRA");
        let mods = [
            (
                "sans équipe",
                "equipe: INFRA, uuid: abcdef12",
                "uuid: abcdef12",
            ),
            (
                "équipe invalide",
                "equipe: INFRA, uuid: abcdef12",
                "equipe: in fra, uuid: abcdef12",
            ),
            (
                "équipes divergentes",
                "coolify: INFRA, uuid: abcdef34",
                "coolify: INFRA, equipe: PROJECT, uuid: abcdef34",
            ),
            (
                "sans liste",
                "variables: [POSTGRES_PASSWORD]",
                "variables: []",
            ),
            ("variable", "[POSTGRES_PASSWORD]", "[postgres password]"),
            ("type", "type: service", "type: database"),
            ("uuid", "uuid: abcdef12", "uuid: a"),
        ];
        for (name, from, to) in mods {
            assert!(
                ResourcesConfig::parse(&ok.replacen(from, to, 1)).is_err(),
                "{name} : accepté"
            );
        }
    }

    fn crons_cfg(block: &str) -> String {
        sauv().replacen(
            "      rollback: true\n",
            &format!("      rollback: true\n    crons:\n{block}"),
            1,
        )
    }

    #[test]
    fn crons_block_scopes_workflows() {
        let c = ResourcesConfig::parse(&crons_cfg(
            "      namespace: multimedia\n      workflows: [\".github/workflows/deploy.yml@refs/heads/main\"]\n",
        ))
        .unwrap();
        let cr = c.resources["riftbound-api"].crons.as_ref().unwrap();
        assert_eq!(
            (cr.namespace.as_str(), cr.maximum),
            ("multimedia", CRONS_DEFAULT_MAX)
        );
        let repo = "silvainlud/riftbound-api";
        assert!(cr.allows_workflow(
            repo,
            "silvainlud/riftbound-api/.github/workflows/Deploy.yml@refs/heads/main"
        ));
        for w in [
            "silvainlud/riftbound-api/.github/workflows/autre.yml@refs/heads/main",
            "autre/depot/.github/workflows/deploy.yml@refs/heads/main",
            "silvainlud/riftbound-api/.github/workflows/deploy.yml@refs/heads/dev",
            "",
        ] {
            assert!(!cr.allows_workflow(repo, w), "{w:?} devrait être refusé");
        }
        let c2 = ResourcesConfig::parse(&crons_cfg(
            "      namespace: multimedia\n      maximum: 5\n",
        ))
        .unwrap();
        let cr2 = c2.resources["riftbound-api"].crons.as_ref().unwrap();
        assert_eq!(cr2.maximum, 5);
        assert!(cr2.allows_workflow("a/b", "n'importe quoi"));
    }

    #[test]
    fn invalid_crons_blocks_are_rejected() {
        for (name, block) in [
            ("namespace absent de sauvegardes", "      namespace: riftbound\n"),
            ("namespace vide", "      maximum: 3\n"),
            ("maximum trop grand", "      namespace: multimedia\n      maximum: 5000\n"),
            ("workflow avec joker", "      namespace: multimedia\n      workflows: [\".github/workflows/*.yml@refs/heads/main\"]\n"),
            ("workflow sans ref", "      namespace: multimedia\n      workflows: [\".github/workflows/d.yml\"]\n"),
            ("champ inconnu", "      namespace: multimedia\n      depots: [x/y]\n"),
        ] {
            assert!(ResourcesConfig::parse(&crons_cfg(block)).is_err(), "{name} : refus attendu");
        }
        let sans = BASE.replacen(
            "      rollback: true\n",
            "      rollback: true\n    crons:\n      namespace: multimedia\n",
            1,
        );
        let err = ResourcesConfig::parse(&sans).unwrap_err().to_string();
        assert!(err.contains("sauvegardes"), "{err}");
    }
}
