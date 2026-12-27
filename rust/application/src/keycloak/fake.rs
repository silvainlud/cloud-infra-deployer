//! Doublures en mémoire (tests de l'application, du web et de l'adaptateur).

use super::ports::*;
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::keycloak::{
    hacher, verifier_chaine, ClientAAdopter, ClientACreer, ClientASupprimer, ClientGere,
    ClientObserve, DetailClient, EntreeAudit, NouvelleEntree, Secret, Souhaite,
};
use std::collections::BTreeMap;
use std::sync::Mutex;

/// Faux Keycloak qui enregistre tous les appels (lecture seulement : il n'a rien d'autre à enregistrer à ce stade).
#[derive(Default)]
pub struct FakeKeycloak {
    pub realms: Mutex<BTreeMap<String, Result<Vec<ClientObserve>, KeycloakError>>>,
    pub appels: Mutex<Vec<String>>,
    /// Détails simulés par `(realm, uuid)`.
    /// Adresse de Keycloak simulée (`KEYCLOAK_BASE_URL`) ; `Some(https://auth.silvain.eu)` par défaut.
    pub url: Mutex<Option<String>>,
    pub details: Mutex<BTreeMap<(String, String), Result<DetailClient, KeycloakError>>>,
}

impl FakeKeycloak {
    pub fn avec(realm: &str, clients: Vec<ClientObserve>) -> Self {
        let f = FakeKeycloak::default();
        *f.url.lock().unwrap() = Some("https://auth.silvain.eu".into());
        f.definir(realm, Ok(clients));
        f
    }
    pub fn definir(&self, realm: &str, r: Result<Vec<ClientObserve>, KeycloakError>) {
        self.realms.lock().unwrap().insert(realm.into(), r);
    }
    pub fn definir_detail(&self, realm: &str, uuid: &str, d: Result<DetailClient, KeycloakError>) {
        self.details
            .lock()
            .unwrap()
            .insert((realm.into(), uuid.into()), d);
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
    fn url_keycloak(&self) -> Option<String> {
        self.url.lock().unwrap().clone()
    }
    async fn detail(&self, realm: &str, uuid: &str) -> Result<Option<DetailClient>, KeycloakError> {
        self.appels
            .lock()
            .unwrap()
            .push(format!("detail {realm}/{uuid}"));
        match self
            .details
            .lock()
            .unwrap()
            .get(&(realm.to_string(), uuid.to_string()))
        {
            Some(r) => r.clone().map(Some),
            None => Ok(None),
        }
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

/// Actions d'écriture comptées par le plafond journalier.
pub const ACTIONS_ECRITURE: &[&str] = &[
    "creer",
    "mettre_a_jour",
    "adopter",
    "supprimer",
    "supprimer_role",
    "retirer_agregat",
];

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
    async fn adopter(&self, c: &ClientAAdopter, _: &Souhaite) -> Result<(), KeycloakError> {
        self.enregistrer("adopter", c.realm(), c.client_id())
    }
    async fn supprimer(&self, c: &ClientASupprimer) -> Result<(), KeycloakError> {
        self.enregistrer("supprimer", c.realm(), c.client_id())
    }
    async fn supprimer_role(&self, c: &ClientGere, role: &str) -> Result<(), KeycloakError> {
        self.enregistrer(&format!("supprimer_role {role}"), c.realm(), c.client_id())
    }
    async fn retirer_agregat(
        &self,
        c: &ClientGere,
        role: &str,
        enfant: &str,
    ) -> Result<(), KeycloakError> {
        self.enregistrer(
            &format!("retirer_agregat {role}/{enfant}"),
            c.realm(),
            c.client_id(),
        )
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
    fn ecritures_depuis(&self, depuis: chrono::DateTime<chrono::Utc>) -> Result<usize, AppError> {
        Ok(self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|e| {
                e.entree.at >= depuis
                    && e.entree.resultat == "ok"
                    && ACTIONS_ECRITURE.contains(&e.entree.action.as_str())
            })
            .count())
    }
}

/// Faux secrets de clients : un secret par `client_id` (valeurs de test).
#[derive(Default)]
pub struct FakeSecrets(pub Mutex<BTreeMap<String, String>>, pub Mutex<bool>);

#[async_trait]
impl KeycloakSecrets for FakeSecrets {
    async fn secret(&self, c: &ClientGere) -> Result<Secret, KeycloakError> {
        if *self.1.lock().unwrap() {
            return Err(KeycloakError::Refuse("droits insuffisants (faux)".into()));
        }
        self.0
            .lock()
            .unwrap()
            .get(c.client_id())
            .map(|v| Secret::new(v.clone()))
            .ok_or_else(|| KeycloakError::Autre("secret illisible".into()))
    }
}

/// Fausse API Coolify : variables par (ressource, variable) ; échecs programmables par nombre d'essais.
#[derive(Default)]
pub struct FakeCoolifyVariables {
    pub valeurs: Mutex<BTreeMap<(String, String), (String, bool)>>,
    /// Nombre d'écritures à refuser avant de réussir, par ressource.
    pub echecs: Mutex<BTreeMap<String, usize>>,
    pub ecritures: Mutex<Vec<String>>,
}

#[async_trait]
impl CoolifyVariables for FakeCoolifyVariables {
    async fn etat(
        &self,
        r: &str,
        v: &str,
        voulu: Option<&Secret>,
    ) -> Result<Constat, KeycloakError> {
        let ressource = RessourceCoolify {
            equipe: "infra".into(),
            uuid: format!("uuid-{r}"),
            kind: "application".into(),
            nom: r.into(),
        };
        let (etat, motif) = match (
            self.valeurs.lock().unwrap().get(&(r.into(), v.into())),
            voulu,
        ) {
            (None, _) => (EtatVariable::Absent, "absente de la ressource".to_string()),
            (Some(_), None) => (
                EtatVariable::NonVerifiable,
                "présente ; valeur voulue non calculable".into(),
            ),
            (Some((x, _)), Some(w)) if x == w.expose() => (EtatVariable::Ok, "identique".into()),
            (Some(_), Some(_)) => (EtatVariable::Divergent, "valeur différente".into()),
        };
        Ok(Constat {
            etat,
            ressource,
            motif,
        })
    }
    async fn ecrire(
        &self,
        r: &str,
        v: &str,
        valeur: &Secret,
        secret: bool,
    ) -> Result<(), KeycloakError> {
        if let Some(n) = self.echecs.lock().unwrap().get_mut(r) {
            if *n > 0 {
                *n -= 1;
                return Err(KeycloakError::Autre("Coolify indisponible (faux)".into()));
            }
        }
        self.valeurs
            .lock()
            .unwrap()
            .insert((r.into(), v.into()), (valeur.expose().into(), secret));
        self.ecritures.lock().unwrap().push(format!("{r}:{v}"));
        Ok(())
    }
}

/// Persistance de plan en mémoire (partageable entre deux services pour simuler un redémarrage).
#[derive(Default)]
pub struct MemPlanStore(pub Mutex<Option<(deployer_domain::keycloak::Plan, Option<String>)>>);

impl PlanStore for MemPlanStore {
    fn charger(
        &self,
    ) -> Result<Option<(deployer_domain::keycloak::Plan, Option<String>)>, AppError> {
        Ok(self.0.lock().unwrap().clone())
    }
    fn enregistrer(&self, plan: &deployer_domain::keycloak::Plan) -> Result<(), AppError> {
        let mut g = self.0.lock().unwrap();
        let applique = g
            .as_ref()
            .and_then(|(p, a)| (p.empreinte == plan.empreinte).then(|| a.clone()).flatten());
        *g = Some((plan.clone(), applique));
        Ok(())
    }
    fn marquer_applique(&self, empreinte: &str) -> Result<(), AppError> {
        if let Some((p, a)) = self.0.lock().unwrap().as_mut() {
            if p.empreinte == empreinte {
                *a = Some(empreinte.into());
            }
        }
        Ok(())
    }
}
