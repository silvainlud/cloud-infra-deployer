//! Réconciliation des checks : upsert par slug, reprise d'un check existant par UUID, pause, purge bornée aux deux tags de
//! propriété. Le plan reçu est revalidé ; les URL de ping n'existent que dans le rapport rendu à l'appelant authentifié.

use crate::backups::{BackupError, HealthchecksPort, Spec, TAG_MANAGED};
use deployer_domain::crons::{Plan, PlanCron, SOURCE_TAG_PREFIX, TAG_MARK};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const CREATED: &str = "cree";
pub const UPDATED: &str = "mis_a_jour";
pub const ADOPTED: &str = "adopte";
pub const UNCHANGED: &str = "inchange";
pub const PAUSED: &str = "pause";
pub const DELETED: &str = "supprime";
pub const ORPHAN: &str = "orphelin";
pub const FAILED: &str = "echec";
pub const TYPE_CRON: &str = "cron";
pub const TYPE_CHECK: &str = "check";

/// Le sort d'un cron (ou d'un check orphelin). `ping_url` n'est rempli qu'en application réelle.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReportElement {
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(rename = "cle")]
    pub key: String,
    pub slug: String,
    #[serde(rename = "etat")]
    pub state: String,
    #[serde(default, rename = "detail", skip_serializing_if = "String::is_empty")]
    pub detail: String,
    #[serde(default, rename = "url_ping", skip_serializing_if = "String::is_empty")]
    pub ping_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CronsReport {
    pub dry_run: bool,
    #[serde(rename = "ressource")]
    pub resource: String,
    #[serde(rename = "elements")]
    pub elements: Vec<ReportElement>,
    #[serde(
        default,
        rename = "avertissements",
        skip_serializing_if = "Vec::is_empty"
    )]
    pub warnings: Vec<String>,
    #[serde(rename = "echecs")]
    pub failures: u32,
}

impl CronsReport {
    /// Copie sans aucune URL de ping (journaux, résumé).
    pub fn without_urls(&self) -> Self {
        let mut c = self.clone();
        for e in &mut c.elements {
            e.ping_url.clear();
        }
        c
    }

    /// « 2 cree · 1 inchange » (pour les journaux).
    pub fn counts(&self) -> String {
        let mut n: BTreeMap<&str, usize> = BTreeMap::new();
        for e in &self.elements {
            *n.entry(e.state.as_str()).or_default() += 1;
        }
        n.iter()
            .map(|(k, v)| format!("{v} {k}"))
            .collect::<Vec<_>>()
            .join(" · ")
    }
}

pub struct SyncOptions {
    pub dry_run: bool,
    pub delete_orphans: bool,
    /// Sans « / » final ; l'URL de ping d'un check est `<ping_base>/<uuid>`.
    pub ping_base: String,
    /// Plafond de la ressource.
    pub maximum: usize,
    pub op: String,
}

/// Applique le plan au projet Healthchecks. Les gardes de la purge (plan vide, plafond de suppressions) refusent la synchronisation
/// AVANT toute écriture. Le rapport est renseigné même en cas d'erreur.
pub async fn synchronize(
    hc: &dyn HealthchecksPort,
    plan: &Plan,
    o: &SyncOptions,
    report: &mut CronsReport,
) -> Result<(), BackupError> {
    *report = CronsReport {
        dry_run: o.dry_run,
        resource: plan.resource.clone(),
        ..Default::default()
    };
    plan.check(o.maximum).map_err(BackupError::config)?;
    let alias = plan.resource.clone();
    let source = format!("{SOURCE_TAG_PREFIX}{alias}");
    let owned = |c: &crate::backups::Check| c.has_tag(TAG_MARK) && c.has_tag(&source);

    let all = hc.list().await?;
    let mut by_slug = BTreeMap::new();
    let mut by_uuid = BTreeMap::new();
    let mut possessed = vec![];
    for c in &all {
        if !c.slug.is_empty() {
            by_slug.insert(c.slug.clone(), c);
        }
        by_uuid.insert(c.uuid.to_lowercase(), c);
        if owned(c) {
            possessed.push(c);
        }
    }

    // purge : orphelins et gardes, avant toute écriture
    let wanted: std::collections::BTreeSet<&str> =
        plan.crons.iter().map(|c| c.slug.as_str()).collect();
    let mut orphans: Vec<&crate::backups::Check> = possessed
        .iter()
        .copied()
        .filter(|c| !wanted.contains(c.slug.as_str()))
        .collect();
    orphans.sort_by(|a, b| a.slug.cmp(&b.slug));
    if o.delete_orphans && !orphans.is_empty() {
        if plan.crons.is_empty() && !plan.purge_complete {
            return Err(BackupError::config(format!(
                "plan vide alors que {} check(s) existent : refus de tout supprimer (ajoutez purge_complete: true dans crons.yaml si c'est voulu)",
                possessed.len()
            )));
        }
        let empty_allowed = plan.crons.is_empty() && plan.purge_complete;
        if !empty_allowed && orphans.len() * 2 > possessed.len() {
            return Err(BackupError::config(format!(
                "{} suppression(s) sur {} check(s) existant(s) : plus de la moitié, refusé (supprimez-les en plusieurs fois, ou vérifiez crons.yaml)",
                orphans.len(),
                possessed.len()
            )));
        }
    }

    // canaux
    let mut channels = None;
    let resolve = |wanted: &[String],
                   list: &mut Option<Vec<crate::backups::Channel>>,
                   avail: Vec<crate::backups::Channel>|
     -> Result<String, String> {
        let list = list.get_or_insert(avail);
        if wanted.is_empty() {
            return Ok(list
                .iter()
                .map(|c| c.id.clone())
                .collect::<Vec<_>>()
                .join(","));
        }
        let mut ids = vec![];
        for v in wanted {
            let found: Vec<&str> = list
                .iter()
                .filter(|c| c.name == *v || c.id.eq_ignore_ascii_case(v))
                .map(|c| c.id.as_str())
                .collect();
            match found.len() {
                0 => return Err(format!("canal {v:?} introuvable dans le projet Healthchecks du namespace (les intégrations se créent à la main dans Healthchecks)")),
                1 => ids.push(found[0].to_string()),
                n => return Err(format!("canal {v:?} ambigu : {n} intégrations portent ce nom")),
            }
        }
        Ok(ids.join(","))
    };

    let fail = |report: &mut CronsReport, c: &PlanCron, detail: String| {
        tracing::error!(op = %o.op, ressource = %alias, cron = %c.slug, erreur = %detail, "❌ synchronisation des crons");
        report.failures += 1;
        report.elements.push(ReportElement {
            kind: TYPE_CRON.into(),
            key: c.key.clone(),
            slug: c.slug.clone(),
            state: FAILED.into(),
            detail,
            ping_url: String::new(),
        });
    };
    let ping = |uuid: &str| {
        if o.dry_run || o.ping_base.is_empty() {
            String::new()
        } else {
            format!("{}/{uuid}", o.ping_base)
        }
    };

    for c in &plan.crons {
        let mut target = by_slug.get(&c.slug).copied().cloned();
        let mut adoption = false;
        if let Some(t) = &target {
            if !owned(t) {
                fail(report, c, format!("un check de slug {:?} existe sans la marque de cette ressource : jamais écrasé (renommez ou supprimez-le à la main, ou reprenez-le avec adopter)", c.slug));
                continue;
            }
            if !c.adopt.is_empty() && !t.uuid.eq_ignore_ascii_case(&c.adopt) {
                fail(
                    report,
                    c,
                    format!(
                        "adopter : le slug {:?} est déjà pris par un autre check",
                        c.slug
                    ),
                );
                continue;
            }
        } else if !c.adopt.is_empty() {
            match by_uuid.get(&c.adopt.to_lowercase()) {
                None => {
                    fail(report, c, format!("adopter : check {} introuvable dans le projet Healthchecks du namespace", c.adopt));
                    continue;
                }
                Some(a)
                    if a.has_tag(TAG_MARK)
                        || a.has_tag(TAG_MANAGED)
                        || a.tags.contains(SOURCE_TAG_PREFIX) =>
                {
                    fail(report, c, format!("adopter : le check {} appartient déjà à cloud-infra (sauvegardes ou autre ressource)", c.adopt));
                    continue;
                }
                Some(a) => {
                    target = Some((*a).clone());
                    adoption = true;
                }
            }
        }
        let avail = if channels.is_none() {
            match hc.channels().await {
                Ok(v) => v,
                Err(e) => {
                    fail(report, c, e.reduced(&o.op));
                    continue;
                }
            }
        } else {
            vec![]
        };
        let channel_ids = match resolve(&c.channels, &mut channels, avail) {
            Ok(v) => v,
            Err(e) => {
                fail(report, c, e);
                continue;
            }
        };
        let desc = if c.description.is_empty() {
            format!("Cron déclaré dans crons.yaml ({alias})")
        } else {
            c.description.clone()
        };
        let mut spec = Spec {
            name: c.name.clone(),
            slug: c.slug.clone(),
            tags: c.check_tags(&alias),
            desc,
            grace_secs: c.grace_secs as u32,
            channels: channel_ids,
            channels_set: true,
            ..Default::default()
        };
        if !c.cron.is_empty() {
            spec.schedule = c.cron.clone();
            spec.tz = c.timezone.clone();
        } else {
            spec.timeout_secs = c.period_secs as u32;
        }
        let diffs: Vec<&str> = target
            .as_ref()
            .map(|t| spec.differences(t))
            .unwrap_or_default();
        let is_paused = target.as_ref().is_some_and(|t| t.status == "paused");
        let want_pause = !c.active && !is_paused;
        let resume = c.active && is_paused;
        let state = if adoption {
            ADOPTED
        } else if target.is_none() {
            CREATED
        } else if !diffs.is_empty() {
            UPDATED
        } else if want_pause {
            PAUSED
        } else {
            UNCHANGED
        };
        let mut detail = diffs.join(", ");
        if resume {
            detail = format!("{detail} ; en pause : le prochain ping le réactive (Healthchecks ne le permet pas par l'API)");
            detail = detail.trim_start_matches([' ', ';']).to_string();
        }
        if o.dry_run {
            if want_pause && state != PAUSED {
                detail = format!("{detail} ; puis mis en pause")
                    .trim_start_matches([' ', ';'])
                    .to_string();
            }
            report.elements.push(ReportElement {
                kind: TYPE_CRON.into(),
                key: c.key.clone(),
                slug: c.slug.clone(),
                state: state.into(),
                detail: detail.trim().into(),
                ping_url: String::new(),
            });
            continue;
        }
        let mut uuid = target.as_ref().map(|t| t.uuid.clone()).unwrap_or_default();
        let mut res: Result<(), BackupError> = Ok(());
        if adoption {
            match hc.update(&uuid, &spec).await {
                Ok(r) => uuid = r.uuid,
                Err(e) => res = Err(e),
            }
        } else if target.is_none() || !diffs.is_empty() {
            match hc.upsert(&spec).await {
                Ok((r, _)) => uuid = r.uuid,
                Err(e) => res = Err(e),
            }
        }
        if res.is_ok() && want_pause {
            res = hc.pause(&uuid).await;
        }
        if let Err(e) = res {
            fail(report, c, e.reduced(&o.op));
            continue;
        }
        report.elements.push(ReportElement {
            kind: TYPE_CRON.into(),
            key: c.key.clone(),
            slug: c.slug.clone(),
            state: state.into(),
            detail: detail.trim().into(),
            ping_url: ping(&uuid),
        });
    }

    // suppression des orphelins (jamais après un échec, jamais en simulation)
    for ck in orphans {
        let mut e = ReportElement {
            kind: TYPE_CHECK.into(),
            key: ck
                .slug
                .strip_prefix(&format!("{alias}-"))
                .unwrap_or(&ck.slug)
                .into(),
            slug: ck.slug.clone(),
            state: ORPHAN.into(),
            ..Default::default()
        };
        if !o.delete_orphans {
            e.detail = "absent de crons.yaml, conservé (supprimer_orphelins: false)".into();
        } else if o.dry_run {
            e.detail = "absent de crons.yaml : serait supprimé".into();
        } else if report.failures > 0 {
            e.detail =
                "absent de crons.yaml : suppression reportée (des crons sont en échec)".into();
        } else if let Err(err) = hc.delete(&ck.uuid).await {
            tracing::error!(op = %o.op, ressource = %alias, cron = %ck.slug, erreur = %err, "❌ suppression d'un check de cron");
            e.state = FAILED.into();
            e.detail = err.reduced(&o.op);
            report.failures += 1;
        } else {
            e.state = DELETED.into();
            e.detail = "absent de crons.yaml".into();
        }
        report.elements.push(e);
    }
    if report.failures > 0 {
        return Err(BackupError::config(format!(
            "{} élément(s) en échec",
            report.failures
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
