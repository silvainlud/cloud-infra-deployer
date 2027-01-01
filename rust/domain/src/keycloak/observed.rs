use super::classify::Classe;
use serde::Serialize;
use std::collections::BTreeMap;

/// Attributs Keycloak posés par le deployer (la propriété d'un client vit dans Keycloak, nulle part ailleurs).
pub const ATTR_GERE: &str = "deployer.managed";
pub const ATTR_ID: &str = "deployer.id";
/// Marquage manuel optionnel : le client est protégé.
pub const ATTR_SYSTEME: &str = "deployer.systeme";
/// Attribut Keycloak du logo du client (« Logo URL »), écrit par le deployer en data URI base64.
pub const ATTR_LOGO: &str = "logoUri";
/// URL d'origine du logo dont la data URI a été tirée : sert à ne pas re-télécharger ni signaler d'écart tant que la source est inchangée.
pub const ATTR_LOGO_SOURCE: &str = "deployer.logo.source";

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
    /// L'attribut `logoUri` est renseigné (sa valeur, une data URI, n'est jamais gardée).
    pub logo_pose: bool,
    /// Attributs `deployer.*` uniquement.
    pub attributs: BTreeMap<String, String>,
    /// Le compte de service porte un rôle `realm-management` ; `None` si la lecture ne permet pas de le savoir (non vérifié).
    pub service_realm_management: Option<bool>,
    /// Rôles du client lus pour le plan (jamais sérialisés dans l'inventaire) ; `None` : non lus, donc non comparés.
    #[serde(skip)]
    pub roles: Option<Vec<RoleObserve>>,
}

/// Rôle de client tel que lu pour comparer avec la déclaration.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct RoleObserve {
    pub nom: String,
    pub description: Option<String>,
    /// Rôles agrégés **du même client** ; `None` : composition illisible (non comparée). Les agrégats vers un rôle de realm ou d'un autre
    /// client ne sont jamais comparés ni modifiés.
    pub agreges_meme: Option<Vec<String>>,
    pub attributs: BTreeMap<String, Vec<String>>,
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
