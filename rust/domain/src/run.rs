//! Exécutions (runs), traces et rapports.

use crate::finding::Finding;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunStatus {
    Running,
    Succeeded,
    Failed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    Debug,
    Info,
    Warn,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum StepStatus {
    #[default]
    Ok,
    Warning,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TraceEvent {
    pub at: DateTime<Utc>,
    pub level: Level,
    pub step: String,
    pub message: String,
}

/// Un élément traité par une étape (check, base, stockage, ressource, cible…) : type, clé, action, résultat et cause en cas d'échec.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct StepElement {
    pub kind: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub namespace: String,
    pub action: String,
    pub status: StepStatus,
    /// Détail lisible ; la cause de l'échec quand `status` vaut `failed` (jamais de secret).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct StepReport {
    pub name: String,
    pub status: StepStatus,
    pub duration_ms: i64,
    pub detail: String,
    /// Début de l'étape (absent des anciens runs).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<DateTime<Utc>>,
    /// Nombre d'éléments traités (0 si l'étape n'en a pas).
    #[serde(default, skip_serializing_if = "is_zero")]
    pub items: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub elements: Vec<StepElement>,
}

fn is_zero(n: &u32) -> bool {
    *n == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
pub struct Report {
    pub summary: String,
    pub steps: Vec<StepReport>,
    pub findings: Vec<Finding>,
    /// Résultat structuré de la tâche (ex. lien de la pull request créée, ou `{"erreur": {"code", "statut", "message"}}` d'un refus) ;
    /// `null` si la pipeline n'en produit pas. Jamais de secret.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub result: serde_json::Value,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Trigger {
    /// `manual` (interface web), `api` (appel direct de `/api/tasks`), `github` (workflow du dépôt) ou `schedule`.
    pub kind: String,
    pub actor: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Run {
    pub id: String,
    pub pipeline: String,
    pub trigger: Trigger,
    pub status: RunStatus,
    pub started_at: DateTime<Utc>,
    pub finished_at: Option<DateTime<Utc>>,
    pub events: Vec<TraceEvent>,
    pub report: Option<Report>,
    /// Entrées validées de la tâche (jamais de secret) ; `null` si la pipeline n'en prend pas.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub params: serde_json::Value,
}

impl Run {
    pub fn new(id: String, pipeline: &str, trigger: Trigger, now: DateTime<Utc>) -> Self {
        Self {
            id,
            pipeline: pipeline.into(),
            trigger,
            status: RunStatus::Running,
            started_at: now,
            finished_at: None,
            events: vec![],
            report: None,
            params: serde_json::Value::Null,
        }
    }

    pub fn with_params(mut self, params: serde_json::Value) -> Self {
        self.params = params;
        self
    }

    pub fn log(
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

    pub fn finish(&mut self, now: DateTime<Utc>, status: RunStatus, report: Report) {
        self.status = status;
        self.finished_at = Some(now);
        self.report = Some(report);
    }
}

/// Pipeline proposée à l'interface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineSpec {
    pub id: String,
    pub title: String,
    pub description: String,
    /// Peut être lancée depuis l'interface (rôle opérateur). Lecture seule par construction pour l'étape 1.
    pub launchable: bool,
    pub read_only: bool,
    /// Entrées acceptées dans `params` (vide : aucune).
    #[serde(default)]
    pub inputs: Vec<InputSpec>,
}

/// Une entrée d'une tâche : documentée par `GET /api/tasks` et contrôlée avant la création de l'exécution.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InputSpec {
    pub name: String,
    /// `boolean`, `string`…
    pub kind: String,
    pub required: bool,
    pub description: String,
}

impl InputSpec {
    pub fn new(name: &str, kind: &str, required: bool, description: &str) -> Self {
        Self {
            name: name.into(),
            kind: kind.into(),
            required,
            description: description.into(),
        }
    }
}
