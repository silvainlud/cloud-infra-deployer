//! Types d'écriture : le port d'écriture n'accepte que ces types. `ClientGere` (client existant, marqué, déclaré) ne se construit que
//! par `classify` ; `ClientACreer` (client absent) ne se construit que par [`a_creer`]. Écrire sur un client système, non lié ou à
//! examiner ne compile donc pas.

use super::classify::{classify, Classe, Declarations, Protections};
use super::observed::ClientObserve;
use super::ClientDecl;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientACreer {
    realm: String,
    id: String,
    client_id: String,
    nom: Option<String>,
}

impl ClientACreer {
    pub fn realm(&self) -> &str {
        &self.realm
    }
    /// Identifiant logique (`deployer.id`).
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
    pub fn nom(&self) -> Option<&str> {
        self.nom.as_deref()
    }
}

/// Autorise la création d'une déclaration : le client doit être **absent** du realm lu et ne pas être protégé (système).
pub fn a_creer(
    d: &ClientDecl,
    clients: &[ClientObserve],
    protections: &Protections,
) -> Result<ClientACreer, String> {
    if clients.iter().any(|c| c.client_id == d.client_id) {
        return Err(format!(
            "{} existe déjà dans le realm {}",
            d.client_id, d.realm
        ));
    }
    let fictif = ClientObserve {
        realm: d.realm.clone(),
        client_id: d.client_id.clone(),
        ..Default::default()
    };
    if let Classe::Systeme { raison } = classify(&fictif, &Declarations::default(), protections) {
        return Err(format!(
            "{} est protégé : {}",
            d.client_id,
            raison.libelle()
        ));
    }
    Ok(ClientACreer {
        realm: d.realm.clone(),
        id: d.id.clone(),
        client_id: d.client_id.clone(),
        nom: d.nom.clone(),
    })
}
