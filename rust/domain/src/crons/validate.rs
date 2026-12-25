//! Validation locale de `crons.yaml` et construction du plan.

use super::expression::{parse_duration, validate_expression};
use super::file::CronsFile;
use super::paths::{
    validate_file_path, validate_path, FORMAT_DOTENV, FORMAT_PROPERTIES, FORMAT_YAML,
};
use super::plan::*;
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

/// Erreur (bloquante) ou avertissement de validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub error: bool,
    pub message: String,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}",
            if self.error { "❌" } else { "⚠️" },
            self.message
        )
    }
}

/// Vérifie qu'un fichier de destination existe dans le dépôt applicatif et n'en sort pas (adaptateur disque).
pub trait DestinationCheck {
    fn check(&self, relative: &str) -> Result<(), String>;
}

#[derive(Default)]
pub struct Options<'a> {
    /// Les fichiers de destination doivent exister ; `None` = non vérifiés.
    pub destinations: Option<&'a dyn DestinationCheck>,
    /// Si renseignée, doit être celle du fichier.
    pub resource: String,
    /// 0 = plafond absolu.
    pub maximum: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Validation {
    pub plan: Option<Plan>,
    pub diagnostics: Vec<Diagnostic>,
}

impl Validation {
    pub fn ok(&self) -> bool {
        !self.diagnostics.iter().any(|d| d.error)
    }
    pub fn errors(&self) -> Vec<&Diagnostic> {
        self.diagnostics.iter().filter(|d| d.error).collect()
    }
}

fn bounded(d: Result<Duration, String>, min: i64, max: i64) -> Result<Duration, String> {
    let d = d?;
    let s = d.as_secs() as i64;
    if s < min || s > max {
        return Err("entre 1 minute et 7 jours attendus".into());
    }
    Ok(d)
}

/// Applique toutes les règles de validation locales à `crons.yaml` et construit le plan (absent si une erreur bloque).
pub fn validate(f: &CronsFile, o: &Options) -> Validation {
    let mut r = Validation::default();
    let mut items: Vec<Diagnostic> = vec![];
    macro_rules! error {
        ($($a:tt)*) => { items.push(Diagnostic { error: true, message: format!($($a)*) }) };
    }
    macro_rules! warn {
        ($($a:tt)*) => { items.push(Diagnostic { error: false, message: format!($($a)*) }) };
    }

    if f.version != 1 {
        error!("version {} non prise en charge (attendu 1)", f.version);
    }
    if !re_alias().is_match(&f.resource) {
        error!(
            "ressource {:?} invalide (alias de ressources.yaml)",
            f.resource
        );
    } else if !o.resource.is_empty() && o.resource != f.resource {
        error!(
            "ressource {:?} : l'action est configurée pour {:?}",
            f.resource, o.resource
        );
    }
    let default_tz = if f.defaults.timezone.is_empty() {
        "UTC".to_string()
    } else {
        f.defaults.timezone.clone()
    };
    if let Err(e) = validate_timezone(&default_tz) {
        error!("defauts.fuseau : {e}");
    }
    let mut default_grace = Duration::from_secs(3600);
    if !f.defaults.grace.is_empty() {
        match bounded(parse_duration(&f.defaults.grace), GRACE_MIN, GRACE_MAX) {
            Ok(d) => default_grace = d,
            Err(e) => error!("defauts.grace : {e}"),
        }
    }

    // destinations
    let ids: Vec<&String> = f.destinations.keys().collect();
    if ids.len() > 5 {
        error!("{} destinations : 5 au plus", ids.len());
    }
    let mut dest_files: BTreeMap<&str, &str> = BTreeMap::new();
    for id in &ids {
        let d = &f.destinations[*id];
        let p = format!("destination {id} : ");
        if !re_destination().is_match(id) {
            error!("{p}identifiant invalide (^[a-z0-9][a-z0-9-]{{0,30}}$)");
        }
        if ![FORMAT_PROPERTIES, FORMAT_DOTENV, FORMAT_YAML].contains(&d.format.as_str()) {
            error!(
                "{p}format {:?} inconnu (properties, dotenv ou yaml)",
                d.format
            );
        }
        if !["", "url", "uuid"].contains(&d.value.as_str()) {
            error!("{p}valeur {:?} inconnue (uuid ou url)", d.value);
        }
        if let Err(e) = validate_file_path(&d.file) {
            error!("{p}fichier {:?} : {e}", d.file);
            continue;
        }
        if let Some(other) = dest_files.get(d.file.as_str()) {
            error!(
                "{p}fichier {:?} déjà utilisé par la destination {other}",
                d.file
            );
        }
        dest_files.insert(&d.file, id);
        if let Some(c) = o.destinations {
            if let Err(e) = c.check(&d.file) {
                error!("{p}fichier {:?} : {e}", d.file);
            }
        }
    }

    // crons
    let keys: Vec<&String> = f.crons.keys().collect();
    let maximum = if o.maximum == 0 || o.maximum > MAX_CRONS {
        MAX_CRONS
    } else {
        o.maximum
    };
    if keys.len() > maximum {
        error!("{} crons : {maximum} au plus", keys.len());
    }
    if keys.is_empty() {
        warn!("aucun cron : la synchronisation supprimera tous les checks de la ressource si purge_complete: true, et sera refusée sinon");
    }
    let mut used: BTreeSet<&str> = BTreeSet::new();
    let mut used_paths: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut plan = Plan {
        version: 1,
        resource: f.resource.clone(),
        purge_complete: f.purge_complete,
        crons: vec![],
        sha256: String::new(),
    };
    for key in &keys {
        let c = &f.crons[*key];
        let p = format!("cron {key} : ");
        if !re_key().is_match(key) {
            error!("{p}clé invalide (^[a-z0-9][a-z0-9-]{{1,40}}$)");
        }
        let mut pc = PlanCron {
            key: (*key).clone(),
            slug: slug(&f.resource, key),
            name: c.name.clone(),
            description: c.description.clone(),
            adopt: c.adopt.to_lowercase(),
            channels: c.channels.clone(),
            tags: c.tags.clone(),
            active: c.active.unwrap_or(true),
            ..Default::default()
        };
        if pc.name.is_empty() {
            error!("{p}nom obligatoire");
        }
        if !c.cron.is_empty() && !c.period.is_empty() {
            error!("{p}cron et periode sont exclusifs");
        } else if !c.cron.is_empty() {
            if let Err(e) = validate_expression(&c.cron) {
                error!("{p}cron : {e}");
            }
            pc.cron = c.cron.clone();
            pc.timezone = if c.timezone.is_empty() {
                default_tz.clone()
            } else {
                c.timezone.clone()
            };
            if let Err(e) = validate_timezone(&pc.timezone) {
                error!("{p}{e}");
            }
        } else if !c.period.is_empty() {
            if !c.timezone.is_empty() {
                error!("{p}fuseau n'a pas de sens avec periode");
            }
            match parse_duration(&c.period) {
                Ok(d) if (PERIOD_MIN..=PERIOD_MAX).contains(&(d.as_secs() as i64)) => {
                    pc.period_secs = d.as_secs() as i64
                }
                Ok(_) => error!("{p}periode : entre 1 minute et 365 jours attendus"),
                Err(e) => error!("{p}periode : {e}"),
            }
        } else {
            error!("{p}cron ou periode obligatoire");
        }
        pc.grace_secs = default_grace.as_secs() as i64;
        if !c.grace.is_empty() {
            match bounded(parse_duration(&c.grace), GRACE_MIN, GRACE_MAX) {
                Ok(d) => pc.grace_secs = d.as_secs() as i64,
                Err(e) => error!("{p}grace : {e}"),
            }
        }
        if !c.adopt.is_empty() && !re_uuid().is_match(&c.adopt) {
            error!("{p}adopter : uuid invalide");
        }
        for (d, path) in &c.paths {
            let Some(dest) = f.destinations.get(d) else {
                error!("{p}chemins : destination {d:?} inconnue");
                continue;
            };
            used.insert(d);
            if let Err(e) = validate_path(&dest.format, path) {
                error!("{p}chemins.{d} : {e}");
            }
            let k = (d.clone(), path.clone());
            if let Some(other) = used_paths.get(&k) {
                error!("{p}chemins.{d} : {path:?} déjà utilisé par le cron {other}");
            }
            used_paths.insert(k, (*key).clone());
        }
        plan.crons.push(pc);
    }
    for id in &ids {
        if !used.contains(id.as_str()) {
            warn!("destination {id} : aucun cron ne l'utilise");
        }
    }
    r.diagnostics.extend(items);
    // contrôles du plan lui-même (nom unique, tags réservés, longueurs…), identiques à ceux de la gateway
    plan.sha256 = plan.compute();
    if r.ok() {
        if let Err(e) = plan.check(maximum) {
            r.diagnostics.push(Diagnostic {
                error: true,
                message: e,
            });
        }
    }
    if r.ok() {
        r.plan = Some(plan);
    }
    r
}

#[cfg(test)]
mod tests;
