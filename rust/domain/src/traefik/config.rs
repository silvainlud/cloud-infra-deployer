//! `traefik.yaml` : cibles, claims épinglés, limites, compose du service éphémère.

use super::batch::{Batch, MAX_FILES, MAX_FILE_BYTES, MAX_TOTAL_BYTES};
use super::proxy::ProxyConfig;
use crate::deploy::{Claims, Denied};
use base64::Engine;
use serde::Deserialize;
use std::collections::BTreeMap;

/// Constantes figées dans le code : jamais fournies par un appelant ni par le fichier de configuration.
pub const HOST_DYNAMIC_DIR: &str = "/data/coolify/proxy/dynamic";
pub const HOST_HISTORY_DIR: &str = "/data/coolify/proxy/dynamic-historique";
pub const COMPOSE_SERVICE: &str = "traefik-writer";
pub const SERVICE_PREFIX: &str = "traefik-sync-";

fn re_target() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[a-z0-9-]{2,32}$").unwrap())
}
fn re_uuid() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| regex::Regex::new(r"^[A-Za-z0-9]{8,64}$").unwrap())
}
fn re_image() -> &'static regex::Regex {
    static R: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
    R.get_or_init(|| {
        regex::Regex::new(r"^ghcr\.io/[a-z0-9._-]+/[a-z0-9._/-]+:v?[0-9][A-Za-z0-9._-]*$").unwrap()
    })
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// uuid du serveur Coolify.
    #[serde(rename = "serveur")]
    pub server: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Limits {
    #[serde(rename = "fichiers", default)]
    pub files: usize,
    #[serde(rename = "octets_par_fichier", default)]
    pub bytes_per_file: usize,
    #[serde(rename = "octets_total", default)]
    pub bytes_total: usize,
    #[serde(rename = "delai", default)]
    pub timeout_secs: u64,
}

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TraefikConfig {
    #[serde(default)]
    pub version: u32,
    #[serde(rename = "projet_coolify", default)]
    pub project: String,
    #[serde(rename = "environnement", default)]
    pub environment: String,
    /// Image traefik-writer, tag exact.
    #[serde(default)]
    pub image: String,
    #[serde(rename = "cibles", default)]
    pub targets: BTreeMap<String, Target>,
    #[serde(rename = "depots", default)]
    pub repositories: Vec<String>,
    #[serde(default)]
    pub refs: Vec<String>,
    #[serde(rename = "environnements", default)]
    pub environments: Vec<String>,
    #[serde(default)]
    pub workflows: Vec<String>,
    #[serde(rename = "historique", default)]
    pub history: usize,
    #[serde(rename = "limites", default)]
    pub limits: Limits,
    /// Volet compose du proxy ; absent = désactivé.
    #[serde(default)]
    pub proxy: Option<ProxyConfig>,
}

impl TraefikConfig {
    /// Lit et valide le fichier (clés inconnues refusées).
    pub fn parse(text: &str) -> Result<Self, String> {
        let mut c: TraefikConfig =
            serde_yaml::from_str(text).map_err(|e| format!("traefik.yaml : {e}"))?;
        if c.history == 0 {
            c.history = 10;
        }
        if c.limits.files == 0 {
            c.limits.files = MAX_FILES;
        }
        if c.limits.bytes_per_file == 0 {
            c.limits.bytes_per_file = MAX_FILE_BYTES;
        }
        if c.limits.bytes_total == 0 {
            c.limits.bytes_total = MAX_TOTAL_BYTES;
        }
        if c.limits.timeout_secs == 0 {
            c.limits.timeout_secs = 120;
        }
        c.validate()?;
        Ok(c)
    }

    fn validate(&mut self) -> Result<(), String> {
        let mut e: Vec<String> = vec![];
        if self.version != 1 {
            e.push("version : 1 attendue".into());
        }
        if !re_uuid().is_match(&self.project) {
            e.push("projet_coolify : uuid invalide".into());
        }
        if self.environment.is_empty() || self.environment.contains([' ', '/', '\\']) {
            e.push("environnement invalide".into());
        }
        if !re_image().is_match(&self.image) || self.image.ends_with(":latest") {
            e.push(
                "image : ghcr.io/<proprietaire>/<nom>:<tag exact> attendu (pas de latest)".into(),
            );
        }
        if self.targets.is_empty() {
            e.push("au moins une cible".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        for (name, t) in &self.targets {
            if !re_target().is_match(name) {
                e.push(format!("cible {name:?} : nom invalide"));
            }
            if !re_uuid().is_match(&t.server) {
                e.push(format!("cible {name:?} : uuid de serveur invalide"));
            }
            if !seen.insert(t.server.clone()) {
                e.push(format!(
                    "cible {name:?} : serveur déjà utilisé par une autre cible"
                ));
            }
        }
        if self.repositories.is_empty()
            || self.refs.is_empty()
            || self.environments.is_empty()
            || self.workflows.is_empty()
        {
            e.push("depots, refs, environnements et workflows sont obligatoires".into());
        }
        for d in &self.repositories {
            if d.contains('*') || d.matches('/').count() != 1 {
                e.push(format!(
                    "dépôt {d:?} : nom exact proprietaire/depot attendu"
                ));
            }
        }
        for r in &self.refs {
            if r.contains('*') {
                e.push(format!("ref {r:?} : joker refusé pour la synchronisation"));
            }
        }
        if !(1..=50).contains(&self.history) {
            e.push("historique : 1 à 50".into());
        }
        let l = &self.limits;
        if !(1..=MAX_FILES).contains(&l.files)
            || !(1..=MAX_FILE_BYTES).contains(&l.bytes_per_file)
            || !(1..=MAX_TOTAL_BYTES).contains(&l.bytes_total)
        {
            e.push("limites : au-delà des plafonds du writer".into());
        }
        if !(10..=600).contains(&l.timeout_secs) {
            e.push("limites.delai : 10 à 600 secondes".into());
        }
        let targets = self.targets.keys().cloned().collect::<Vec<_>>();
        if let Some(p) = self.proxy.as_mut() {
            if let Err(m) = p.validate(&targets) {
                e.push(m);
            }
        }
        if e.is_empty() {
            Ok(())
        } else {
            Err(format!("traefik.yaml invalide : {}", e.join(" ; ")))
        }
    }

    fn check(
        &self,
        cl: &Claims,
        environments: &[String],
        workflows: &[String],
        scope: &str,
    ) -> Result<(), Denied> {
        let has = |l: &[String], v: &str| l.iter().any(|x| x == v);
        if !has(&self.repositories, &cl.repository) {
            return Err(Denied(format!("dépôt non autorisé : {}", cl.repository)));
        }
        if !has(&self.refs, &cl.git_ref) {
            return Err(Denied(format!("ref non autorisée : {}", cl.git_ref)));
        }
        if !has(environments, &cl.environment) {
            return Err(Denied(format!(
                "environnement non autorisé{scope} : {}",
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
        if workflows.iter().any(|w| w.to_lowercase() == suffix) {
            Ok(())
        } else {
            Err(Denied(format!(
                "workflow non autorisé{scope} : {}",
                cl.job_workflow_ref
            )))
        }
    }

    /// Claims épinglés (dépôt, ref, environnement, workflow exact). La raison n'est que pour le journal d'audit.
    pub fn authorize(&self, cl: &Claims) -> Result<(), Denied> {
        self.check(cl, &self.environments, &self.workflows, "")
    }

    /// Mêmes dépôt et ref, mais workflow et environnement propres au volet proxy.
    pub fn authorize_proxy(&self, cl: &Claims) -> Result<(), Denied> {
        let Some(p) = &self.proxy else {
            return Err(Denied("volet proxy désactivé".into()));
        };
        self.check(cl, &p.environments, &p.workflows, " pour le proxy")
    }

    /// Compose du service éphémère. Seule `FICHIERS_B64` dépend de l'appelant, et c'est une chaîne base64 : rien n'est interpolé dans
    /// une commande, un chemin ou une option.
    pub fn compose(
        &self,
        command: &str,
        args: &[String],
        batch: Option<&Batch>,
    ) -> Result<String, String> {
        let mut env = serde_json::Map::new();
        env.insert("CIBLE".into(), "/cible".into());
        env.insert("HISTORIQUE".into(), "/historique".into());
        env.insert("HISTORIQUE_MAX".into(), self.history.to_string().into());
        if let Some(b) = batch {
            let json = serde_json::to_vec(b).map_err(|e| e.to_string())?;
            env.insert(
                "FICHIERS_B64".into(),
                base64::engine::general_purpose::STANDARD
                    .encode(json)
                    .into(),
            );
        }
        let mut cmd = vec![command.to_string()];
        cmd.extend(args.iter().cloned());
        let doc = serde_json::json!({
            "services": {
                COMPOSE_SERVICE: {
                    "image": self.image,
                    "command": cmd,
                    "restart": "no",
                    "user": "0:0",
                    "read_only": true,
                    "cap_drop": ["ALL"],
                    // Root sans capacités ne peut pas ouvrir ni modifier un dossier d'un autre propriétaire : DAC_OVERRIDE et FOWNER,
                    // sans CHOWN. Réseau coupé, système de fichiers en lecture seule, seuls les deux dossiers sont montés.
                    "cap_add": ["DAC_OVERRIDE", "FOWNER"],
                    "security_opt": ["no-new-privileges:true"],
                    "network_mode": "none",
                    "environment": env,
                    "volumes": [format!("{HOST_DYNAMIC_DIR}:/cible"), format!("{HOST_HISTORY_DIR}:/historique")],
                }
            }
        });
        serde_yaml::to_string(&doc).map_err(|e| e.to_string())
    }
}

#[cfg(test)]
pub(crate) const TEST_CONFIG: &str = "version: 1
projet_coolify: abcdefgh12
environnement: production
image: ghcr.io/silvainlud/traefik-writer:v1.2.3
cibles:
  data2: { serveur: srvdata2uuid }
  project: { serveur: srvprojectuuid }
depots: [silvainlud/cloud-infra]
refs: [refs/heads/main]
environnements: [traefik-sync]
workflows: [.github/workflows/traefik.yml@refs/heads/main]
proxy:
  workflows: [.github/workflows/proxy.yml@refs/heads/main]
  environnements: [traefik-proxy]
  ordre: [project, data2]
  cibles:
    project: { ports: [\"8080:8080\"] }
    data2: {}
";

#[cfg(test)]
mod tests {
    use super::*;

    fn claims(wf: &str, env: &str) -> Claims {
        Claims {
            repository: "silvainlud/cloud-infra".into(),
            git_ref: "refs/heads/main".into(),
            environment: env.into(),
            job_workflow_ref: format!("silvainlud/cloud-infra/{wf}"),
            ..Default::default()
        }
    }

    fn replaced(from: &str, to: &str) -> Result<TraefikConfig, String> {
        TraefikConfig::parse(&TEST_CONFIG.replacen(from, to, 1))
    }

    #[test]
    fn defaults_are_applied() {
        let c = TraefikConfig::parse(TEST_CONFIG).unwrap();
        assert_eq!(
            (c.history, c.limits.files, c.limits.timeout_secs),
            (10, MAX_FILES, 120)
        );
        let p = c.proxy.unwrap();
        assert_eq!((p.timeout_secs, p.stability_secs), (120, 15));
    }

    #[test]
    fn invalid_files_are_refused_with_the_reason() {
        for (from, to, expected) in [
            ("version: 1", "version: 2", "version"),
            (
                "projet_coolify: abcdefgh12",
                "projet_coolify: x",
                "projet_coolify",
            ),
            (":v1.2.3", ":latest", "pas de latest"),
            ("srvprojectuuid", "srvdata2uuid", "serveur déjà utilisé"),
            ("silvainlud/cloud-infra]", "silvain*/cloud-infra]", "dépôt"),
            ("refs: [refs/heads/main]", "refs: [refs/heads/*]", "joker"),
            (
                "environnement: production",
                "environnement: a b",
                "environnement invalide",
            ),
            ("cibles:\n", "inconnu: 1\ncibles:\n", "unknown field"),
            (
                "ordre: [project, data2]",
                "ordre: [project]",
                "absente de l'ordre",
            ),
        ] {
            let e = replaced(from, to).unwrap_err();
            assert!(e.contains(expected), "{expected:?} attendu dans {e}");
        }
    }

    #[test]
    fn authorization_pins_repository_ref_environment_and_workflow() {
        let c = TraefikConfig::parse(TEST_CONFIG).unwrap();
        let ok = claims(
            ".github/workflows/traefik.yml@refs/heads/main",
            "traefik-sync",
        );
        assert!(c.authorize(&ok).is_ok());
        assert!(c
            .authorize(&claims(
                ".github/workflows/autre.yml@refs/heads/main",
                "traefik-sync"
            ))
            .unwrap_err()
            .0
            .contains("workflow"));
        assert!(c
            .authorize(&claims(
                ".github/workflows/traefik.yml@refs/heads/main",
                "prod"
            ))
            .unwrap_err()
            .0
            .contains("environnement"));
        let mut other = ok.clone();
        other.repository = "evil/repo".into();
        assert!(c.authorize(&other).is_err());
        let mut foreign = ok.clone();
        foreign.job_workflow_ref = "evil/repo/.github/workflows/traefik.yml@refs/heads/main".into();
        assert!(c.authorize(&foreign).unwrap_err().0.contains("autre dépôt"));
        // le volet proxy a ses propres workflow et environnement
        assert!(c.authorize_proxy(&ok).is_err());
        assert!(c
            .authorize_proxy(&claims(
                ".github/workflows/proxy.yml@refs/heads/main",
                "traefik-proxy"
            ))
            .is_ok());
    }

    #[test]
    fn the_compose_is_locked_down_and_carries_only_base64() {
        let c = TraefikConfig::parse(TEST_CONFIG).unwrap();
        let b = Batch::new("abc", &[("a.yml", "http: {}\n")]);
        let y = c.compose("appliquer", &[], Some(&b)).unwrap();
        let v: serde_yaml::Value = serde_yaml::from_str(&y).unwrap();
        let s = &v["services"][COMPOSE_SERVICE];
        assert_eq!(s["network_mode"].as_str(), Some("none"));
        assert_eq!(s["read_only"].as_bool(), Some(true));
        assert_eq!(s["cap_drop"][0].as_str(), Some("ALL"));
        assert_eq!(s["command"][0].as_str(), Some("appliquer"));
        assert_eq!(
            s["volumes"][0].as_str(),
            Some("/data/coolify/proxy/dynamic:/cible")
        );
        let b64 = s["environment"]["FICHIERS_B64"].as_str().unwrap();
        let raw = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        assert_eq!(serde_json::from_slice::<Batch>(&raw).unwrap(), b);
        assert_eq!(s["environment"]["HISTORIQUE_MAX"].as_str(), Some("10"));
        let restore = c
            .compose("restaurer", &["20260101T000000Z-abc".into()], None)
            .unwrap();
        assert!(!restore.contains("FICHIERS_B64") && restore.contains("20260101T000000Z-abc"));
    }
}
