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

/// Client existant, non marqué, que l'administrateur adopte : le deployer le marque (`deployer.managed`, `deployer.id`) et l'aligne sur
/// sa déclaration. Ne se construit que par [`a_adopter`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientAAdopter {
    realm: String,
    id: String,
    client_id: String,
    uuid: String,
}

impl ClientAAdopter {
    pub fn realm(&self) -> &str {
        &self.realm
    }
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
    pub fn uuid(&self) -> &str {
        &self.uuid
    }
}

/// Autorise l'adoption : déclaration gérée (pas `observe`), client vivant **non protégé et non marqué** (un client marqué autrement est
/// « à examiner », jamais adopté en silence).
pub fn a_adopter(
    d: &ClientDecl,
    vivant: &ClientObserve,
    protections: &Protections,
) -> Result<ClientAAdopter, String> {
    if d.observe() {
        return Err("déclaration en mode observe : rien à adopter".into());
    }
    if vivant.client_id != d.client_id || vivant.realm != d.realm {
        return Err("le client lu ne correspond pas à la déclaration".into());
    }
    match classify(vivant, &Declarations::default(), protections) {
        Classe::NonLie => Ok(ClientAAdopter {
            realm: d.realm.clone(),
            id: d.id.clone(),
            client_id: d.client_id.clone(),
            uuid: vivant.uuid.clone(),
        }),
        Classe::Systeme { raison } => Err(format!(
            "{} est protégé : {}",
            d.client_id,
            raison.libelle()
        )),
        _ => Err(format!(
            "{} est déjà marqué par le deployer : à examiner, pas à adopter",
            d.client_id
        )),
    }
}

/// Client non protégé et absent de tout `keycloak.yaml` (orphelin créé par le deployer, ou client non lié créé à la main). Ne se construit que par
/// [`a_supprimer`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientASupprimer {
    realm: String,
    client_id: String,
    uuid: String,
}

impl ClientASupprimer {
    pub fn realm(&self) -> &str {
        &self.realm
    }
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
    pub fn uuid(&self) -> &str {
        &self.uuid
    }
}

/// Autorise la suppression : client non protégé, marqué `deployer.managed` avec un `deployer.id`, **absent de toute déclaration**, et la
/// confirmation tapée égale le `client_id`.
pub fn a_supprimer(
    vivant: &ClientObserve,
    decls: &Declarations,
    protections: &Protections,
    confirmation: &str,
) -> Result<ClientASupprimer, String> {
    if confirmation != vivant.client_id {
        return Err("confirmation : tapez le client_id exact".into());
    }
    match classify(vivant, decls, protections) {
        Classe::Systeme { raison } => Err(format!(
            "{} est protégé : {}",
            vivant.client_id,
            raison.libelle()
        )),
        Classe::Gere(_) => Err(
            "le client est encore déclaré dans un keycloak.yaml : retirez d'abord sa déclaration"
                .into(),
        ),
        Classe::AExaminer { raison }
            if raison == "client marqué géré mais absent de tout keycloak.yaml" =>
        {
            Ok(ClientASupprimer {
                realm: vivant.realm.clone(),
                client_id: vivant.client_id.clone(),
                uuid: vivant.uuid.clone(),
            })
        }
        // Client que le deployer ne gère pas (créé à la main, non lié) : supprimable sur décision explicite de l'administrateur,
        // avec la même confirmation forte. Les systèmes (refusés plus haut) et les clients encore déclarés restent protégés.
        Classe::NonLie => Ok(ClientASupprimer {
            realm: vivant.realm.clone(),
            client_id: vivant.client_id.clone(),
            uuid: vivant.uuid.clone(),
        }),
        _ => Err(format!(
            "{} est à examiner (état ambigu) : suppression refusée tant que l'ambiguïté n'est pas résolue",
            vivant.client_id
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycloak::{StackFile, ATTR_GERE, ATTR_ID};

    fn decl(observe: bool) -> ClientDecl {
        let m = if observe { ", mode: observe" } else { "" };
        StackFile::from_yaml(&format!(
            "version: 1\nclients:\n  - {{id: a, realm: R, client_id: a, profil: service{m}}}\n"
        ))
        .unwrap()
        .clients
        .remove(0)
    }
    fn vivant(id: &str) -> ClientObserve {
        ClientObserve {
            realm: "R".into(),
            uuid: "u".into(),
            client_id: id.into(),
            ..Default::default()
        }
    }

    #[test]
    fn adoption_seulement_d_un_client_vivant_non_marque_et_non_protege() {
        let p = Protections::default();
        assert!(a_adopter(&decl(false), &vivant("a"), &p).is_ok());
        assert!(a_adopter(&decl(true), &vivant("a"), &p).is_err(), "observe");
        assert!(
            a_adopter(&decl(false), &vivant("b"), &p).is_err(),
            "autre client"
        );
        let mut marque = vivant("a");
        marque.attributs.insert(ATTR_GERE.into(), "true".into());
        assert!(a_adopter(&decl(false), &marque, &p)
            .unwrap_err()
            .contains("examiner"));
        let mut d = decl(false);
        d.client_id = "account".into();
        assert!(a_adopter(&d, &vivant("account"), &p)
            .unwrap_err()
            .contains("protégé"));
    }

    #[test]
    fn suppression_seulement_d_un_orphelin_marque_avec_confirmation() {
        let p = Protections::default();
        let aucune = Declarations::default();
        let mut orphelin = vivant("a");
        orphelin.attributs.insert(ATTR_GERE.into(), "true".into());
        orphelin.attributs.insert(ATTR_ID.into(), "a".into());
        assert!(a_supprimer(&orphelin, &aucune, &p, "a").is_ok());
        assert!(a_supprimer(&orphelin, &aucune, &p, "A")
            .unwrap_err()
            .contains("confirmation"));
        // non marqué et non lié : supprimable (décision explicite de l'administrateur), toujours avec confirmation exacte
        assert!(a_supprimer(&vivant("a"), &aucune, &p, "a").is_ok());
        assert!(a_supprimer(&vivant("a"), &aucune, &p, "b").is_err());
        // encore déclaré : refus
        let d = Declarations::new(vec![crate::keycloak::Declare {
            realm: "R".into(),
            id: "a".into(),
            client_id: "a".into(),
            ressource: None,
        }]);
        assert!(a_supprimer(&orphelin, &d, &p, "a")
            .unwrap_err()
            .contains("encore déclaré"));
        // système : refus
        let mut sys = vivant("account");
        sys.attributs.insert(ATTR_GERE.into(), "true".into());
        sys.attributs.insert(ATTR_ID.into(), "x".into());
        assert!(a_supprimer(&sys, &aucune, &p, "account")
            .unwrap_err()
            .contains("protégé"));
    }
}
