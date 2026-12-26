//! Doublures en mémoire (tests de l'application, du web et de l'adaptateur).

use super::ports::*;
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::keycloak::{
    hacher, verifier_chaine, ClientACreer, ClientGere, ClientObserve, EntreeAudit, NouvelleEntree,
    Souhaite,
};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Faux Keycloak qui enregistre tous les appels (lecture seulement : il n'a rien d'autre à enregistrer à ce stade).
#[derive(Default)]
pub struct FakeKeycloak {
    pub realms: Mutex<BTreeMap<String, Result<Vec<ClientObserve>, KeycloakError>>>,
    pub appels: Mutex<Vec<String>>,
}

impl FakeKeycloak {
    pub fn avec(realm: &str, clients: Vec<ClientObserve>) -> Self {
        let f = FakeKeycloak::default();
        f.definir(realm, Ok(clients));
        f
    }
    pub fn definir(&self, realm: &str, r: Result<Vec<ClientObserve>, KeycloakError>) {
        self.realms.lock().unwrap().insert(realm.into(), r);
    }
    pub fn appels(&self) -> Vec<String> {
        self.appels.lock().unwrap().clone()
    }
}

#[async_trait]
impl KeycloakReader for FakeKeycloak {
    async fn clients(&self, realm: &str) -> Result<Vec<ClientObserve>, KeycloakError> {
        self.appels.lock().unwrap().push(format!("lire {realm}"));
        self.realms
            .lock()
            .unwrap()
            .get(realm)
            .cloned()
            .unwrap_or_else(|| {
                Err(KeycloakError::NonConfigure(format!(
                    "realm {realm} inconnu du faux"
                )))
            })
    }
}

pub struct FakeConfigSource(
    pub Mutex<KeycloakConfig>,
    pub Mutex<BTreeMap<String, String>>,
);

impl FakeConfigSource {
    pub fn new(c: KeycloakConfig) -> Self {
        FakeConfigSource(Mutex::new(c), Mutex::new(BTreeMap::new()))
    }
    /// Texte brut d'un fichier du dépôt simulé.
    pub fn avec_fichier(self, chemin: &str, texte: &str) -> Self {
        self.1.lock().unwrap().insert(chemin.into(), texte.into());
        self
    }
}

#[async_trait]
impl ConfigSource for FakeConfigSource {
    async fn load(&self) -> KeycloakConfig {
        self.0.lock().unwrap().clone()
    }
    async fn lire_fichier(&self, chemin: &str) -> Result<Option<String>, String> {
        Ok(self.1.lock().unwrap().get(chemin).cloned())
    }
}

/// Faux écrivain : enregistre les appels ; peut échouer sur un `client_id` donné.
#[derive(Default)]
pub struct FakeWriter {
    pub appels: Mutex<Vec<String>>,
    pub echec_sur: Mutex<Option<String>>,
}

impl FakeWriter {
    pub fn appels(&self) -> Vec<String> {
        self.appels.lock().unwrap().clone()
    }
    fn enregistrer(&self, verbe: &str, realm: &str, client_id: &str) -> Result<(), KeycloakError> {
        if self.echec_sur.lock().unwrap().as_deref() == Some(client_id) {
            return Err(KeycloakError::Autre("écriture refusée (faux)".into()));
        }
        self.appels
            .lock()
            .unwrap()
            .push(format!("{verbe} {realm}/{client_id}"));
        Ok(())
    }
}

#[async_trait]
impl KeycloakWriter for FakeWriter {
    async fn creer(&self, c: &ClientACreer, _: &Souhaite) -> Result<(), KeycloakError> {
        self.enregistrer("creer", c.realm(), c.client_id())
    }
    async fn mettre_a_jour(&self, c: &ClientGere, _: &Souhaite) -> Result<(), KeycloakError> {
        self.enregistrer("mettre_a_jour", c.realm(), c.client_id())
    }
}

/// Journal d'audit en mémoire (même chaînage que l'adaptateur SQLite).
#[derive(Default)]
pub struct MemAudit(pub Mutex<Vec<EntreeAudit>>);

impl AuditStore for MemAudit {
    fn ajouter(&self, e: &NouvelleEntree) -> Result<EntreeAudit, AppError> {
        let mut v = self.0.lock().unwrap();
        let prec = v.last().map(|x| x.hash.clone()).unwrap_or_default();
        let ent = EntreeAudit {
            id: v.len() as i64 + 1,
            hash: hacher(&prec, e),
            hash_prec: prec,
            entree: e.clone(),
        };
        v.push(ent.clone());
        Ok(ent)
    }
    fn dernieres(&self, limite: usize) -> Result<Vec<EntreeAudit>, AppError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .rev()
            .take(limite)
            .cloned()
            .collect())
    }
    fn verifier(&self) -> Result<Result<(), i64>, AppError> {
        Ok(verifier_chaine(&self.0.lock().unwrap()))
    }
}
