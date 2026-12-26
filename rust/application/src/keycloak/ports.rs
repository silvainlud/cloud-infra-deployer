use async_trait::async_trait;
use deployer_domain::keycloak::{CentralConfig, ClientObserve, StackFile};
use serde::Serialize;
use thiserror::Error;

/// Échec d'un appel à Keycloak. Les messages sont déjà nettoyés : jamais de jeton, de secret ni de corps de réponse.
#[derive(Debug, Clone, Error, PartialEq, Eq)]
pub enum KeycloakError {
    /// Pas d'identifiants d'accès (variables d'environnement) pour ce realm.
    #[error("{0}")]
    NonConfigure(String),
    #[error("Keycloak injoignable : {0}")]
    Injoignable(String),
    /// Jeton refusé (401) ou droit insuffisant (403).
    #[error("accès refusé par Keycloak : {0}")]
    Refuse(String),
    #[error("{0}")]
    Autre(String),
}

/// Lecture de Keycloak : **aucune méthode d'écriture** (le port d'écriture est un autre trait, introduit à l'étape 4, qui n'accepte
/// que des `ClientGere`). Un client d'accès par realm, palier `view-clients`.
#[async_trait]
pub trait KeycloakReader: Send + Sync {
    /// Tous les clients du realm (jamais leur secret).
    async fn clients(&self, realm: &str) -> Result<Vec<ClientObserve>, KeycloakError>;
    /// `clientId` du client d'accès réellement utilisé pour ce realm (variable d'environnement) : il est protégé (système) même si le
    /// fichier central en nomme un autre.
    fn acces_client_id(&self, _realm: &str) -> Option<String> {
        None
    }
}

/// Fichiers de configuration lus dans le clone du dépôt.
#[derive(Debug, Clone, Default)]
pub struct KeycloakConfig {
    /// `None` si le fichier central est absent ou invalide (voir `problemes`).
    pub central: Option<CentralConfig>,
    pub stacks: Vec<StackDeclaration>,
    /// Fichiers absents, illisibles ou invalides : affichés, jamais ignorés en silence.
    pub problemes: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct StackDeclaration {
    /// Chemin relatif à la racine du dépôt (ex. `src/data2/dozzle/keycloak.yaml`).
    pub fichier: String,
    pub contenu: StackFile,
}

#[async_trait]
pub trait ConfigSource: Send + Sync {
    async fn load(&self) -> KeycloakConfig;
    /// Texte brut d'un fichier du dépôt lu (chemin relatif) ; `None` s'il n'existe pas.
    async fn lire_fichier(&self, chemin: &str) -> Result<Option<String>, String>;
}

/// Lien client Keycloak ↔ ressource, **déduit** d'un `keycloak.yaml` du dépôt (aucune base : le dépôt est la source de vérité).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Lien {
    pub realm: String,
    pub client_id: String,
    pub ressource: Option<String>,
    /// `keycloak.yaml` qui déclare le client (chemin relatif à la racine du dépôt).
    pub fichier: String,
    /// `true` : simple lien (`mode: observe`) ; `false` : client géré à terme par le deployer.
    pub observe: bool,
}
