use super::ports::*;
use crate::ports::{Clock, InfraRepo};
use deployer_domain::keycloak::{
    classify, Classe, Declarations, Inventaire, InventaireRealm, LigneClient, Mode, Protections,
};
use deployer_domain::keycloak::{realm_valide, ClientObserve};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// Refus d'un lien, avec le code et le statut HTTP rendus à l'interface.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LienError {
    #[error("la fonctionnalité Keycloak est désactivée (DEPLOYER_KEYCLOAK_MODE=off)")]
    ModeOff,
    #[error("realm {0} non couvert par le fichier central")]
    RealmNonCouvert(String),
    #[error("ressource {0} inconnue du catalogue")]
    RessourceInconnue(String),
    #[error("client {0} introuvable dans Keycloak")]
    ClientIntrouvable(String),
    #[error("client protégé ({0}) : lecture seule absolue")]
    Systeme(String),
    #[error("client déjà géré par le deployer : le lien vient de sa déclaration")]
    DejaGere,
    #[error("client à examiner ({0}) : résoudre d'abord l'ambiguïté dans Keycloak ou dans keycloak.yaml")]
    AExaminer(String),
    #[error("{0}")]
    Keycloak(String),
    #[error("{0}")]
    Interne(String),
}

impl LienError {
    pub fn code(&self) -> &'static str {
        match self {
            LienError::ModeOff => "keycloak_desactive",
            LienError::RealmNonCouvert(_) => "realm_non_couvert",
            LienError::RessourceInconnue(_) => "ressource_inconnue",
            LienError::ClientIntrouvable(_) => "client_introuvable",
            LienError::Systeme(_) => "systeme_protege",
            LienError::DejaGere => "deja_gere",
            LienError::AExaminer(_) => "a_examiner",
            LienError::Keycloak(_) => "keycloak_indisponible",
            LienError::Interne(_) => "erreur_interne",
        }
    }
    pub fn status(&self) -> u16 {
        match self {
            LienError::ModeOff | LienError::DejaGere | LienError::AExaminer(_) => 409,
            LienError::RealmNonCouvert(_) | LienError::RessourceInconnue(_) => 422,
            LienError::ClientIntrouvable(_) => 404,
            LienError::Systeme(_) => 403,
            LienError::Keycloak(_) => 502,
            LienError::Interne(_) => 500,
        }
    }
}

pub struct KeycloakService {
    pub mode: Mode,
    reader: Arc<dyn KeycloakReader>,
    config: Arc<dyn ConfigSource>,
    links: Arc<dyn LinkStore>,
    repo: Arc<dyn InfraRepo>,
    clock: Arc<dyn Clock>,
    acces_supplementaires: Vec<String>,
    dernier: Mutex<Option<Inventaire>>,
}

impl KeycloakService {
    pub fn new(
        mode: Mode,
        reader: Arc<dyn KeycloakReader>,
        config: Arc<dyn ConfigSource>,
        links: Arc<dyn LinkStore>,
        repo: Arc<dyn InfraRepo>,
        clock: Arc<dyn Clock>,
        acces_supplementaires: Vec<String>,
    ) -> Self {
        KeycloakService {
            mode,
            reader,
            config,
            links,
            repo,
            clock,
            acces_supplementaires,
            dernier: Mutex::new(None),
        }
    }

    /// Dernier inventaire lu dans ce processus (aucune lecture de Keycloak).
    pub fn dernier(&self) -> Option<Inventaire> {
        self.dernier.lock().unwrap().clone()
    }

    pub fn liens(&self) -> Result<Vec<Lien>, crate::AppError> {
        self.links.list()
    }

    /// Fichiers de configuration + protections + déclarations (sans les doublons observés, ajoutés par realm).
    async fn contexte(&self) -> (KeycloakConfig, Declarations, Protections, Vec<String>) {
        let cfg = self.config.load().await;
        let mut problemes = cfg.problemes.clone();
        let mut declares = vec![];
        let (mut ids, mut cles) = (BTreeSet::new(), BTreeSet::new());
        for s in &cfg.stacks {
            for c in &s.contenu.clients {
                if !ids.insert(c.id.clone()) {
                    problemes.push(format!(
                        "{} : identifiant logique {} déclaré plusieurs fois",
                        s.fichier, c.id
                    ));
                }
                if !cles.insert((c.realm.clone(), c.client_id.clone())) {
                    problemes.push(format!(
                        "{} : client {}/{} déclaré plusieurs fois",
                        s.fichier, c.realm, c.client_id
                    ));
                }
                if let Some(central) = &cfg.central {
                    if central.realm(&c.realm).is_none() {
                        problemes.push(format!(
                            "{} : realm {} non couvert par le fichier central",
                            s.fichier, c.realm
                        ));
                    }
                }
                let ressource = c.ressource.clone().or_else(|| {
                    c.injection.iter().find_map(|i| {
                        i.ressource
                            .clone()
                            .or_else(|| i.ressources.first().cloned())
                    })
                });
                declares.push(deployer_domain::keycloak::Declare {
                    realm: c.realm.clone(),
                    id: c.id.clone(),
                    client_id: c.client_id.clone(),
                    ressource,
                });
            }
        }
        let acces_env = || {
            let realms = cfg.central.iter().flat_map(|c| c.realms.iter());
            let lus: Vec<String> = realms
                .filter_map(|r| self.reader.acces_client_id(&r.nom))
                .collect();
            self.acces_supplementaires
                .iter()
                .cloned()
                .chain(lus)
                .collect::<Vec<_>>()
        };
        let protections = match &cfg.central {
            Some(c) => Protections::from_central(c, acces_env()),
            None => Protections {
                acces: self
                    .acces_supplementaires
                    .iter()
                    .cloned()
                    .chain(["deployer-acces".to_string()])
                    .collect(),
                ..Default::default()
            },
        };
        (cfg, Declarations::new(declares), protections, problemes)
    }

    fn lignes(
        &self,
        clients: Vec<ClientObserve>,
        decls: &Declarations,
        prot: &Protections,
        liens: &[Lien],
    ) -> Vec<LigneClient> {
        let decls = decls.clone().avec_observes(&clients);
        let mut v: Vec<LigneClient> = clients
            .into_iter()
            .map(|c| {
                let classe = classify(&c, &decls, prot);
                let ressource = match &classe {
                    Classe::Gere(g) => g.ressource().map(String::from),
                    _ => None,
                }
                .or_else(|| {
                    liens
                        .iter()
                        .find(|l| l.realm == c.realm && l.client_id == c.client_id)
                        .map(|l| l.ressource.clone())
                });
                LigneClient {
                    client: c,
                    classe,
                    ressource,
                }
            })
            .collect();
        v.sort_by(|a, b| {
            a.client
                .client_id
                .to_lowercase()
                .cmp(&b.client.client_id.to_lowercase())
        });
        v
    }

    /// Lit tous les realms couverts (lecture seule) et classe chaque client. Un realm illisible est rapporté (`erreur`) sans arrêter les autres.
    pub async fn inventaire(&self) -> Result<Inventaire, LienError> {
        if self.mode == Mode::Off {
            return Err(LienError::ModeOff);
        }
        let (cfg, decls, prot, mut problemes) = self.contexte().await;
        let liens = self
            .links
            .list()
            .map_err(|e| LienError::Interne(e.to_string()))?;
        let mut realms = vec![];
        match &cfg.central {
            None => problemes.push(
                "fichier central keycloak.yaml absent ou invalide : aucun realm couvert".into(),
            ),
            Some(c) => {
                for r in &c.realms {
                    if !realm_valide(&r.nom) {
                        continue;
                    }
                    match self.reader.clients(&r.nom).await {
                        Ok(clients) => realms.push(InventaireRealm {
                            realm: r.nom.clone(),
                            couvert: true,
                            erreur: None,
                            clients: self.lignes(clients, &decls, &prot, &liens),
                        }),
                        Err(e) => realms.push(InventaireRealm {
                            realm: r.nom.clone(),
                            couvert: true,
                            erreur: Some(e.to_string()),
                            clients: vec![],
                        }),
                    }
                }
            }
        }
        let inv = Inventaire {
            lu_a: self.clock.now(),
            realms,
            problemes,
        };
        *self.dernier.lock().unwrap() = Some(inv.clone());
        Ok(inv)
    }

    /// Lie un client **non lié** à une ressource du catalogue (mode observe : rien n'est écrit dans Keycloak). Le client est relu
    /// et reclassé à l'instant du lien : un client système, géré ou à examiner est refusé.
    pub async fn lier(
        &self,
        realm: &str,
        client_id: &str,
        ressource: &str,
        par: &str,
    ) -> Result<Lien, LienError> {
        if self.mode == Mode::Off {
            return Err(LienError::ModeOff);
        }
        let (cfg, decls, prot, _) = self.contexte().await;
        if !cfg
            .central
            .as_ref()
            .is_some_and(|c| c.realm(realm).is_some())
            || !realm_valide(realm)
        {
            return Err(LienError::RealmNonCouvert(realm.into()));
        }
        let catalogue = self
            .repo
            .catalog()
            .await
            .map_err(|e| LienError::Interne(e.to_string()))?;
        if !catalogue.nodes.contains_key(ressource) {
            return Err(LienError::RessourceInconnue(ressource.into()));
        }
        let clients = self
            .reader
            .clients(realm)
            .await
            .map_err(|e| LienError::Keycloak(e.to_string()))?;
        let decls = decls.avec_observes(&clients);
        let Some(client) = clients.iter().find(|c| c.client_id == client_id) else {
            return Err(LienError::ClientIntrouvable(client_id.into()));
        };
        match classify(client, &decls, &prot) {
            Classe::NonLie => {}
            Classe::Systeme { raison } => return Err(LienError::Systeme(raison.libelle().into())),
            Classe::Gere(_) => return Err(LienError::DejaGere),
            Classe::AExaminer { raison } => return Err(LienError::AExaminer(raison)),
        }
        let lien = Lien {
            realm: realm.into(),
            client_id: client_id.into(),
            ressource: ressource.into(),
            cree_par: par.into(),
            cree_a: self.clock.now(),
        };
        self.links
            .put(&lien)
            .map_err(|e| LienError::Interne(e.to_string()))?;
        Ok(lien)
    }
}
