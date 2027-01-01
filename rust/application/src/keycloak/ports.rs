use crate::AppError;
use async_trait::async_trait;
use deployer_domain::keycloak::{
    CentralConfig, ClientAAdopter, ClientACreer, ClientASupprimer, ClientGere, ClientObserve,
    DetailClient, EntreeAudit, NouvelleEntree, RoleAgrege, RoleObserve, Secret, Souhaite,
    StackFile,
};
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

/// Logo tel que posé dans Keycloak pour un client : valeur brute de `logoUri` (data URI ou URL) et `deployer.logo.source` s'il existe
/// (absent : logo posé à la main). Jamais journalisé : la valeur peut être une image entière.
#[derive(Clone, PartialEq, Eq)]
pub struct LogoKeycloak {
    pub valeur: String,
    pub source: Option<String>,
}

impl std::fmt::Debug for LogoKeycloak {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LogoKeycloak")
            .field("source", &self.source)
            .finish_non_exhaustive()
    }
}

/// Lecture de Keycloak : **aucune méthode d'écriture** (le port d'écriture est un autre trait, introduit à l'étape 4, qui n'accepte
/// que des `ClientGere`). Un client d'accès par realm, palier `view-clients`.
#[async_trait]
pub trait KeycloakReader: Send + Sync {
    /// Tous les clients du realm (jamais leur secret).
    async fn clients(&self, realm: &str) -> Result<Vec<ClientObserve>, KeycloakError>;
    /// Représentation complète d'un client (rôles du client compris), **sans secret ni jeton** : sert à constituer le `keycloak.yaml`
    /// d'un lien. `Ok(None)` : lecture détaillée non disponible (le lien se fait alors avec l'identité seule).
    async fn detail(
        &self,
        _realm: &str,
        _uuid: &str,
    ) -> Result<Option<DetailClient>, KeycloakError> {
        Ok(None)
    }
    /// Rôles du client pour le plan (description, attributs, agrégats du même client). `Ok(None)` : non lus, le plan ne les compare pas.
    async fn roles(
        &self,
        realm: &str,
        uuid: &str,
    ) -> Result<Option<Vec<RoleObserve>>, KeycloakError> {
        let Some(d) = self.detail(realm, uuid).await? else {
            return Ok(None);
        };
        if d.non_lus
            .iter()
            .any(|n| n.starts_with("rôles du client non lus"))
        {
            return Ok(None);
        }
        Ok(Some(
            d.roles
                .into_iter()
                .map(|r| RoleObserve {
                    nom: r.nom,
                    description: r.description,
                    agreges_meme: r.composites.map(|c| {
                        c.into_iter()
                            .filter_map(|a| match a {
                                RoleAgrege::Meme(n) => Some(n),
                                _ => None,
                            })
                            .collect()
                    }),
                    attributs: r.attributs,
                })
                .collect(),
        ))
    }
    /// Logos posés dans Keycloak, par `clientId`, pour les clients du realm qui en ont un (publication des logos vers S3).
    async fn logos(
        &self,
        _realm: &str,
    ) -> Result<std::collections::BTreeMap<String, LogoKeycloak>, KeycloakError> {
        Ok(Default::default())
    }
    /// `clientId` du client d'accès réellement utilisé pour ce realm (variable d'environnement) : il est protégé (système) même si le
    /// fichier central en nomme un autre.
    fn acces_client_id(&self, _realm: &str) -> Option<String> {
        None
    }
    /// Adresse de Keycloak (`KEYCLOAK_BASE_URL`) : un client dont une URL pointe vers son hôte est système. `None` : variable absente.
    fn url_keycloak(&self) -> Option<String> {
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

/// Écriture dans Keycloak : **seul** port d'écriture, et il n'accepte que des types construits par `classify` / `a_creer`
/// (jamais un client système, non lié ou à examiner). Le mode d'écriture, le plan et l'audit sont contrôlés par le service.
#[async_trait]
pub trait KeycloakWriter: Send + Sync {
    async fn creer(&self, client: &ClientACreer, voulu: &Souhaite) -> Result<(), KeycloakError>;
    async fn mettre_a_jour(
        &self,
        client: &ClientGere,
        voulu: &Souhaite,
    ) -> Result<(), KeycloakError>;
    /// Marque (`deployer.managed`, `deployer.id`) et aligne un client existant sur sa déclaration.
    async fn adopter(&self, client: &ClientAAdopter, voulu: &Souhaite)
        -> Result<(), KeycloakError>;
    /// Supprime un client orphelin créé par le deployer.
    async fn supprimer(&self, client: &ClientASupprimer) -> Result<(), KeycloakError>;
    /// Supprime un rôle de CLIENT d'un client géré (destructif : retire aussi ses affectations). Jamais un rôle de realm ni d'un client
    /// intégré : le port ne reçoit qu'un `ClientGere` et un nom de rôle de ce client.
    async fn supprimer_role(&self, client: &ClientGere, role: &str) -> Result<(), KeycloakError>;
    /// Retire un agrégat (rôle du même client) d'un rôle composite d'un client géré ; le rôle et l'enfant restent.
    async fn retirer_agregat(
        &self,
        client: &ClientGere,
        role: &str,
        enfant: &str,
    ) -> Result<(), KeycloakError>;
}

/// Journal d'audit append-only chaîné par hachage (voir `deployer_domain::keycloak::audit`). Aucune méthode de modification.
pub trait AuditStore: Send + Sync {
    fn ajouter(&self, e: &NouvelleEntree) -> Result<EntreeAudit, AppError>;
    /// Les `limite` dernières entrées, de la plus récente à la plus ancienne.
    fn dernieres(&self, limite: usize) -> Result<Vec<EntreeAudit>, AppError>;
    /// Vérifie le chaînage complet ; `Err(id)` : première entrée altérée.
    fn verifier(&self) -> Result<Result<(), i64>, AppError>;
    /// Écritures réussies (création, mise à jour, adoption, suppression) depuis `depuis` : base du plafond journalier.
    fn ecritures_depuis(&self, depuis: chrono::DateTime<chrono::Utc>) -> Result<usize, AppError>;
}

/// Lecture du secret d'un client **géré** (jamais d'un autre type de client). Le secret n'existe qu'en mémoire, le temps d'une écriture.
#[async_trait]
pub trait KeycloakSecrets: Send + Sync {
    async fn secret(&self, client: &ClientGere) -> Result<Secret, KeycloakError>;
}

/// État d'une variable d'une ressource Coolify par rapport à la valeur voulue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EtatVariable {
    /// Présente et identique.
    Ok,
    /// Présente et différente.
    Divergent,
    /// Absente de la ressource Coolify interrogée.
    Absent,
    /// Présente, mais Coolify ne renvoie pas sa valeur (masquée : droit `read:sensitive` manquant ou `is_shown_once`).
    Illisible,
    /// Présence connue ou inconnue, mais la comparaison est impossible (valeur voulue non calculable, lecture Coolify en erreur).
    NonVerifiable,
}

/// Ressource Coolify réellement interrogée : affichée telle quelle pour diagnostiquer un écart (jamais de valeur ni de jeton).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct RessourceCoolify {
    pub equipe: String,
    pub uuid: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub nom: String,
}

/// Constat sur une variable : l'état, la ressource interrogée et le motif lisible.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Constat {
    pub etat: EtatVariable,
    pub ressource: RessourceCoolify,
    pub motif: String,
}

/// Variables d'environnement d'une ressource Coolify (jamais les variables partagées d'équipe ou d'environnement). Aucune méthode ne
/// renvoie une valeur : la comparaison se fait dans l'adaptateur. `voulu` est `None` quand la valeur attendue n'est pas calculable : la
/// présence est alors quand même constatée.
#[async_trait]
pub trait CoolifyVariables: Send + Sync {
    async fn etat(
        &self,
        ressource: &str,
        variable: &str,
        voulu: Option<&Secret>,
    ) -> Result<Constat, KeycloakError>;
    /// Crée ou remplace la variable de la ressource ; `secret` la marque secrète côté Coolify. Ne redéploie pas.
    async fn ecrire(
        &self,
        ressource: &str,
        variable: &str,
        valeur: &Secret,
        secret: bool,
    ) -> Result<(), KeycloakError>;
}

/// Persistance du dernier plan (un seul) et de l'empreinte du dernier plan appliqué : survit à un redémarrage.
pub trait PlanStore: Send + Sync {
    fn charger(
        &self,
    ) -> Result<Option<(deployer_domain::keycloak::Plan, Option<String>)>, AppError>;
    fn enregistrer(&self, plan: &deployer_domain::keycloak::Plan) -> Result<(), AppError>;
    fn marquer_applique(&self, empreinte: &str) -> Result<(), AppError>;
}
