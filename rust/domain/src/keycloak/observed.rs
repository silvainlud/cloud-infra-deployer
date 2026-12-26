use super::classify::Classe;
use serde::Serialize;
use std::collections::BTreeMap;

/// Attributs Keycloak posés par le deployer (la propriété d'un client vit dans Keycloak, nulle part ailleurs).
pub const ATTR_GERE: &str = "deployer.managed";
pub const ATTR_ID: &str = "deployer.id";
/// Marquage manuel optionnel : le client est protégé.
pub const ATTR_SYSTEME: &str = "deployer.systeme";

/// Client Keycloak tel que lu (lecture seule). Ne porte **jamais** de secret : l'adaptateur ne désérialise pas ce champ.
/// Seuls les attributs `deployer.*` sont conservés.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize)]
pub struct ClientObserve {
    pub realm: String,
    /// Identifiant interne Keycloak (UUID).
    pub uuid: String,
    pub client_id: String,
    pub nom: Option<String>,
    pub actif: bool,
    pub protocole: String,
    pub public: bool,
    pub bearer_only: bool,
    pub compte_de_service: bool,
    pub redirections: Vec<String>,
    /// Autres URL du client (rootUrl, baseUrl, adminUrl, URI de retour après déconnexion) : servent à reconnaître un client qui
    /// pointe vers Keycloak lui-même.
    pub autres_urls: Vec<String>,
    /// Attributs `deployer.*` uniquement.
    pub attributs: BTreeMap<String, String>,
    /// Le compte de service porte un rôle `realm-management` ; `None` si la lecture ne permet pas de le savoir (non vérifié).
    pub service_realm_management: Option<bool>,
}

impl ClientObserve {
    pub fn attribut(&self, nom: &str) -> Option<&str> {
        self.attributs.get(nom).map(String::as_str)
    }
    pub fn attribut_vrai(&self, nom: &str) -> bool {
        self.attribut(nom)
            .is_some_and(|v| v.eq_ignore_ascii_case("true"))
    }
}

/// Un client et sa classe, prêts à afficher.
#[derive(Debug, Clone, Serialize)]
pub struct LigneClient {
    pub client: ClientObserve,
    pub classe: Classe,
    /// Ressource du catalogue à laquelle le client est lié manuellement (mode observe) ou par déclaration.
    pub ressource: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct InventaireRealm {
    pub realm: String,
    pub couvert: bool,
    /// Pourquoi le realm n'a pas pu être lu (identifiants absents, Keycloak injoignable…).
    pub erreur: Option<String>,
    pub clients: Vec<LigneClient>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Inventaire {
    pub lu_a: chrono::DateTime<chrono::Utc>,
    pub realms: Vec<InventaireRealm>,
    /// Problèmes de configuration (fichiers illisibles, doublons de déclaration…), jamais de secret.
    pub problemes: Vec<String>,
}
