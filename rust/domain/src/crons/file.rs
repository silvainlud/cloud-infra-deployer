//! Contenu de `crons.yaml`, décodé en mode strict (clés inconnues refusées, un seul document).

use serde::Deserialize;
use std::collections::BTreeMap;

const MAX_FILE_BYTES: usize = 256 << 10;

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CronsFile {
    #[serde(default)]
    pub version: i64,
    #[serde(rename = "ressource", default)]
    pub resource: String,
    /// Autorise un plan vide (suppression de tous les checks de la ressource) : sans lui, la gateway refuse.
    #[serde(default)]
    pub purge_complete: bool,
    #[serde(rename = "defauts", default)]
    pub defaults: Defaults,
    #[serde(default)]
    pub destinations: BTreeMap<String, Destination>,
    #[serde(default)]
    pub crons: BTreeMap<String, FileCron>,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Defaults {
    /// IANA ; défaut UTC.
    #[serde(rename = "fuseau", default)]
    pub timezone: String,
    /// Défaut 1h.
    #[serde(default)]
    pub grace: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Destination {
    #[serde(rename = "fichier", default)]
    pub file: String,
    #[serde(default)]
    pub format: String,
    /// `uuid` | `url` (défaut).
    #[serde(rename = "valeur", default)]
    pub value: String,
}

#[derive(Debug, Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct FileCron {
    #[serde(rename = "nom", default)]
    pub name: String,
    #[serde(default)]
    pub cron: String,
    #[serde(rename = "periode", default)]
    pub period: String,
    #[serde(rename = "fuseau", default)]
    pub timezone: String,
    #[serde(default)]
    pub grace: String,
    #[serde(default)]
    pub description: String,
    #[serde(rename = "adopter", default)]
    pub adopt: String,
    #[serde(rename = "chemins", default)]
    pub paths: BTreeMap<String, String>,
    #[serde(rename = "canaux", default)]
    pub channels: Vec<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(rename = "actif", default)]
    pub active: Option<bool>,
}

impl CronsFile {
    pub fn parse(text: &str) -> Result<Self, String> {
        if text.len() > MAX_FILE_BYTES {
            return Err(format!(
                "fichier trop volumineux ({} octets, maximum {MAX_FILE_BYTES})",
                text.len()
            ));
        }
        let has_content = text.lines().any(|l| {
            let t = l.trim();
            !t.is_empty() && !t.starts_with('#') && t != "---"
        });
        if !has_content {
            return Err("fichier vide".into());
        }
        serde_yaml::from_str(text).map_err(|e| {
            let m = e.to_string();
            if m.contains("more than one document") {
                "un seul document YAML est attendu".into()
            } else {
                format!("décodage YAML : {m}")
            }
        })
    }
}
