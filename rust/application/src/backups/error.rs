//! Erreurs des clients de sauvegarde. Aucun secret : ni corps de requête, ni clé d'API, ni jeton.

use crate::deploy::CoolifyError;

/// Codes stables renvoyés à l'action GitHub.
pub mod codes {
    pub const TIMEOUT: &str = "delai_depasse";
    pub const CANCELLED: &str = "annule";
    pub const NETWORK: &str = "reseau_indisponible";
    pub const DATABASUS: &str = "echec_databasus";
    pub const HEALTHCHECKS: &str = "echec_healthchecks";
    pub const COOLIFY: &str = "echec_coolify";
    pub const INTERNAL: &str = "echec_interne";
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BackupError {
    /// Réponse « Problem » (RFC 9457) de Databasus.
    #[error("{}", databasus_text(*.status, .code, .detail, .fields))]
    Databasus {
        status: u16,
        code: String,
        detail: String,
        fields: Vec<String>,
    },
    #[error("{}", healthchecks_text(*.code, .message))]
    Healthchecks { code: u16, message: String },
    /// Erreur de l'API Zerobyte.
    #[error("zerobyte : {0}")]
    Zerobyte(String),
    #[error(transparent)]
    Coolify(CoolifyError),
    /// Réseau : service injoignable.
    #[error("{0}")]
    Network(String),
    /// Réponse reçue mais illisible : l'étape, le statut, le type de contenu, le champ fautif et un extrait sans secret
    /// (message sûr, conservé tel quel dans le rapport au lieu d'un renvoi vers les journaux).
    #[error("{0}")]
    Decode(String),
    #[error("délai dépassé")]
    Timeout,
    #[error("opération annulée")]
    Cancelled,
    /// Erreur de configuration : actionnable, son détail est conservé dans le résumé.
    #[error("{0}")]
    Config(String),
    /// Erreur technique accompagnée d'une note non sensible, conservée dans le message court.
    #[error("{source} ; {note}")]
    Annotated {
        source: Box<BackupError>,
        note: String,
    },
}

fn databasus_text(status: u16, code: &str, detail: &str, fields: &[String]) -> String {
    let mut m = format!("databasus : HTTP {status}");
    if !code.is_empty() {
        m += &format!(" {code}");
    }
    if !detail.is_empty() {
        m += &format!(" : {detail}");
    }
    if !fields.is_empty() {
        m += &format!(" ({})", fields.join(" ; "));
    }
    m
}

fn healthchecks_text(code: u16, message: &str) -> String {
    if message.is_empty() {
        format!("healthchecks : HTTP {code}")
    } else {
        format!("healthchecks : HTTP {code} : {message}")
    }
}

impl BackupError {
    pub fn config(m: impl Into<String>) -> Self {
        Self::Config(m.into())
    }

    pub fn annotate(self, note: impl Into<String>) -> Self {
        Self::Annotated {
            source: Box::new(self),
            note: note.into(),
        }
    }

    /// Code stable et message court d'une erreur technique ; `None` pour une erreur de configuration.
    pub fn classify(&self) -> Option<(&'static str, &'static str)> {
        match self {
            Self::Timeout => Some((codes::TIMEOUT, "délai dépassé")),
            Self::Cancelled => Some((codes::CANCELLED, "opération annulée")),
            Self::Databasus { .. } => Some((codes::DATABASUS, "échec de l'appel à Databasus")),
            Self::Healthchecks { .. } => {
                Some((codes::HEALTHCHECKS, "échec de l'appel à Healthchecks"))
            }
            Self::Coolify(CoolifyError::Timeout) => Some((codes::TIMEOUT, "délai dépassé")),
            Self::Coolify(_) => Some((codes::COOLIFY, "échec de l'appel à Coolify")),
            Self::Network(_) => Some((codes::NETWORK, "service injoignable")),
            Self::Annotated { source, .. } => source.classify(),
            Self::Zerobyte(_) | Self::Config(_) | Self::Decode(_) => None,
        }
    }

    pub fn is_timeout(&self) -> bool {
        self.classify().is_some_and(|(c, _)| c == codes::TIMEOUT)
    }

    /// Texte court pour l'appelant, qui renvoie vers les journaux ; une erreur de configuration est renvoyée telle quelle.
    pub fn reduced(&self, op: &str) -> String {
        let Some((code, msg)) = self.classify() else {
            return self.to_string();
        };
        let note = match self {
            Self::Annotated { note, .. } => format!(" ; {note}"),
            _ => String::new(),
        };
        format!("{msg} [{code}]{note} : voir les logs de la gateway (opération {op})")
    }
}

impl From<CoolifyError> for BackupError {
    fn from(e: CoolifyError) -> Self {
        Self::Coolify(e)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn technical_errors_are_reduced_and_config_errors_kept() {
        let e = BackupError::Healthchecks {
            code: 401,
            message: "clé".into(),
        };
        assert_eq!(
            e.reduced("abc"),
            "échec de l'appel à Healthchecks [echec_healthchecks] : voir les logs de la gateway (opération abc)"
        );
        let a = BackupError::Timeout.annotate("ancienne configuration restaurée");
        assert!(a
            .reduced("x")
            .contains("[delai_depasse] ; ancienne configuration restaurée"));
        let c = BackupError::config("variable introuvable");
        assert_eq!(c.reduced("x"), "variable introuvable");
        assert!(BackupError::Network("refused".into()).classify().is_some());
    }

    #[test]
    fn databasus_message_lists_fields() {
        let e = BackupError::Databasus {
            status: 400,
            code: "bad".into(),
            detail: "oups".into(),
            fields: vec!["a : b".into()],
        };
        assert_eq!(e.to_string(), "databasus : HTTP 400 bad : oups (a : b)");
    }
}
