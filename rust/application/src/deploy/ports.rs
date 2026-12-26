//! Ports du proxy de déploiement.

use async_trait::async_trait;
use deployer_domain::deploy::Claims;

/// Échec d'un appel à Coolify. Le jeton n'apparaît jamais dans ces valeurs.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum CoolifyError {
    /// Réponse 3xx/4xx (route inexistante, jeton refusé, valeur rejetée…).
    #[error("coolify: {op}: {method} {path}: HTTP {code}{}", message_suffix(.message))]
    Http {
        code: u16,
        op: String,
        method: String,
        path: String,
        message: String,
    },
    /// Réseau ou réponse 5xx.
    #[error("coolify indisponible: {0}")]
    Unavailable(String),
    #[error("délai dépassé en appelant Coolify")]
    Timeout,
    #[error("coolify: {0}")]
    Other(String),
}

fn message_suffix(m: &str) -> String {
    if m.is_empty() {
        String::new()
    } else {
        format!(" : {m}")
    }
}

impl CoolifyError {
    /// Texte sans détail interne ni secret, destiné à l'appelant.
    pub fn summary(&self) -> String {
        match self {
            Self::Timeout => "délai dépassé en appelant Coolify".into(),
            Self::Http { code, .. } => format!("Coolify a répondu HTTP {code}"),
            Self::Unavailable(_) => "Coolify injoignable ou en erreur 5xx".into(),
            Self::Other(_) => "Coolify a renvoyé une réponse inattendue".into(),
        }
    }

    /// Cause probable selon le code HTTP.
    pub fn hint(&self) -> &'static str {
        match self {
            Self::Http { code: 404, .. } => ". Indice : uuid d'application inconnu ou route DEPLOY_COOLIFY_ENVS_PATH inadaptée à cette version de Coolify",
            Self::Http { code: 401 | 403, .. } => ". Indice : jeton Coolify refusé ou droits insuffisants (lecture, écriture, déploiement)",
            Self::Http { code: 422, .. } => ". Indice : Coolify a refusé la valeur ou le nom de variable",
            _ => "",
        }
    }
}

/// État d'un déploiement Coolify.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CoolifyDeployment {
    /// `queued`, `in_progress`, `finished`, `failed`, `cancelled-by-user`.
    pub status: String,
    pub commit: String,
}

/// Surface Coolify utilisée par le proxy : lire/écrire UNE variable, déclencher un déploiement, lire son état et la santé.
#[async_trait]
pub trait CoolifyDeployer: Send + Sync {
    /// Valeur de la variable (hors preview) et son existence.
    async fn get_env(&self, uuid: &str, name: &str) -> Result<Option<String>, CoolifyError>;
    /// PATCH si la variable existe, POST sinon.
    async fn set_env(
        &self,
        uuid: &str,
        name: &str,
        value: &str,
        exists: bool,
    ) -> Result<(), CoolifyError>;
    /// Déclenche et renvoie l'uuid du déploiement.
    async fn deploy(&self, uuid: &str) -> Result<String, CoolifyError>;
    async fn deployment(&self, deploy_uuid: &str) -> Result<CoolifyDeployment, CoolifyError>;
    /// Santé de l'application (ex. `running:healthy`).
    async fn health(&self, uuid: &str) -> Result<String, CoolifyError>;
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TokenError {
    /// Défaut du jeton ; la raison va au journal d'audit, jamais au client.
    #[error("jeton invalide: {0}")]
    Invalid(String),
    /// Les clés publiques de l'émetteur sont injoignables : défaut d'infrastructure, pas du jeton.
    #[error("JWKS indisponible: {0}")]
    KeysUnavailable(String),
}

/// Vérifie un jeton OIDC GitHub Actions.
#[async_trait]
pub trait TokenVerifier: Send + Sync {
    async fn verify(&self, token: &str) -> Result<Claims, TokenError>;
}

/// Persistance de l'état des déploiements (24 h). Une erreur d'écriture n'interrompt pas le service.
pub trait DeployStateStore: Send + Sync {
    fn load(&self) -> Result<Option<String>, String>;
    fn save(&self, json: &str);
}

/// Requête HTTP vue par le journal d'audit.
#[derive(Debug, Clone)]
pub struct RequestMeta {
    pub method: &'static str,
    pub path: String,
}

#[derive(Debug, Clone)]
pub struct AuditEntry {
    pub method: &'static str,
    pub path: String,
    pub alias: String,
    pub variable: String,
    /// `accepte`, `refus`, `rejeu`, `echec`.
    pub decision: &'static str,
    pub code: u16,
    pub detail: String,
    pub claims: Option<Claims>,
    pub extra: Vec<(&'static str, String)>,
}

/// Journal d'audit et incidents techniques. Aucun jeton n'y est écrit.
pub trait Journal: Send + Sync {
    fn audit(&self, entry: &AuditEntry);
    /// Cause complète d'un échec, gardée dans les journaux (l'appelant ne reçoit qu'un code court).
    fn incident(&self, message: &str, fields: &[(&str, String)]);
}

/// Sonde du service sur lui-même : ce que répond son propre `/healthz`. Sert à confirmer, après un redéploiement du deployer par
/// lui-même, que la nouvelle version a bien pris la main.
#[async_trait]
pub trait SelfProbe: Send + Sync {
    /// Version annoncée par `/healthz`, ou la raison pour laquelle la sonde échoue.
    async fn healthz_version(&self) -> Result<String, String>;
}

/// Ce que le service sait de lui-même : sa ressource Coolify (uuid injecté par Coolify, sinon déduit du nom du conteneur), sa version
/// et la sonde de son `/healthz`.
#[derive(Clone)]
pub struct SelfIdentity {
    /// `COOLIFY_RESOURCE_UUID` : l'uuid de la ressource Coolify qui porte ce conteneur.
    pub resource_uuid: Option<String>,
    /// `COOLIFY_CONTAINER_NAME` : repli quand l'uuid n'est pas injecté (le nom du conteneur contient l'uuid de la ressource).
    pub container_name: Option<String>,
    /// Version du binaire en cours (celle que `/healthz` annonce).
    pub version: String,
    pub probe: std::sync::Arc<dyn SelfProbe>,
}

impl SelfIdentity {
    /// Vrai si l'uuid de ressource désigne ce service lui-même.
    pub fn is(&self, uuid: &str) -> bool {
        let uuid = uuid.trim();
        if uuid.is_empty() {
            return false;
        }
        if let Some(own) = self
            .resource_uuid
            .as_deref()
            .filter(|u| !u.trim().is_empty())
        {
            return own.trim().eq_ignore_ascii_case(uuid);
        }
        self.container_name
            .as_deref()
            .is_some_and(|c| c.to_ascii_lowercase().contains(&uuid.to_ascii_lowercase()))
    }
}

/// Écrit le point de reprise de la tâche en cours (voir `deployer_domain::Resume`) avant qu'un déploiement n'arrête le service.
#[async_trait]
pub trait Checkpoint: Send + Sync {
    /// Tâche qui porte le déploiement (détentrice du verrou de la ressource).
    fn run_id(&self) -> String;
    async fn save(&self, point: deployer_domain::Resume) -> Result<(), String>;
}
