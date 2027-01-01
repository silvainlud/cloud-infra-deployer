//! Publication des logos des clients Keycloak dans un bucket S3 en accès web (voir `docs/rust/LOGOS-S3.md`).
//!
//! Le service ne connaît ni Keycloak ni S3 : il parcourt les clients déclarés (ports `SourceLogos`), convertit l'image source en PNG
//! (`ConvertisseurLogo`), l'envoie (`BucketLogos`) et mémorise l'état (`LogosStore`). Un échec n'efface jamais un objet déjà publié et
//! n'arrête pas les autres clients ; un objet n'est supprimé que si une ligne prouve qu'il a été envoyé par le deployer.

use crate::{AppError, Clock};
use async_trait::async_trait;
use chrono::{DateTime, Duration, Utc};
use deployer_domain::logos::{a_envoyer, cle_objet, EntreeLogo, EtatLogo};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

/// Client déclaré dans un `keycloak.yaml` (géré ou observé) dont le logo est publié.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CibleLogo {
    pub realm: String,
    pub client_id: String,
    /// `logoUri` déclaré dans la représentation.
    pub declare: Option<String>,
    /// Stack (`serveur/stack`) dont l'icône sert de logo par défaut.
    pub stack: Option<String>,
    pub observe: bool,
}

/// Image source retenue pour un client : octets (déjà vérifiés : signature, taille) et libellé de la source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceLogo {
    pub octets: Vec<u8>,
    pub source: String,
}

/// PNG prêt à publier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PngLogo {
    pub octets: Vec<u8>,
    pub largeur: u32,
    pub hauteur: u32,
}

#[async_trait]
pub trait SourceLogos: Send + Sync {
    /// Clients déclarés dans les `keycloak.yaml` du dépôt.
    async fn cibles(&self) -> Result<Vec<CibleLogo>, String>;
    /// Image source de chaque cible, dans le même ordre : `Ok(None)` : aucune image nulle part ; `Err` : résolution impossible (réseau,
    /// image refusée, Keycloak illisible), l'objet déjà publié est alors conservé.
    async fn resoudre(&self, cibles: &[CibleLogo]) -> Vec<Result<Option<SourceLogo>, String>>;
    /// Classement des clients (système ou non). `Err` : classement inconnu, aucune suppression d'objet n'a lieu pendant ce passage.
    async fn classement(&self) -> Result<Classement, String>;
}

/// Classement des clients par Keycloak (règle `classify`) : qui est système, et quels realms ont été lus sans erreur.
#[derive(Debug, Clone, Default)]
pub struct Classement {
    /// `(realm, clientId)` des clients classés système (lecture seule absolue).
    pub systemes: BTreeSet<(String, String)>,
    /// Realms lus sans erreur : un client absent d'un realm lu n'est pas système, il n'existe plus.
    pub realms_lus: BTreeSet<String>,
}

impl Classement {
    pub fn est_systeme(&self, realm: &str, client_id: &str) -> bool {
        self.systemes
            .contains(&(realm.to_string(), client_id.to_string()))
    }
    /// Le deployer peut supprimer l'objet de cette ligne : jamais pour un client système (marqué auparavant ou classé maintenant), et
    /// seulement si son realm a pu être lu (sinon le classement est inconnu : on ne supprime pas dans le doute).
    fn suppression_permise(&self, e: &EntreeLogo) -> bool {
        !e.systeme
            && !self.est_systeme(&e.realm, &e.client_id)
            && self.realms_lus.contains(&e.realm)
    }
}

pub trait ConvertisseurLogo: Send + Sync {
    fn convertir(&self, source: &[u8]) -> Result<PngLogo, String>;
}

#[async_trait]
pub trait BucketLogos: Send + Sync {
    async fn deposer(&self, cle: &str, png: &[u8]) -> Result<(), String>;
    async fn supprimer(&self, cle: &str) -> Result<(), String>;
}

pub trait LogosStore: Send + Sync {
    fn toutes(&self) -> Result<Vec<EntreeLogo>, AppError>;
    /// Enregistre (ou remplace) la ligne ; `png` : image publiée, gardée pour l'aperçu (`None` : ne touche pas à l'image mémorisée,
    /// `Some(vide)` : l'efface).
    fn enregistrer(&self, entree: &EntreeLogo, png: Option<&[u8]>) -> Result<(), AppError>;
    fn retirer(&self, realm: &str, client_id: &str) -> Result<(), AppError>;
    fn apercu(&self, realm: &str, client_id: &str) -> Result<Option<Vec<u8>>, AppError>;
}

/// Réglage de la fonctionnalité, sans aucun secret.
#[derive(Debug, Clone, Serialize)]
pub struct ReglageLogos {
    pub bucket: String,
    pub region: String,
    pub hote: String,
    pub style_chemin: bool,
    /// `None` : tâche périodique coupée (`DEPLOYER_LOGOS_INTERVAL=0`).
    pub intervalle_secondes: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ResumePassage {
    pub clients: usize,
    pub envoyes: usize,
    pub inchanges: usize,
    pub sans_image: usize,
    pub supprimes: usize,
    pub erreurs: usize,
    pub force: bool,
}

#[derive(Debug, Clone, Default)]
struct Passages {
    dernier: Option<DateTime<Utc>>,
    dernier_resume: Option<ResumePassage>,
    derniere_erreur: Option<String>,
    prochain: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EtatLogos {
    pub actif: bool,
    /// Variables d'environnement absentes qui désactivent la fonctionnalité.
    pub manquantes: Vec<String>,
    pub reglage: Option<ReglageLogos>,
    pub en_cours: bool,
    pub dernier_passage: Option<DateTime<Utc>>,
    pub prochain_passage: Option<DateTime<Utc>>,
    pub dernier_resume: Option<ResumePassage>,
    pub derniere_erreur: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LigneLogo {
    pub realm: String,
    pub client_id: String,
    pub cle: String,
    pub source: Option<String>,
    pub largeur: Option<u32>,
    pub hauteur: Option<u32>,
    pub envoye_le: Option<DateTime<Utc>>,
    pub etat: EtatLogo,
    pub erreur: Option<String>,
    /// Une image est mémorisée : l'aperçu est servi par le deployer.
    pub apercu: bool,
    /// Client absent des déclarations : l'objet sera supprimé au prochain passage.
    pub retire: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum ErreurLogos {
    #[error("la publication des logos est désactivée (variables manquantes : {0})")]
    Desactive(String),
    #[error("un passage est déjà en cours")]
    DejaEnCours,
}

pub struct LogosService {
    manquantes: Vec<String>,
    actif: Option<Actif>,
    store: Arc<dyn LogosStore>,
    clock: Arc<dyn Clock>,
    passages: Mutex<Passages>,
    verrou: tokio::sync::Mutex<()>,
}

struct Actif {
    reglage: ReglageLogos,
    source: Arc<dyn SourceLogos>,
    convertisseur: Arc<dyn ConvertisseurLogo>,
    bucket: Arc<dyn BucketLogos>,
}

impl LogosService {
    /// Fonctionnalité désactivée : `manquantes` dit pourquoi ; aucun passage ne peut avoir lieu.
    pub fn desactive(
        manquantes: Vec<String>,
        store: Arc<dyn LogosStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        LogosService {
            manquantes,
            actif: None,
            store,
            clock,
            passages: Default::default(),
            verrou: Default::default(),
        }
    }

    pub fn actif(
        reglage: ReglageLogos,
        source: Arc<dyn SourceLogos>,
        convertisseur: Arc<dyn ConvertisseurLogo>,
        bucket: Arc<dyn BucketLogos>,
        store: Arc<dyn LogosStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        LogosService {
            manquantes: vec![],
            actif: Some(Actif {
                reglage,
                source,
                convertisseur,
                bucket,
            }),
            store,
            clock,
            passages: Default::default(),
            verrou: Default::default(),
        }
    }

    pub fn est_actif(&self) -> bool {
        self.actif.is_some()
    }

    /// Intervalle de la tâche périodique (`None` : désactivée ou coupée).
    pub fn intervalle(&self) -> Option<Duration> {
        self.actif
            .as_ref()?
            .reglage
            .intervalle_secondes
            .map(Duration::seconds)
    }

    /// Date annoncée du prochain passage (posée par la tâche périodique).
    pub fn annoncer_prochain(&self, quand: Option<DateTime<Utc>>) {
        self.passages.lock().unwrap().prochain = quand;
    }

    pub fn etat(&self) -> EtatLogos {
        let p = self.passages.lock().unwrap().clone();
        EtatLogos {
            actif: self.actif.is_some(),
            manquantes: self.manquantes.clone(),
            reglage: self.actif.as_ref().map(|a| a.reglage.clone()),
            en_cours: self.verrou.try_lock().is_err(),
            dernier_passage: p.dernier,
            prochain_passage: p.prochain,
            dernier_resume: p.dernier_resume,
            derniere_erreur: p.derniere_erreur,
        }
    }

    pub fn liste(&self) -> Result<Vec<LigneLogo>, AppError> {
        let mut v: Vec<LigneLogo> = self
            .store
            .toutes()?
            .into_iter()
            .map(|e| {
                let apercu = self
                    .store
                    .apercu(&e.realm, &e.client_id)
                    .ok()
                    .flatten()
                    .is_some();
                LigneLogo {
                    realm: e.realm,
                    client_id: e.client_id,
                    cle: e.cle,
                    source: e.source,
                    largeur: e.largeur,
                    hauteur: e.hauteur,
                    envoye_le: e.envoye_le,
                    etat: e.etat,
                    erreur: e.erreur,
                    apercu,
                    retire: false,
                }
            })
            .collect();
        v.sort_by(|a, b| {
            (a.realm.to_lowercase(), a.client_id.to_lowercase())
                .cmp(&(b.realm.to_lowercase(), b.client_id.to_lowercase()))
        });
        Ok(v)
    }

    pub fn apercu(&self, realm: &str, client_id: &str) -> Result<Option<Vec<u8>>, AppError> {
        self.store.apercu(realm, client_id)
    }

    /// Un passage complet. `force` : relit, reconvertit et renvoie tout, même sans changement. Jamais deux passages à la fois.
    pub async fn passer(&self, force: bool) -> Result<ResumePassage, ErreurLogos> {
        let Some(actif) = &self.actif else {
            return Err(ErreurLogos::Desactive(self.manquantes.join(", ")));
        };
        let _garde = self
            .verrou
            .try_lock()
            .map_err(|_| ErreurLogos::DejaEnCours)?;
        let (resume, erreur) = self.passage(actif, force).await;
        let mut p = self.passages.lock().unwrap();
        p.dernier = Some(self.clock.now());
        p.dernier_resume = Some(resume.clone());
        p.derniere_erreur = erreur;
        Ok(resume)
    }

    async fn passage(&self, actif: &Actif, force: bool) -> (ResumePassage, Option<String>) {
        let mut resume = ResumePassage {
            force,
            ..Default::default()
        };
        let cibles = match actif.source.cibles().await {
            Ok(c) => c,
            Err(e) => return (resume, Some(format!("clients déclarés illisibles : {e}"))),
        };
        let mut connues = match self.store.toutes() {
            Ok(v) => v,
            Err(e) => return (resume, Some(format!("état mémorisé illisible : {e}"))),
        };
        resume.clients = cibles.len();
        let sources = actif.source.resoudre(&cibles).await;
        let classement = match actif.source.classement().await {
            Ok(c) => Some(c),
            Err(e) => {
                tracing::warn!(
                    "logos : classement des clients illisible, aucune suppression d'objet : {e}"
                );
                None
            }
        };
        let mut presentes = BTreeSet::new();
        for (cible, source) in cibles.iter().zip(sources) {
            presentes.insert((cible.realm.clone(), cible.client_id.clone()));
            let precedent = connues
                .iter()
                .position(|e| e.realm == cible.realm && e.client_id == cible.client_id)
                .map(|i| connues.swap_remove(i));
            self.traiter(
                actif,
                cible,
                source,
                precedent,
                force,
                classement.as_ref(),
                &mut resume,
            )
            .await;
        }
        // clients retirés des déclarations : leur objet n'est supprimé que s'il a été envoyé par le deployer
        for e in connues {
            if presentes.contains(&(e.realm.clone(), e.client_id.clone())) {
                continue;
            }
            if e.systeme
                || classement
                    .as_ref()
                    .is_some_and(|c| c.est_systeme(&e.realm, &e.client_id))
            {
                // client système : l'objet reste, la ligne est oubliée
                tracing::info!(realm = %e.realm, client = %e.client_id, "logos : client système retiré, objet conservé");
                if let Err(er) = self.store.retirer(&e.realm, &e.client_id) {
                    tracing::warn!(erreur = %er, "logos : ligne non retirée");
                }
                continue;
            }
            match self.retirer_objet(actif, &e, classement.as_ref()).await {
                Ok(()) => {
                    resume.supprimes += usize::from(e.envoye_le.is_some());
                    if let Err(er) = self.store.retirer(&e.realm, &e.client_id) {
                        tracing::warn!(erreur = %er, "logos : ligne non retirée");
                    }
                }
                Err(m) => {
                    resume.erreurs += 1;
                    self.noter_erreur(&e, &m);
                }
            }
        }
        (resume, None)
    }

    async fn retirer_objet(
        &self,
        actif: &Actif,
        e: &EntreeLogo,
        classement: Option<&Classement>,
    ) -> Result<(), String> {
        if e.envoye_le.is_some() {
            if !classement.is_some_and(|c| c.suppression_permise(e)) {
                return Err(
                    "suppression reportée : classement du client (système ou non) indisponible"
                        .into(),
                );
            }
            actif.bucket.supprimer(&e.cle).await?;
        }
        Ok(())
    }

    fn noter_erreur(&self, e: &EntreeLogo, message: &str) {
        let mut n = e.clone();
        n.etat = EtatLogo::Erreur;
        n.erreur = Some(message.to_string());
        if let Err(er) = self.store.enregistrer(&n, None) {
            tracing::warn!(erreur = %er, "logos : erreur non mémorisée");
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn traiter(
        &self,
        actif: &Actif,
        cible: &CibleLogo,
        source: Result<Option<SourceLogo>, String>,
        precedent: Option<EntreeLogo>,
        force: bool,
        classement: Option<&Classement>,
        resume: &mut ResumePassage,
    ) {
        // client système : son objet n'est jamais supprimé, même si le logo disparaît
        let systeme = precedent.as_ref().is_some_and(|p| p.systeme)
            || classement.is_some_and(|c| c.est_systeme(&cible.realm, &cible.client_id));
        let precedent = precedent.map(|mut p| {
            p.systeme = systeme;
            p
        });
        let cle = match cle_objet(&cible.realm, &cible.client_id) {
            Ok(c) => c,
            Err(m) => {
                resume.erreurs += 1;
                self.echec(cible, "", precedent, systeme, &m);
                return;
            }
        };
        let source = match source {
            Ok(s) => s,
            Err(m) => {
                resume.erreurs += 1;
                tracing::warn!(realm = %cible.realm, client = %cible.client_id, "logos : source illisible : {m}");
                self.echec(cible, &cle, precedent, systeme, &m);
                return;
            }
        };
        let Some(source) = source else {
            // pas d'image : pas d'objet (jamais d'image de remplacement)
            let mut envoye_le = None;
            if let Some(p) = precedent.as_ref().filter(|p| p.envoye_le.is_some()) {
                if systeme {
                    envoye_le = p.envoye_le; // l'objet reste dans le bucket
                } else if !classement.is_some_and(|c| c.suppression_permise(p)) {
                    resume.erreurs += 1;
                    self.echec(
                        cible,
                        &cle,
                        precedent,
                        systeme,
                        "suppression reportée : classement du client (système ou non) indisponible",
                    );
                    return;
                } else if let Err(m) = actif.bucket.supprimer(&p.cle).await {
                    resume.erreurs += 1;
                    self.echec(cible, &cle, precedent, systeme, &m);
                    return;
                } else {
                    resume.supprimes += 1;
                }
            }
            if precedent
                .as_ref()
                .is_some_and(|p| p.etat == EtatLogo::SansImage && p.envoye_le == envoye_le)
                && !force
            {
                resume.sans_image += 1;
                return;
            }
            resume.sans_image += 1;
            let e = EntreeLogo {
                realm: cible.realm.clone(),
                client_id: cible.client_id.clone(),
                cle,
                empreinte: None,
                largeur: None,
                hauteur: None,
                source: None,
                envoye_le,
                erreur: None,
                etat: EtatLogo::SansImage,
                systeme,
            };
            self.memoriser(&e, Some(&[]));
            return;
        };
        let empreinte = empreinte(&source.octets);
        if !a_envoyer(precedent.as_ref(), &empreinte, &source.source, force) {
            resume.inchanges += 1;
            return;
        }
        let convertisseur = actif.convertisseur.clone();
        let octets = source.octets.clone();
        let png = match tokio::task::spawn_blocking(move || convertisseur.convertir(&octets)).await
        {
            Ok(Ok(p)) => p,
            Ok(Err(m)) => {
                resume.erreurs += 1;
                self.echec(
                    cible,
                    &cle,
                    precedent,
                    systeme,
                    &format!("conversion en PNG : {m}"),
                );
                return;
            }
            Err(_) => {
                resume.erreurs += 1;
                self.echec(
                    cible,
                    &cle,
                    precedent,
                    systeme,
                    "conversion en PNG interrompue",
                );
                return;
            }
        };
        if let Err(m) = actif.bucket.deposer(&cle, &png.octets).await {
            resume.erreurs += 1;
            self.echec(cible, &cle, precedent, systeme, &format!("envoi S3 : {m}"));
            return;
        }
        resume.envoyes += 1;
        let e = EntreeLogo {
            realm: cible.realm.clone(),
            client_id: cible.client_id.clone(),
            cle,
            empreinte: Some(empreinte),
            largeur: Some(png.largeur),
            hauteur: Some(png.hauteur),
            source: Some(source.source),
            envoye_le: Some(self.clock.now()),
            erreur: None,
            etat: EtatLogo::AJour,
            systeme,
        };
        self.memoriser(&e, Some(&png.octets));
    }

    fn memoriser(&self, e: &EntreeLogo, png: Option<&[u8]>) {
        if let Err(er) = self.store.enregistrer(e, png) {
            tracing::warn!(erreur = %er, "logos : état non mémorisé");
        }
    }

    /// Échec pour un client : l'objet et l'image déjà publiés restent, l'erreur est notée, nouvel essai au passage suivant.
    fn echec(
        &self,
        cible: &CibleLogo,
        cle: &str,
        precedent: Option<EntreeLogo>,
        systeme: bool,
        message: &str,
    ) {
        let mut e = precedent.unwrap_or_else(|| EntreeLogo {
            realm: cible.realm.clone(),
            client_id: cible.client_id.clone(),
            cle: cle.to_string(),
            empreinte: None,
            largeur: None,
            hauteur: None,
            source: None,
            envoye_le: None,
            erreur: None,
            etat: EtatLogo::Erreur,
            systeme,
        });
        if e.cle.is_empty() {
            e.cle = cle.to_string();
        }
        e.etat = EtatLogo::Erreur;
        e.erreur = Some(message.to_string());
        self.memoriser(&e, None);
    }
}

pub fn empreinte(octets: &[u8]) -> String {
    Sha256::digest(octets)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    struct Horloge;
    impl Clock for Horloge {
        fn now(&self) -> DateTime<Utc> {
            DateTime::from_timestamp(1_800_000_000, 0).unwrap()
        }
    }

    type Lignes = BTreeMap<(String, String), (EntreeLogo, Vec<u8>)>;
    #[derive(Default)]
    struct Memoire(Mutex<Lignes>);
    impl LogosStore for Memoire {
        fn toutes(&self) -> Result<Vec<EntreeLogo>, AppError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .values()
                .map(|(e, _)| e.clone())
                .collect())
        }
        fn enregistrer(&self, e: &EntreeLogo, png: Option<&[u8]>) -> Result<(), AppError> {
            let mut m = self.0.lock().unwrap();
            let k = (e.realm.clone(), e.client_id.clone());
            let ancien = m.get(&k).map(|(_, p)| p.clone()).unwrap_or_default();
            m.insert(k, (e.clone(), png.map(|p| p.to_vec()).unwrap_or(ancien)));
            Ok(())
        }
        fn retirer(&self, r: &str, c: &str) -> Result<(), AppError> {
            self.0.lock().unwrap().remove(&(r.into(), c.into()));
            Ok(())
        }
        fn apercu(&self, r: &str, c: &str) -> Result<Option<Vec<u8>>, AppError> {
            Ok(self
                .0
                .lock()
                .unwrap()
                .get(&(r.into(), c.into()))
                .map(|(_, p)| p.clone())
                .filter(|p| !p.is_empty()))
        }
    }

    #[derive(Default)]
    struct Faux {
        cibles: Mutex<Vec<CibleLogo>>,
        sources: Mutex<BTreeMap<String, Result<Option<SourceLogo>, String>>>,
        /// `None` : classement indisponible.
        classement: Mutex<Option<Classement>>,
    }
    #[async_trait]
    impl SourceLogos for Faux {
        async fn cibles(&self) -> Result<Vec<CibleLogo>, String> {
            Ok(self.cibles.lock().unwrap().clone())
        }
        async fn resoudre(&self, cibles: &[CibleLogo]) -> Vec<Result<Option<SourceLogo>, String>> {
            let s = self.sources.lock().unwrap();
            cibles
                .iter()
                .map(|c| s.get(&c.client_id).cloned().unwrap_or(Ok(None)))
                .collect()
        }
        async fn classement(&self) -> Result<Classement, String> {
            self.classement
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| "classement indisponible".to_string())
        }
    }

    struct Conv;
    impl ConvertisseurLogo for Conv {
        fn convertir(&self, s: &[u8]) -> Result<PngLogo, String> {
            if s == b"casse" {
                return Err("illisible".into());
            }
            Ok(PngLogo {
                octets: [b"png:".as_slice(), s].concat(),
                largeur: 8,
                hauteur: 8,
            })
        }
    }

    #[derive(Default)]
    struct Seau {
        objets: Mutex<BTreeMap<String, Vec<u8>>>,
        panne: Mutex<bool>,
        journal: Mutex<Vec<String>>,
    }
    #[async_trait]
    impl BucketLogos for Seau {
        async fn deposer(&self, cle: &str, png: &[u8]) -> Result<(), String> {
            self.journal.lock().unwrap().push(format!("put {cle}"));
            if *self.panne.lock().unwrap() {
                return Err("S3 indisponible".into());
            }
            self.objets.lock().unwrap().insert(cle.into(), png.to_vec());
            Ok(())
        }
        async fn supprimer(&self, cle: &str) -> Result<(), String> {
            self.journal.lock().unwrap().push(format!("delete {cle}"));
            if *self.panne.lock().unwrap() {
                return Err("S3 indisponible".into());
            }
            self.objets.lock().unwrap().remove(cle);
            Ok(())
        }
    }

    fn cible(client: &str) -> CibleLogo {
        CibleLogo {
            realm: "Silvain.Eu".into(),
            client_id: client.into(),
            declare: None,
            stack: None,
            observe: false,
        }
    }
    fn img(o: &[u8], s: &str) -> Result<Option<SourceLogo>, String> {
        Ok(Some(SourceLogo {
            octets: o.to_vec(),
            source: s.into(),
        }))
    }

    struct Banc {
        svc: LogosService,
        faux: Arc<Faux>,
        seau: Arc<Seau>,
        store: Arc<Memoire>,
    }
    fn banc() -> Banc {
        let (faux, seau, store) = (
            Arc::new(Faux::default()),
            Arc::new(Seau::default()),
            Arc::new(Memoire::default()),
        );
        *faux.classement.lock().unwrap() = Some(Classement {
            systemes: BTreeSet::from([("Silvain.Eu".to_string(), "sys".to_string())]),
            realms_lus: BTreeSet::from(["Silvain.Eu".to_string()]),
        });
        let svc = LogosService::actif(
            ReglageLogos {
                bucket: "keycloak-icon".into(),
                region: "garage".into(),
                hote: "s3.exemple.eu".into(),
                style_chemin: true,
                intervalle_secondes: Some(3600),
            },
            faux.clone(),
            Arc::new(Conv),
            seau.clone(),
            store.clone(),
            Arc::new(Horloge),
        );
        Banc {
            svc,
            faux,
            seau,
            store,
        }
    }

    #[tokio::test]
    async fn envoie_une_fois_puis_seulement_ce_qui_change() {
        let b = banc();
        *b.faux.cibles.lock().unwrap() = vec![cible("a"), cible("b")];
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A1", "stack:x"));
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("b".into(), img(b"B1", "stack:y"));
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!((r.envoyes, r.inchanges), (2, 0));
        assert!(b
            .seau
            .objets
            .lock()
            .unwrap()
            .contains_key("Silvain.Eu/a.png"));
        // rien n'a changé : aucun appel S3
        b.seau.journal.lock().unwrap().clear();
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!((r.envoyes, r.inchanges), (0, 2));
        assert!(b.seau.journal.lock().unwrap().is_empty());
        // image de « a » changée, source de « b » changée (mêmes octets)
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A2", "stack:x"));
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("b".into(), img(b"B1", "selfhst:y"));
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!(r.envoyes, 2);
        // forcé : tout est renvoyé sans changement
        let r = b.svc.passer(true).await.unwrap();
        assert_eq!((r.envoyes, r.inchanges), (2, 0));
        assert!(r.force);
        let l = b.svc.liste().unwrap();
        assert_eq!(l.len(), 2);
        assert!(l
            .iter()
            .all(|x| x.etat == EtatLogo::AJour && x.apercu && x.largeur == Some(8)));
    }

    #[tokio::test]
    async fn echec_garde_l_objet_continue_et_reessaie() {
        let b = banc();
        *b.faux.cibles.lock().unwrap() = vec![cible("a"), cible("b"), cible("c")];
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A1", "s"));
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("b".into(), img(b"B1", "s"));
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("c".into(), img(b"casse", "s"));
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!((r.envoyes, r.erreurs), (2, 1));
        let l = b.svc.liste().unwrap();
        let c = l.iter().find(|x| x.client_id == "c").unwrap();
        assert_eq!(c.etat, EtatLogo::Erreur);
        assert!(c.erreur.as_deref().unwrap().contains("conversion"));
        // S3 en panne : l'objet publié de « a » reste, l'erreur est notée
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A2", "s"));
        *b.seau.panne.lock().unwrap() = true;
        b.svc.passer(false).await.unwrap();
        assert_eq!(b.seau.objets.lock().unwrap()["Silvain.Eu/a.png"], b"png:A1");
        let a = b
            .svc
            .liste()
            .unwrap()
            .into_iter()
            .find(|x| x.client_id == "a")
            .unwrap();
        assert_eq!(a.etat, EtatLogo::Erreur);
        assert!(a.envoye_le.is_some(), "l'envoi précédent reste connu");
        // retour à la normale : l'envoi est retenté sans changement de source
        *b.seau.panne.lock().unwrap() = false;
        let r = b.svc.passer(false).await.unwrap();
        assert!(r.envoyes >= 1);
        assert_eq!(b.seau.objets.lock().unwrap()["Silvain.Eu/a.png"], b"png:A2");
    }

    #[tokio::test]
    async fn source_illisible_conserve_l_objet() {
        let b = banc();
        *b.faux.cibles.lock().unwrap() = vec![cible("a")];
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A1", "s"));
        b.svc.passer(false).await.unwrap();
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), Err("logo injoignable".into()));
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!(r.erreurs, 1);
        assert!(b
            .seau
            .objets
            .lock()
            .unwrap()
            .contains_key("Silvain.Eu/a.png"));
    }

    #[tokio::test]
    async fn pas_d_image_pas_d_objet_et_retrait_supprime_seulement_nos_envois() {
        let b = banc();
        *b.faux.cibles.lock().unwrap() = vec![cible("a"), cible("b")];
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A1", "s"));
        // « b » n'a aucune image
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!((r.envoyes, r.sans_image), (1, 1));
        assert_eq!(b.seau.objets.lock().unwrap().len(), 1);
        assert_eq!(
            b.svc
                .liste()
                .unwrap()
                .iter()
                .find(|x| x.client_id == "b")
                .unwrap()
                .etat,
            EtatLogo::SansImage
        );
        // un objet étranger au deployer (aucune ligne d'envoi) n'est jamais supprimé
        b.seau
            .objets
            .lock()
            .unwrap()
            .insert("Silvain.Eu/etranger.png".into(), vec![1]);
        // le logo de « a » disparaît : l'objet envoyé par le deployer est supprimé
        b.faux.sources.lock().unwrap().insert("a".into(), Ok(None));
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!(r.supprimes, 1);
        assert!(!b
            .seau
            .objets
            .lock()
            .unwrap()
            .contains_key("Silvain.Eu/a.png"));
        // le client « a » est retiré des déclarations
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A1", "s"));
        b.svc.passer(false).await.unwrap();
        *b.faux.cibles.lock().unwrap() = vec![cible("b")];
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!(r.supprimes, 1);
        assert!(b
            .seau
            .objets
            .lock()
            .unwrap()
            .contains_key("Silvain.Eu/etranger.png"));
        assert_eq!(b.svc.liste().unwrap().len(), 1);
        // une ligne sans preuve d'envoi ne déclenche aucune suppression
        b.seau.journal.lock().unwrap().clear();
        *b.faux.cibles.lock().unwrap() = vec![];
        b.svc.passer(false).await.unwrap();
        assert!(b.seau.journal.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn jamais_de_suppression_pour_un_client_systeme() {
        let b = banc();
        *b.faux.cibles.lock().unwrap() = vec![cible("sys"), cible("sys2")];
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("sys".into(), img(b"S", "s"));
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("sys2".into(), img(b"S2", "s"));
        b.svc.passer(false).await.unwrap();
        assert_eq!(b.seau.objets.lock().unwrap().len(), 2);
        // le logo du client système disparaît : l'objet reste, la ligne garde sa date d'envoi
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("sys".into(), Ok(None));
        b.seau.journal.lock().unwrap().clear();
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!((r.supprimes, r.erreurs), (0, 0));
        assert!(b
            .seau
            .objets
            .lock()
            .unwrap()
            .contains_key("Silvain.Eu/sys.png"));
        assert!(!b
            .seau
            .journal
            .lock()
            .unwrap()
            .iter()
            .any(|j| j.starts_with("delete")));
        let l = b.svc.liste().unwrap();
        let sys = l.iter().find(|x| x.client_id == "sys").unwrap();
        assert!(sys.envoye_le.is_some() && sys.etat == EtatLogo::SansImage);
        // le client est retiré des déclarations, puis plus classé système : le drapeau mémorisé suffit, aucun DELETE
        *b.faux.cibles.lock().unwrap() = vec![];
        *b.faux.classement.lock().unwrap() = Some(Classement {
            systemes: BTreeSet::new(),
            realms_lus: BTreeSet::from(["Silvain.Eu".to_string()]),
        });
        b.svc.passer(false).await.unwrap();
        assert!(
            b.seau
                .objets
                .lock()
                .unwrap()
                .contains_key("Silvain.Eu/sys.png"),
            "objet système conservé"
        );
        // « sys2 » n'a jamais été système : son objet est supprimé, seul le DELETE de « sys2 » a lieu
        assert!(!b
            .seau
            .objets
            .lock()
            .unwrap()
            .contains_key("Silvain.Eu/sys2.png"));
        assert_eq!(
            b.seau
                .journal
                .lock()
                .unwrap()
                .iter()
                .filter(|j| j.starts_with("delete"))
                .collect::<Vec<_>>(),
            ["delete Silvain.Eu/sys2.png"]
        );
    }

    #[tokio::test]
    async fn classement_indisponible_ou_realm_non_lu_aucune_suppression() {
        let b = banc();
        *b.faux.cibles.lock().unwrap() = vec![cible("a")];
        b.faux
            .sources
            .lock()
            .unwrap()
            .insert("a".into(), img(b"A", "s"));
        b.svc.passer(false).await.unwrap();
        *b.faux.classement.lock().unwrap() = None;
        b.faux.sources.lock().unwrap().insert("a".into(), Ok(None));
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!((r.supprimes, r.erreurs), (0, 1));
        *b.faux.cibles.lock().unwrap() = vec![];
        b.svc.passer(false).await.unwrap();
        assert!(b
            .seau
            .objets
            .lock()
            .unwrap()
            .contains_key("Silvain.Eu/a.png"));
        // classement rétabli : la suppression a lieu
        *b.faux.classement.lock().unwrap() = Some(Classement {
            systemes: BTreeSet::new(),
            realms_lus: BTreeSet::from(["Silvain.Eu".to_string()]),
        });
        let r = b.svc.passer(false).await.unwrap();
        assert_eq!(r.supprimes, 1);
        assert!(b.seau.objets.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn desactive_aucun_appel_et_dit_pourquoi() {
        let store = Arc::new(Memoire::default());
        let svc = LogosService::desactive(
            vec!["DEPLOYER_LOGOS_S3_BUCKET".into()],
            store,
            Arc::new(Horloge),
        );
        let e = svc.etat();
        assert!(!e.actif && e.reglage.is_none() && e.manquantes == ["DEPLOYER_LOGOS_S3_BUCKET"]);
        assert!(svc.intervalle().is_none());
        assert!(
            matches!(svc.passer(true).await, Err(ErreurLogos::Desactive(m)) if m.contains("BUCKET"))
        );
    }

    #[tokio::test]
    async fn pas_de_double_passage() {
        let b = banc();
        let _g = b.svc.verrou.try_lock().unwrap();
        assert!(b.svc.etat().en_cours);
        assert!(matches!(
            b.svc.passer(false).await,
            Err(ErreurLogos::DejaEnCours)
        ));
        let _ = &b.store;
    }
}
