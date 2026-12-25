//! Plan résolu des crons : ce que l'action envoie à la gateway, sans secret. La gateway le revalide entièrement.

use super::expression::validate_expression;
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// Marque d'appartenance des checks gérés (le préfixe de source porte l'alias de la ressource). Surtout pas le tag des
/// sauvegardes : leur synchronisation supprime les checks qui le portent.
pub const TAG_MARK: &str = "cloud-infra-crons";
pub const SOURCE_TAG_PREFIX: &str = "cron-source:";
/// Plafond absolu ; la gateway applique en plus le « maximum » de la ressource.
pub const MAX_CRONS: usize = 200;
pub const GRACE_MIN: i64 = 60;
pub const GRACE_MAX: i64 = 7 * 24 * 3600;
pub const PERIOD_MIN: i64 = 60;
pub const PERIOD_MAX: i64 = 365 * 24 * 3600;

macro_rules! re {
    ($name:ident, $pat:expr) => {
        pub(super) fn $name() -> &'static Regex {
            static R: OnceLock<Regex> = OnceLock::new();
            R.get_or_init(|| Regex::new($pat).unwrap())
        }
    };
}
re!(re_key, r"^[a-z0-9][a-z0-9-]{1,40}$");
re!(re_destination, r"^[a-z0-9][a-z0-9-]{0,30}$");
re!(re_alias, r"^[a-z0-9-]{3,64}$");
re!(
    re_uuid,
    r"^[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}$"
);
re!(re_tag, r"^[A-Za-z0-9_.:-]{1,40}$");
re!(re_channel, r"^[A-Za-z0-9 _.@-]{1,64}$");
re!(re_control, r"[\x00-\x08\x0b-\x1f\x7f]");

fn is_zero(n: &i64) -> bool {
    *n == 0
}

/// Un cron normalisé, sans destination ni secret.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlanCron {
    #[serde(rename = "cle", default)]
    pub key: String,
    #[serde(default)]
    pub slug: String,
    #[serde(rename = "nom", default)]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Cinq champs, lu dans `timezone` ; exclusif de `period_secs`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub cron: String,
    #[serde(rename = "fuseau", default, skip_serializing_if = "String::is_empty")]
    pub timezone: String,
    /// Intervalle attendu entre deux pings.
    #[serde(rename = "periode_s", default, skip_serializing_if = "is_zero")]
    pub period_secs: i64,
    #[serde(rename = "grace_s", default)]
    pub grace_secs: i64,
    /// uuid d'un check existant à reprendre.
    #[serde(rename = "adopter", default, skip_serializing_if = "String::is_empty")]
    pub adopt: String,
    /// Sous-ensemble des canaux du projet ; vide = tous.
    #[serde(rename = "canaux", default, skip_serializing_if = "Vec::is_empty")]
    pub channels: Vec<String>,
    /// Tags utilisateur (jamais ceux de la marque).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    #[serde(rename = "actif", default)]
    pub active: bool,
}

/// Ce que l'action envoie à la gateway.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub version: i64,
    /// Alias de `ressources.yaml`.
    #[serde(rename = "ressource", default)]
    pub resource: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub purge_complete: bool,
    /// Triés par clé.
    #[serde(default)]
    pub crons: Vec<PlanCron>,
    #[serde(default)]
    pub sha256: String,
}

/// Identité du check dans Healthchecks, forcée à `<ressource>-<clé>`.
pub fn slug(resource: &str, key: &str) -> String {
    format!("{resource}-{key}")
}

impl PlanCron {
    /// Tags complets du check, marque d'abord (la gateway les pose, jamais l'appelant).
    pub fn check_tags(&self, resource: &str) -> String {
        let mut user = self.tags.clone();
        user.sort();
        let mut t = vec![
            TAG_MARK.to_string(),
            format!("{SOURCE_TAG_PREFIX}{resource}"),
        ];
        t.extend(user);
        t.join(" ")
    }
}

/// Même échappement que `encoding/json` de Go (`<`, `>`, `&`, U+2028 et U+2029), pour une empreinte identique à celle de l'action.
fn go_json(v: &impl Serialize) -> String {
    serde_json::to_string(v)
        .unwrap_or_default()
        .replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

impl Plan {
    /// Empreinte du plan (JSON canonique, champ sha256 exclu).
    pub fn compute(&self) -> String {
        let mut p = self.clone();
        p.sha256 = String::new();
        Sha256::digest(go_json(&p).as_bytes())
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// Revalide un plan reçu champ par champ ; il ne fait confiance à rien (la gateway l'appelle sur chaque demande).
    pub fn check(&self, maximum: usize) -> Result<(), String> {
        let mut e: Vec<String> = vec![];
        if self.version != 1 {
            e.push(format!(
                "version {} non prise en charge (attendu 1)",
                self.version
            ));
        }
        if !re_alias().is_match(&self.resource) {
            e.push("ressource invalide".into());
        }
        let maximum = if maximum == 0 || maximum > MAX_CRONS {
            MAX_CRONS
        } else {
            maximum
        };
        if self.crons.len() > maximum {
            e.push(format!(
                "{} cron(s) pour un maximum de {maximum}",
                self.crons.len()
            ));
        }
        let (mut names, mut slugs, mut adopted) =
            (BTreeSet::new(), BTreeSet::new(), BTreeSet::new());
        for (i, c) in self.crons.iter().enumerate() {
            let pre = format!("cron {:?} : ", c.key);
            if !re_key().is_match(&c.key) {
                e.push(format!(
                    "cron n° {} : clé invalide (^[a-z0-9][a-z0-9-]{{1,40}}$)",
                    i + 1
                ));
                continue;
            }
            if i > 0 && self.crons[i - 1].key >= c.key {
                e.push(format!("{pre}crons non triés par clé ou clé dupliquée"));
            }
            let want = slug(&self.resource, &c.key);
            if c.slug != want {
                e.push(format!("{pre}slug {:?} : {want:?} attendu", c.slug));
            }
            if !slugs.insert(c.slug.clone()) {
                e.push(format!("{pre}slug dupliqué"));
            }
            e.extend(check_text(&format!("{pre}nom"), &c.name, 1, 100));
            if !names.insert(c.name.clone()) {
                e.push(format!("{pre}nom déjà utilisé par un autre cron"));
            }
            e.extend(check_text(
                &format!("{pre}description"),
                &c.description,
                0,
                500,
            ));
            if !c.cron.is_empty() && c.period_secs != 0 {
                e.push(format!("{pre}cron et période sont exclusifs"));
            } else if !c.cron.is_empty() {
                if let Err(x) = validate_expression(&c.cron) {
                    e.push(format!("{pre}{x}"));
                }
                if let Err(x) = validate_timezone(&c.timezone) {
                    e.push(format!("{pre}{x}"));
                }
            } else if c.period_secs != 0 {
                if !(PERIOD_MIN..=PERIOD_MAX).contains(&c.period_secs) {
                    e.push(format!(
                        "{pre}période hors bornes ({PERIOD_MIN} s à {PERIOD_MAX} s)"
                    ));
                }
                if !c.timezone.is_empty() {
                    e.push(format!("{pre}fuseau sans cron"));
                }
            } else {
                e.push(format!("{pre}cron ou période obligatoire"));
            }
            if !(GRACE_MIN..=GRACE_MAX).contains(&c.grace_secs) {
                e.push(format!(
                    "{pre}grâce hors bornes ({GRACE_MIN} s à {GRACE_MAX} s)"
                ));
            }
            if !c.adopt.is_empty() {
                if !re_uuid().is_match(&c.adopt) {
                    e.push(format!("{pre}adopter : uuid invalide"));
                } else if adopted.contains(&c.adopt.to_lowercase()) {
                    e.push(format!("{pre}adopter : uuid déjà repris par un autre cron"));
                }
                adopted.insert(c.adopt.to_lowercase());
            }
            if c.channels.len() > 10 {
                e.push(format!("{pre}10 canaux au plus"));
            }
            let mut seen = BTreeSet::new();
            for k in &c.channels {
                if !re_channel().is_match(k) || !seen.insert(k.clone()) {
                    e.push(format!("{pre}canal {k:?} invalide ou dupliqué"));
                }
            }
            if c.tags.len() > 5 {
                e.push(format!("{pre}5 tags au plus"));
            }
            for t in &c.tags {
                let lower = t.to_lowercase();
                if !re_tag().is_match(t) {
                    e.push(format!(
                        "{pre}tag {t:?} invalide (^[A-Za-z0-9_.:-]{{1,40}}$)"
                    ));
                } else if lower.starts_with("cloud-infra") || lower.starts_with(SOURCE_TAG_PREFIX) {
                    e.push(format!("{pre}tag {t:?} réservé (« cloud-infra… » et « cron-source: » sont posés par la gateway)"));
                }
            }
        }
        if self.sha256 != self.compute() {
            e.push("sha256 : empreinte du plan incorrecte".into());
        }
        if e.is_empty() {
            return Ok(());
        }
        if e.len() > 10 {
            let more = e.len() - 10;
            e.truncate(10);
            e.push(format!("… et {more} autre(s) erreur(s)"));
        }
        Err(format!("plan invalide : {}", e.join(" ; ")))
    }
}

fn check_text(name: &str, v: &str, min: usize, max: usize) -> Vec<String> {
    let n = v.chars().count();
    if n < min || n > max {
        vec![format!("{name} : {min} à {max} caractères attendus")]
    } else if re_control().is_match(v) || v.contains(['\n', '\r']) {
        vec![format!("{name} : caractères de contrôle interdits")]
    } else if v.contains("://") {
        vec![format!("{name} : pas d'URL (ni de webhook)")]
    } else {
        vec![]
    }
}

/// Nom IANA connu de la base de fuseaux.
pub fn validate_timezone(z: &str) -> Result<(), String> {
    if z.is_empty() || z.len() > 64 || z.contains([' ', '\\']) || z.contains("..") {
        return Err(format!("fuseau {z:?} invalide"));
    }
    z.parse::<chrono_tz::Tz>()
        .map(|_| ())
        .map_err(|_| format!("fuseau {z:?} inconnu (nom IANA attendu, ex. UTC ou Europe/Paris)"))
}
