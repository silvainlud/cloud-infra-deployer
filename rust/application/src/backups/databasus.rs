//! Port Databasus (contrat figé sur le tag v3.67.1 ; la connexion `POST /sessions` est revérifiée sur v3.86.0, voir `docs/rust/SAUVEGARDES-LOCAL.md`) : espaces de travail, stockages S3, notifiers webhook, bases, comptes en lecture
//! seule et configuration de sauvegarde logique. Les types portent le format JSON de l'API.

use super::BackupError;
use async_trait::async_trait;
use serde::{Deserialize, Serialize, Serializer};
use serde_json::{json, Value};

/// Version de Databasus dont le contrat est figé.
pub const TARGET_VERSION: &str = "3.67.1";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Workspace {
    pub id: String,
    pub name: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct S3Storage {
    /// Toujours `S3`.
    #[serde(rename = "type")]
    pub kind: String,
    pub s3_bucket: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub s3_region: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub s3_access_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub s3_secret_key: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub s3_endpoint: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub s3_prefix: String,
    pub is_virtual_hosted_style: bool,
    pub is_skip_tls_verify: bool,
}

/// Stockage tel que listé (sans secrets).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Storage {
    pub id: String,
    pub name: String,
    pub settings: S3Storage,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WebhookHeader {
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Webhook {
    /// Toujours `WEBHOOK`.
    #[serde(rename = "type")]
    pub kind: String,
    pub webhook_url: String,
    pub webhook_method: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub body_template: String,
    pub headers: Vec<WebhookHeader>,
    pub accepted_categories: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Notifier {
    pub id: String,
    pub name: String,
    pub settings: Webhook,
}

/// Réglages de connexion d'une base (sous-ensemble commun aux deux moteurs).
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct DbSettings {
    /// `POSTGRES_LOGICAL` ou `MONGODB`.
    #[serde(rename = "type")]
    pub kind: String,
    pub host: String,
    pub port: u16,
    pub username: String,
    /// Jamais relue : vide = le serveur garde le mot de passe stocké.
    pub password: String,
    pub database: String,
    pub ssl_mode: String,
    pub auth_database: String,
    pub is_direct_connection: bool,
    pub cpu_count: u32,
}

impl DbSettings {
    /// Corps JSON : les champs inutiles à un moteur sont omis, les tableaux requis sont toujours présents.
    pub fn to_wire(&self) -> Value {
        let mut m = serde_json::Map::new();
        m.insert("type".into(), json!(self.kind));
        m.insert("host".into(), json!(self.host));
        if self.port != 0 {
            m.insert("port".into(), json!(self.port));
        }
        m.insert("username".into(), json!(self.username));
        if !self.password.is_empty() {
            m.insert("password".into(), json!(self.password));
        }
        if !self.database.is_empty() {
            m.insert("database".into(), json!(self.database));
        }
        m.insert("cpuCount".into(), json!(self.cpu_count));
        m.insert("sshTunnel".into(), json!({"isEnabled": false}));
        match self.kind.as_str() {
            "POSTGRES_LOGICAL" => {
                if !self.ssl_mode.is_empty() {
                    m.insert("sslMode".into(), json!(self.ssl_mode));
                }
                m.insert("includeSchemas".into(), json!([]));
                m.insert("excludeTables".into(), json!([]));
                m.insert("excludeTableData".into(), json!([]));
                m.insert("isSkipUserMappings".into(), json!(false));
            }
            "MONGODB" => {
                if !self.auth_database.is_empty() {
                    m.insert("authDatabase".into(), json!(self.auth_database));
                }
                m.insert("excludeCollections".into(), json!([]));
                m.insert("isHttps".into(), json!(false));
                m.insert("isSrv".into(), json!(false));
                m.insert(
                    "isDirectConnection".into(),
                    json!(self.is_direct_connection),
                );
            }
            _ => {}
        }
        Value::Object(m)
    }
}

impl Serialize for DbSettings {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        self.to_wire().serialize(s)
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Database {
    pub id: String,
    pub name: String,
    pub workspace_id: String,
    pub settings: DbSettings,
    pub notifier_ids: Vec<String>,
    /// Dernière sauvegarde (horodatage RFC 3339 ou époque) et son erreur éventuelle ; lecture seule, `None` si l'API ne les donne pas.
    #[serde(skip_serializing)]
    pub last_backup_time: Option<serde_json::Value>,
    #[serde(skip_serializing)]
    pub last_backup_error_message: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
pub struct LimitedAccount {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct LimitedCheck {
    /// Vrai : le compte fourni n'est pas limité, un compte en lecture seule est conseillé.
    pub is_advisable: bool,
    pub privileges: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Schedule {
    /// `CRON`.
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub cron_expression: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GfsRetention {
    pub policy: String,
    pub period: String,
    pub count: i32,
    pub gfs_hours: i32,
    pub gfs_days: i32,
    pub gfs_weeks: i32,
    pub gfs_months: i32,
    pub gfs_years: i32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupSettings {
    /// `LOGICAL`.
    #[serde(rename = "type")]
    pub kind: String,
    pub schedule: Schedule,
    pub retention: GfsRetention,
    pub is_retry_if_failed: bool,
    pub max_failed_tries_count: u32,
    pub notification_triggers: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct BackupConfig {
    #[serde(skip_serializing_if = "String::is_empty")]
    pub database_id: String,
    pub is_backups_enabled: bool,
    pub storage_id: Option<String>,
    pub encryption: String,
    pub settings: BackupSettings,
}

#[async_trait]
pub trait DatabasusPort: Send + Sync {
    /// Ouvre une session (compte technique sans second facteur) et mémorise le jeton.
    async fn connect(&self, email: &str, password: &str) -> Result<(), BackupError>;
    async fn version(&self) -> Result<String, BackupError>;
    async fn list_workspaces(&self) -> Result<Vec<Workspace>, BackupError>;
    async fn create_workspace(&self, name: &str) -> Result<Workspace, BackupError>;
    async fn list_storages(&self, workspace: &str) -> Result<Vec<Storage>, BackupError>;
    async fn create_storage(
        &self,
        workspace: &str,
        name: &str,
        s: &S3Storage,
    ) -> Result<Storage, BackupError>;
    async fn update_storage(
        &self,
        id: &str,
        name: &str,
        s: &S3Storage,
    ) -> Result<Storage, BackupError>;
    async fn list_notifiers(&self, workspace: &str) -> Result<Vec<Notifier>, BackupError>;
    async fn create_notifier(
        &self,
        workspace: &str,
        name: &str,
        w: &Webhook,
    ) -> Result<Notifier, BackupError>;
    async fn update_notifier(
        &self,
        id: &str,
        name: &str,
        w: &Webhook,
    ) -> Result<Notifier, BackupError>;
    async fn list_databases(&self, workspace: &str) -> Result<Vec<Database>, BackupError>;
    async fn check_limited_account(
        &self,
        workspace: &str,
        s: &DbSettings,
    ) -> Result<LimitedCheck, BackupError>;
    /// Crée sur le serveur de la base un compte en lecture seule (nom et mot de passe générés, renvoyés une fois).
    async fn create_limited_account(
        &self,
        workspace: &str,
        s: &DbSettings,
    ) -> Result<LimitedAccount, BackupError>;
    async fn create_database(
        &self,
        workspace: &str,
        name: &str,
        s: &DbSettings,
        notifiers: &[String],
    ) -> Result<Database, BackupError>;
    async fn update_database(
        &self,
        id: &str,
        name: &str,
        s: &DbSettings,
        notifiers: &[String],
    ) -> Result<Database, BackupError>;
    async fn read_backup_config(&self, database: &str) -> Result<BackupConfig, BackupError>;
    async fn save_backup_config(
        &self,
        database: &str,
        cfg: &BackupConfig,
    ) -> Result<BackupConfig, BackupError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wire_format_always_carries_the_required_arrays() {
        let pg = DbSettings {
            kind: "POSTGRES_LOGICAL".into(),
            host: "h".into(),
            port: 5432,
            username: "u".into(),
            database: "kc".into(),
            ssl_mode: "disable".into(),
            cpu_count: 1,
            ..Default::default()
        };
        let v = pg.to_wire();
        assert_eq!(v["includeSchemas"], json!([]));
        assert_eq!(v["isSkipUserMappings"], json!(false));
        assert!(v.get("password").is_none() && v.get("authDatabase").is_none());
        assert_eq!(v["sshTunnel"], json!({"isEnabled": false}));
        let mongo = DbSettings {
            kind: "MONGODB".into(),
            auth_database: "admin".into(),
            password: "p".into(),
            ..Default::default()
        };
        let v = mongo.to_wire();
        assert_eq!(v["excludeCollections"], json!([]));
        assert_eq!(v["isDirectConnection"], json!(false));
        assert_eq!(v["password"], json!("p"));
        assert!(v.get("sslMode").is_none());
    }

    #[test]
    fn backup_config_round_trips_through_json() {
        let c = BackupConfig {
            is_backups_enabled: true,
            storage_id: Some("s1".into()),
            encryption: "ENCRYPTED".into(),
            ..Default::default()
        };
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["storageId"], "s1");
        assert!(v.get("databaseId").is_none());
        assert_eq!(serde_json::from_value::<BackupConfig>(v).unwrap(), c);
    }
}
