//! Journal d'audit et incidents vers `tracing` (JSON sur la sortie standard).

use deployer_application::deploy::{AuditEntry, Journal};

pub struct TracingJournal {
    /// Version publiée du binaire, ajoutée aux incidents de corps refusés.
    pub version: String,
}

impl Journal for TracingJournal {
    fn audit(&self, e: &AuditEntry) {
        let c = e.claims.as_ref();
        let extra: String = e
            .extra
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ");
        tracing::info!(
            evt = "audit",
            methode = e.method,
            chemin = %e.path,
            alias = %e.alias,
            variable = %e.variable,
            decision = e.decision,
            code = e.code,
            detail = %e.detail,
            depot = c.map(|c| c.repository.as_str()).unwrap_or(""),
            git_ref = c.map(|c| c.git_ref.as_str()).unwrap_or(""),
            environnement = c.map(|c| c.environment.as_str()).unwrap_or(""),
            acteur = c.map(|c| c.actor.as_str()).unwrap_or(""),
            extra = %extra,
            "audit"
        );
    }

    fn incident(&self, message: &str, fields: &[(&str, String)]) {
        let detail: String = fields
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(" ");
        tracing::error!(version_gateway = %self.version, detail = %detail, "{message}");
    }
}
