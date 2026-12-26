//! Doublures en mémoire (tests de l'application, du web et de l'adaptateur).

use super::ports::*;
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::keycloak::ClientObserve;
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

pub struct FakeConfigSource(pub Mutex<KeycloakConfig>);

impl FakeConfigSource {
    pub fn new(c: KeycloakConfig) -> Self {
        FakeConfigSource(Mutex::new(c))
    }
}

#[async_trait]
impl ConfigSource for FakeConfigSource {
    async fn load(&self) -> KeycloakConfig {
        self.0.lock().unwrap().clone()
    }
}

#[derive(Default)]
pub struct MemLinkStore(pub Mutex<Vec<Lien>>);

impl LinkStore for MemLinkStore {
    fn list(&self) -> Result<Vec<Lien>, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn put(&self, l: &Lien) -> Result<(), AppError> {
        let mut v = self.0.lock().unwrap();
        v.retain(|x| !(x.realm == l.realm && x.client_id == l.client_id));
        v.push(l.clone());
        Ok(())
    }
    fn remove(&self, realm: &str, client_id: &str) -> Result<(), AppError> {
        self.0
            .lock()
            .unwrap()
            .retain(|x| !(x.realm == realm && x.client_id == client_id));
        Ok(())
    }
}
