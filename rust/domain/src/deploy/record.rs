//! État d'un déploiement : enregistrement persistant, critère de fin, verrou par ressource.

use super::resources::Resource;
use crate::finding::{Finding, Severity};
use crate::run::{
    Level, Report, Run, RunStatus, StepElement, StepReport, StepStatus, TraceEvent, Trigger,
};
use chrono::{DateTime, Duration, Utc};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

/// Santé Coolify qui vaut succès immédiat.
pub const HEALTHY: &str = "running:healthy";
/// Marge ajoutée aux délais de la ressource avant qu'un enregistrement bloqué ne libère le verrou.
const LOCK_MARGIN_S: i64 = 60;
/// Durée de conservation de l'état.
const RETENTION_H: i64 = 24;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeployStatus {
    #[serde(rename = "en_attente")]
    Pending,
    #[serde(rename = "en_cours")]
    Running,
    #[serde(rename = "termine")]
    Done,
    #[serde(rename = "echec")]
    Failed,
    #[serde(rename = "annule")]
    Cancelled,
    #[serde(rename = "delai_depasse")]
    TimedOut,
    #[serde(rename = "restaure")]
    Restored,
}

impl DeployStatus {
    pub fn is_final(self) -> bool {
        !matches!(self, Self::Pending | Self::Running)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    pub id: String,
    #[serde(rename = "alias")]
    pub alias: String,
    #[serde(rename = "depot")]
    pub repository: String,
    #[serde(rename = "ref")]
    pub git_ref: String,
    #[serde(rename = "env")]
    pub environment: String,
    #[serde(rename = "acteur")]
    pub actor: String,
    #[serde(rename = "valeur")]
    pub value: String,
    #[serde(
        rename = "ancienne_valeur",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub previous_value: String,
    #[serde(
        rename = "ancienne_connue",
        default,
        skip_serializing_if = "std::ops::Not::not"
    )]
    pub previous_known: bool,
    #[serde(rename = "cle_hash", default, skip_serializing_if = "String::is_empty")]
    pub key_hash: String,
    #[serde(
        rename = "corps_hash",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub body_hash: String,
    /// Réponse JSON du premier appel, rejouée telle quelle pour une même clé d'idempotence.
    #[serde(rename = "reponse", default, skip_serializing_if = "String::is_empty")]
    pub response: String,
    #[serde(
        rename = "deploy_uuid",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub deploy_uuid: String,
    #[serde(rename = "statut")]
    pub status: DeployStatus,
    #[serde(rename = "sante", default, skip_serializing_if = "String::is_empty")]
    pub health: String,
    /// Statut brut du déploiement Coolify.
    #[serde(
        rename = "etat_coolify",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub coolify_state: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub commit: String,
    #[serde(rename = "erreur", default, skip_serializing_if = "String::is_empty")]
    pub error: String,
    #[serde(rename = "debut")]
    pub started_at: DateTime<Utc>,
    /// Première observation de « finished » côté Coolify.
    #[serde(
        rename = "fin_coolify",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub coolify_finished_at: Option<DateTime<Utc>>,
    #[serde(rename = "fin", default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<DateTime<Utc>>,
    #[serde(
        rename = "rollback_de",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub rollback_of: String,
    #[serde(
        rename = "rollback_id",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub rollback_id: String,
    /// Traces visibles dans l'historique de l'interface.
    #[serde(default)]
    pub events: Vec<TraceEvent>,
}

impl Record {
    pub fn is_final(&self) -> bool {
        self.status.is_final()
    }

    pub fn finish(&mut self, status: DeployStatus, error: &str, now: DateTime<Utc>) {
        self.status = status;
        self.finished_at = Some(now);
        if !error.is_empty() {
            self.error = error.to_string();
        }
    }

    pub fn trace(
        &mut self,
        now: DateTime<Utc>,
        level: Level,
        step: &str,
        message: impl Into<String>,
    ) {
        self.events.push(TraceEvent {
            at: now,
            level,
            step: step.into(),
            message: message.into(),
        });
    }
}

/// Ensemble des déploiements conservés 24 h, indexés par identifiant et par clé d'idempotence.
#[derive(Debug, Default, Clone, Serialize, Deserialize)]
pub struct DeployState {
    records: BTreeMap<String, Record>,
    #[serde(skip)]
    by_key: HashMap<String, String>,
}

impl DeployState {
    /// Relit un état sérialisé ; les enregistrements de plus de 24 h sont écartés.
    pub fn from_json(text: &str, now: DateTime<Utc>) -> Result<Self, String> {
        let mut s: DeployState = serde_json::from_str(text).map_err(|e| e.to_string())?;
        s.by_key = s
            .records
            .values()
            .filter(|r| !r.key_hash.is_empty())
            .map(|r| (r.key_hash.clone(), r.id.clone()))
            .collect();
        s.purge(now);
        Ok(s)
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }

    pub fn add(&mut self, r: Record) {
        if !r.key_hash.is_empty() {
            self.by_key.insert(r.key_hash.clone(), r.id.clone());
        }
        self.records.insert(r.id.clone(), r);
    }

    pub fn get(&self, id: &str) -> Option<&Record> {
        self.records.get(id)
    }

    pub fn get_mut(&mut self, id: &str) -> Option<&mut Record> {
        self.records.get_mut(id)
    }

    pub fn by_key(&self, key_hash: &str) -> Option<&Record> {
        self.by_key
            .get(key_hash)
            .and_then(|id| self.records.get(id))
    }

    /// Libère la clé d'idempotence d'un enregistrement (un nouvel essai doit relancer l'opération).
    pub fn release_key(&mut self, id: &str) {
        if let Some(r) = self.records.get_mut(id) {
            self.by_key.remove(&r.key_hash);
            r.key_hash.clear();
        }
    }

    pub fn purge(&mut self, now: DateTime<Utc>) {
        let keep = Duration::hours(RETENTION_H);
        let expired: Vec<String> = self
            .records
            .values()
            .filter(|r| now - r.started_at > keep)
            .map(|r| r.id.clone())
            .collect();
        for id in expired {
            if let Some(r) = self.records.remove(&id) {
                self.by_key.remove(&r.key_hash);
            }
        }
    }

    /// Déploiement non terminé de la ressource (verrou). Un enregistrement qui dépasse ses délais ne bloque plus :
    /// un plantage ne verrouille jamais la ressource.
    pub fn active(&self, alias: &str, now: DateTime<Utc>, res: &Resource) -> Option<&Record> {
        let max =
            Duration::seconds((res.deploy_delay_s + res.health_delay_s) as i64 + LOCK_MARGIN_S);
        self.records
            .values()
            .find(|r| r.alias == alias && !r.is_final() && now - r.started_at < max)
    }
}

impl Record {
    /// Vue « run » du déploiement pour l'historique de l'interface (pipeline `deploiement`, déclencheur `github`).
    pub fn to_run(&self) -> Run {
        let status = match self.status {
            DeployStatus::Pending | DeployStatus::Running => RunStatus::Running,
            DeployStatus::Done => RunStatus::Succeeded,
            _ => RunStatus::Failed,
        };
        let launched = !self.deploy_uuid.is_empty();
        let el =
            |kind: &str, key: &str, action: &str, status: StepStatus, detail: String| StepElement {
                kind: kind.into(),
                key: key.into(),
                namespace: String::new(),
                action: action.into(),
                status,
                detail,
            };
        let ms = |a: DateTime<Utc>, b: Option<DateTime<Utc>>| {
            b.map(|b| (b - a).num_milliseconds().max(0)).unwrap_or(0)
        };
        let mut steps = vec![];
        // 1. La demande acceptée par le proxy (jamais la valeur de la clé d'idempotence ni un jeton).
        steps.push(StepReport {
            name: "Déclenchement".into(),
            status: if launched || !self.is_final() {
                StepStatus::Ok
            } else {
                StepStatus::Failed
            },
            duration_ms: 0,
            detail: if launched {
                format!("variable écrite, déploiement Coolify {}", self.deploy_uuid)
            } else if self.is_final() {
                "lancement non abouti".into()
            } else {
                "lancement en cours".into()
            },
            started_at: Some(self.started_at),
            items: 4,
            elements: vec![
                el(
                    "ressource",
                    &self.alias,
                    "acceptée",
                    StepStatus::Ok,
                    format!("environnement {}", self.environment),
                ),
                el(
                    "dépôt",
                    &self.repository,
                    "autorisé",
                    StepStatus::Ok,
                    format!("ref {}", self.git_ref),
                ),
                el(
                    "valeur",
                    &self.value,
                    if self.previous_known {
                        "ancienne valeur lue"
                    } else {
                        "ancienne valeur inconnue"
                    },
                    StepStatus::Ok,
                    if self.previous_known {
                        format!("rollback possible vers {}", self.previous_value)
                    } else {
                        "pas de rollback automatique".into()
                    },
                ),
                el(
                    "variable",
                    &self.alias,
                    if launched { "écrite" } else { "non écrite" },
                    if launched || !self.is_final() {
                        StepStatus::Ok
                    } else {
                        StepStatus::Failed
                    },
                    if launched {
                        String::new()
                    } else {
                        self.error.clone()
                    },
                ),
            ],
        });
        // 2. Le déploiement côté Coolify, puis la santé observée.
        let coolify_status = match self.status {
            DeployStatus::Done | DeployStatus::Pending | DeployStatus::Running => StepStatus::Ok,
            DeployStatus::Restored => StepStatus::Warning,
            _ => StepStatus::Failed,
        };
        steps.push(StepReport {
            name: "Déploiement Coolify".into(),
            status: coolify_status,
            duration_ms: ms(
                self.started_at,
                self.coolify_finished_at.or(self.finished_at),
            ),
            detail: format!(
                "état Coolify « {} », santé « {} »",
                self.coolify_state, self.health
            ),
            started_at: Some(self.started_at),
            items: 1,
            elements: vec![el(
                "déploiement",
                &self.deploy_uuid,
                &self.coolify_state,
                coolify_status,
                if self.error.is_empty() {
                    String::new()
                } else {
                    self.error.clone()
                },
            )],
        });
        if self.coolify_finished_at.is_some() || !self.health.is_empty() {
            let ok = self.health == HEALTHY || self.status == DeployStatus::Done;
            steps.push(StepReport {
                name: "Vérification de la santé".into(),
                status: if ok {
                    StepStatus::Ok
                } else if self.is_final() {
                    StepStatus::Failed
                } else {
                    StepStatus::Warning
                },
                duration_ms: ms(
                    self.coolify_finished_at.unwrap_or(self.started_at),
                    self.finished_at,
                ),
                detail: format!(
                    "santé « {} » (attendue : « {HEALTHY} » ou période de grâce)",
                    self.health
                ),
                started_at: self.coolify_finished_at,
                items: 1,
                elements: vec![el(
                    "santé",
                    &self.alias,
                    &self.health,
                    if ok {
                        StepStatus::Ok
                    } else {
                        StepStatus::Warning
                    },
                    String::new(),
                )],
            });
        }
        if !self.rollback_of.is_empty() || !self.rollback_id.is_empty() {
            steps.push(StepReport {
                name: "Rollback".into(),
                status: if self.status == DeployStatus::Restored {
                    StepStatus::Warning
                } else {
                    StepStatus::Ok
                },
                duration_ms: 0,
                detail: if self.rollback_of.is_empty() {
                    format!("rollback lancé : {}", self.rollback_id)
                } else {
                    format!("rollback du déploiement {}", self.rollback_of)
                },
                started_at: None,
                items: 1,
                elements: vec![el(
                    "déploiement",
                    if self.rollback_of.is_empty() {
                        &self.rollback_id
                    } else {
                        &self.rollback_of
                    },
                    "rollback",
                    StepStatus::Warning,
                    String::new(),
                )],
            });
        }
        let (summary, finding) = match self.status {
            DeployStatus::Pending | DeployStatus::Running => {
                (format!("{} : en cours", self.alias), None)
            }
            DeployStatus::Done => (
                format!("{} : déploiement réussi ({})", self.alias, self.value),
                None,
            ),
            DeployStatus::Restored => (
                format!("{} : restauré par un rollback", self.alias),
                Some(Finding::new(
                    "deploiement-restaure",
                    Severity::Warning,
                    &self.alias,
                    "la version déployée a été remplacée par un rollback",
                )),
            ),
            other => {
                let code = match other {
                    DeployStatus::TimedOut => "deploiement-delai-depasse",
                    DeployStatus::Cancelled => "deploiement-annule",
                    _ => "deploiement-echec",
                };
                let msg = if self.error.is_empty() {
                    "échec du déploiement".to_string()
                } else {
                    self.error.clone()
                };
                (
                    format!("{} : échec", self.alias),
                    Some(Finding::new(code, Severity::Error, &self.alias, msg)),
                )
            }
        };
        Run {
            id: self.id.clone(),
            pipeline: "deploiement".into(),
            trigger: Trigger {
                kind: "github".into(),
                actor: self.actor.clone(),
            },
            status,
            started_at: self.started_at,
            finished_at: self.finished_at,
            events: self.events.clone(),
            report: Some(Report {
                summary,
                steps,
                findings: finding.into_iter().collect(),
                result: serde_json::Value::Null,
            }),
            params: serde_json::Value::Null,
        }
    }
}

/// Ce que Coolify dit d'un déploiement.
pub struct Observation<'a> {
    /// `queued`, `in_progress`, `finished`, `failed`, `cancelled-by-user`…
    pub status: &'a str,
    pub commit: &'a str,
    /// État de l'application (ex. `running:healthy`) ; requis seulement quand `status` vaut `finished`.
    pub health: Option<&'a str>,
}

/// Échec terminal : le détail complet va aux journaux, l'enregistrement ne garde qu'un code et un message court.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Termination {
    pub code: &'static str,
    pub detail: String,
    pub delay_s: u64,
}

/// Critère de succès une fois le déploiement Coolify « finished » :
/// - `running:healthy` : succès immédiat ;
/// - `running:starting` / `running:unknown` : succès après la période de grâce (le healthcheck de l'action confirme ensuite) ;
/// - sinon on attend jusqu'à `delai_sante` après la fin du déploiement, puis `delai_depasse`.
pub fn evaluate_health(r: &mut Record, res: &Resource, now: DateTime<Utc>, grace: Duration) {
    let since = r
        .coolify_finished_at
        .map(|t| now - t)
        .unwrap_or_else(Duration::zero);
    let settled = r.health == HEALTHY
        || ((r.health == "running:starting" || r.health == "running:unknown") && since >= grace);
    if settled {
        r.finish(DeployStatus::Done, "", now);
    } else if since > Duration::seconds(res.health_delay_s as i64) {
        let msg = format!(
            "délai de santé dépassé ({} s après la fin du déploiement) : dernier état Coolify « {} »",
            res.health_delay_s, r.health
        );
        r.finish(DeployStatus::TimedOut, &msg, now);
    } else {
        r.status = DeployStatus::Running;
    }
}

fn abridge(r: &mut Record, code: &'static str, short: &str, delay_s: u64) -> Termination {
    let detail = std::mem::take(&mut r.error);
    r.error = format!(
        "{short} [{code}] : voir les logs de la gateway (opération {})",
        r.id
    );
    Termination {
        code,
        detail,
        delay_s,
    }
}

/// Fait avancer l'enregistrement d'après l'observation de Coolify. Renvoie la terminaison si l'échec est définitif.
pub fn apply_coolify_state(
    r: &mut Record,
    obs: &Observation<'_>,
    res: &Resource,
    now: DateTime<Utc>,
    grace: Duration,
) -> Option<Termination> {
    if r.is_final() {
        return None;
    }
    r.commit = obs.commit.to_string();
    r.coolify_state = obs.status.to_string();
    let mut term = None;
    match obs.status {
        "queued" => r.status = DeployStatus::Pending,
        "in_progress" => r.status = DeployStatus::Running,
        "failed" => {
            r.finish(
                DeployStatus::Failed,
                "le déploiement Coolify a échoué (état « failed »)",
                now,
            );
            term = Some(abridge(
                r,
                "echec_deploiement",
                "le déploiement Coolify a échoué",
                0,
            ));
        }
        "cancelled-by-user" | "cancelled" => {
            r.finish(
                DeployStatus::Cancelled,
                "déploiement annulé dans Coolify",
                now,
            );
            term = Some(abridge(r, "annule", "déploiement annulé", 0));
        }
        "finished" => {
            r.health = obs.health.unwrap_or("").to_string();
            r.coolify_finished_at.get_or_insert(now);
            evaluate_health(r, res, now, grace);
            if r.status == DeployStatus::TimedOut {
                term = Some(abridge(
                    r,
                    "delai_depasse",
                    "délai de santé dépassé",
                    res.health_delay_s,
                ));
            }
        }
        _ => r.status = DeployStatus::Running,
    }
    if !r.is_final() && now - r.started_at > Duration::seconds(res.deploy_delay_s as i64) {
        let msg = format!(
            "délai de déploiement dépassé ({} s) : déploiement Coolify « {} », santé « {} »",
            res.deploy_delay_s, r.coolify_state, r.health
        );
        r.finish(DeployStatus::TimedOut, &msg, now);
        term = Some(abridge(
            r,
            "delai_depasse",
            "délai de déploiement dépassé",
            res.deploy_delay_s,
        ));
    }
    term
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::ResourcesConfig;

    fn res() -> Resource {
        ResourcesConfig::parse(
            r#"
version: 1
serveurs: { project: { coolify: PROJECT } }
ressources:
  api-prod:
    serveur: project
    uuid: aaaaaaaaaaaa
    depots: [o/r]
    environnements: [production]
    variable: { nom: TAG, valeur: '^[0-9.]+$', rollback: true }
    delai_deploiement: 100
    delai_sante: 50
"#,
        )
        .unwrap()
        .resources
        .remove("api-prod")
        .unwrap()
    }

    fn rec(t0: DateTime<Utc>) -> Record {
        Record {
            id: "dep_1".into(),
            alias: "api-prod".into(),
            repository: "o/r".into(),
            git_ref: "refs/heads/main".into(),
            environment: "production".into(),
            actor: "moi".into(),
            value: "1.0".into(),
            previous_value: String::new(),
            previous_known: false,
            key_hash: "k".into(),
            body_hash: String::new(),
            response: String::new(),
            deploy_uuid: "d".into(),
            status: DeployStatus::Pending,
            health: String::new(),
            coolify_state: String::new(),
            commit: String::new(),
            error: String::new(),
            started_at: t0,
            coolify_finished_at: None,
            finished_at: None,
            rollback_of: String::new(),
            rollback_id: String::new(),
            events: vec![],
        }
    }

    fn obs<'a>(status: &'a str, health: Option<&'a str>) -> Observation<'a> {
        Observation {
            status,
            commit: "abc",
            health,
        }
    }

    const GRACE: Duration = Duration::seconds(30);

    #[test]
    fn coolify_statuses_map_to_ours() {
        let (t0, res) = (Utc::now(), res());
        let mut r = rec(t0);
        assert!(apply_coolify_state(&mut r, &obs("queued", None), &res, t0, GRACE).is_none());
        assert_eq!(r.status, DeployStatus::Pending);
        apply_coolify_state(&mut r, &obs("in_progress", None), &res, t0, GRACE);
        assert_eq!(
            (r.status, r.commit.as_str()),
            (DeployStatus::Running, "abc")
        );
        let t = apply_coolify_state(&mut r, &obs("failed", None), &res, t0, GRACE).unwrap();
        assert_eq!(
            (r.status, t.code),
            (DeployStatus::Failed, "echec_deploiement")
        );
        assert!(t.detail.contains("failed"));
        assert!(r.error.contains("opération dep_1"), "{}", r.error);
        // un état terminal ne change plus
        assert!(apply_coolify_state(&mut r, &obs("in_progress", None), &res, t0, GRACE).is_none());
        assert_eq!(r.status, DeployStatus::Failed);
    }

    #[test]
    fn cancelled_deployments_are_cancelled() {
        let (t0, res) = (Utc::now(), res());
        let mut r = rec(t0);
        let t =
            apply_coolify_state(&mut r, &obs("cancelled-by-user", None), &res, t0, GRACE).unwrap();
        assert_eq!((r.status, t.code), (DeployStatus::Cancelled, "annule"));
    }

    #[test]
    fn healthy_means_done_immediately() {
        let (t0, res) = (Utc::now(), res());
        let mut r = rec(t0);
        apply_coolify_state(
            &mut r,
            &obs("finished", Some("running:healthy")),
            &res,
            t0,
            GRACE,
        );
        assert_eq!(r.status, DeployStatus::Done);
        assert!(r.finished_at.is_some());
    }

    #[test]
    fn starting_counts_as_done_only_after_the_grace_period() {
        let (t0, res) = (Utc::now(), res());
        let mut r = rec(t0);
        apply_coolify_state(
            &mut r,
            &obs("finished", Some("running:starting")),
            &res,
            t0,
            GRACE,
        );
        assert_eq!(r.status, DeployStatus::Running);
        apply_coolify_state(
            &mut r,
            &obs("finished", Some("running:starting")),
            &res,
            t0 + Duration::seconds(31),
            GRACE,
        );
        assert_eq!(r.status, DeployStatus::Done);
    }

    #[test]
    fn unhealthy_waits_then_times_out_with_the_last_state() {
        let (t0, res) = (Utc::now(), res());
        let mut r = rec(t0);
        apply_coolify_state(
            &mut r,
            &obs("finished", Some("running:unhealthy")),
            &res,
            t0,
            GRACE,
        );
        assert_eq!(r.status, DeployStatus::Running);
        let t = apply_coolify_state(
            &mut r,
            &obs("finished", Some("running:unhealthy")),
            &res,
            t0 + Duration::seconds(51),
            GRACE,
        )
        .unwrap();
        assert_eq!(
            (r.status, t.code),
            (DeployStatus::TimedOut, "delai_depasse")
        );
        assert!(t.detail.contains("running:unhealthy"), "{}", t.detail);
        assert_eq!(t.delay_s, 50);
    }

    #[test]
    fn deployment_delay_is_enforced() {
        let (t0, res) = (Utc::now(), res());
        let mut r = rec(t0);
        let t = apply_coolify_state(
            &mut r,
            &obs("in_progress", None),
            &res,
            t0 + Duration::seconds(101),
            GRACE,
        )
        .unwrap();
        assert_eq!(
            (r.status, t.code, t.delay_s),
            (DeployStatus::TimedOut, "delai_depasse", 100)
        );
    }

    #[test]
    fn the_lock_ignores_final_and_stale_records() {
        let (t0, res) = (Utc::now(), res());
        let mut s = DeployState::default();
        s.add(rec(t0));
        assert!(s
            .active("api-prod", t0 + Duration::seconds(10), &res)
            .is_some());
        assert!(s.active("autre", t0, &res).is_none());
        // dépasse 100 + 50 + 60 s : plantage présumé, le verrou se libère
        assert!(s
            .active("api-prod", t0 + Duration::seconds(211), &res)
            .is_none());
        s.get_mut("dep_1")
            .unwrap()
            .finish(DeployStatus::Done, "", t0);
        assert!(s.active("api-prod", t0, &res).is_none());
    }

    #[test]
    fn state_round_trips_and_expires_after_24_hours() {
        let t0 = Utc::now();
        let mut s = DeployState::default();
        s.add(rec(t0));
        let json = s.to_json();
        let back = DeployState::from_json(&json, t0 + Duration::hours(1)).unwrap();
        assert!(back.by_key("k").is_some());
        let old = DeployState::from_json(&json, t0 + Duration::hours(25)).unwrap();
        assert!(old.get("dep_1").is_none() && old.by_key("k").is_none());
        assert!(DeployState::from_json("{", t0).is_err());
    }

    #[test]
    fn a_deployment_is_exposed_as_a_github_run() {
        let t0 = Utc::now();
        let mut r = rec(t0);
        let run = r.to_run();
        assert_eq!(
            (
                run.pipeline.as_str(),
                run.trigger.kind.as_str(),
                run.trigger.actor.as_str()
            ),
            ("deploiement", "github", "moi")
        );
        assert_eq!(run.status, RunStatus::Running);
        r.finish(DeployStatus::TimedOut, "trop long", t0);
        let run = r.to_run();
        assert_eq!(run.status, RunStatus::Failed);
        let f = &run.report.unwrap().findings[0];
        assert_eq!(
            (f.code.as_str(), f.severity),
            ("deploiement-delai-depasse", Severity::Error)
        );
        r.status = DeployStatus::Done;
        assert_eq!(r.to_run().status, RunStatus::Succeeded);
    }

    #[test]
    fn a_deployment_run_lists_its_real_steps_with_their_elements() {
        let t0 = Utc::now();
        let mut r = rec(t0);
        r.deploy_uuid = "dep-coolify-1".into();
        r.coolify_state = "finished".into();
        r.coolify_finished_at = Some(t0 + Duration::seconds(30));
        r.health = "running:unhealthy".into();
        r.finish(
            DeployStatus::TimedOut,
            "santé non atteinte",
            t0 + Duration::seconds(90),
        );
        let steps = r.to_run().report.unwrap().steps;
        let names: Vec<&str> = steps.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Déclenchement",
                "Déploiement Coolify",
                "Vérification de la santé"
            ]
        );
        assert_eq!(steps[0].status, StepStatus::Ok);
        assert_eq!(steps[0].items, 4);
        assert!(steps[0]
            .elements
            .iter()
            .any(|e| e.kind == "variable" && e.action == "écrite"));
        assert_eq!(steps[1].duration_ms, 30_000);
        assert_eq!(steps[2].status, StepStatus::Failed);
        assert_eq!(steps[2].duration_ms, 60_000);
        // Rollback : une étape de plus.
        r.rollback_id = "dep_2".into();
        let steps = r.to_run().report.unwrap().steps;
        assert_eq!(steps.last().unwrap().name, "Rollback");
        // Jamais de secret : la clé d'idempotence n'apparaît nulle part.
        r.key_hash = "HASH-SECRET-XYZ".into();
        assert!(!format!("{:?}", r.to_run()).contains("HASH-SECRET-XYZ"));
    }

    #[test]
    fn releasing_a_key_forgets_it() {
        let mut s = DeployState::default();
        s.add(rec(Utc::now()));
        s.release_key("dep_1");
        assert!(s.by_key("k").is_none());
        assert!(s.get("dep_1").unwrap().key_hash.is_empty());
    }
}
