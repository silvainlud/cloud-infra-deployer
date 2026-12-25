use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    Info,
    Warning,
    Error,
}

/// Constat d'une vérification de cohérence.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// Code stable (ex. `diagramme-service-inconnu`), utilisable pour filtrer ou tester.
    pub code: String,
    pub severity: Severity,
    /// Objet concerné (stack, flux, ressource Coolify…).
    pub subject: String,
    pub message: String,
}

impl Finding {
    pub fn new(
        code: &str,
        severity: Severity,
        subject: impl Into<String>,
        message: impl Into<String>,
    ) -> Self {
        Self {
            code: code.into(),
            severity,
            subject: subject.into(),
            message: message.into(),
        }
    }
}
