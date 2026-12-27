use super::ports::*;
use crate::ports::{Clock, InfraRepo};
use deployer_domain::confirmations::unified_diff;
use deployer_domain::keycloak::{
    a_adopter, a_creer, a_supprimer, cibles, entree_minimale, planifier, realm_valide, reprendre,
    souhaite, valeur_information, valider_depot, Action, ClientASupprimer, ClientDecl,
    ClientObserve, LignePlan, LigneRapport, Niveau, NouvelleEntree, Origine, Plan, Secret,
    StackFile, VariableCible,
};
use deployer_domain::keycloak::{
    classify, Classe, Declarations, Inventaire, InventaireRealm, LigneClient, Mode, Protections,
};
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
    #[error("client déjà déclaré dans le DÉPÔT ({0}) : modifier ce fichier (ou le retirer) plutôt que d'en ajouter une seconde déclaration")]
    DejaDeclare(String),
    #[error("client déjà au BROUILLON dans {fichier} (ajouté par {par} le {le}) : retirez ce brouillon (bouton « Retirer le brouillon » ou page de validation du brouillon) puis recommencez")]
    DejaAuBrouillon {
        fichier: String,
        par: String,
        le: String,
    },
    #[error("{0}")]
    FichierNonModifiable(String),
    #[error("l'écriture exige DEPLOYER_KEYCLOAK_MODE=ecriture (mode lecture par défaut)")]
    ModeNonEcriture,
    #[error("aucun plan avec cette empreinte : recalculez le plan")]
    PlanAbsent,
    #[error("le plan a expiré (15 minutes) : recalculez-le")]
    PlanExpire,
    #[error("ce plan a déjà été appliqué")]
    PlanDejaApplique,
    #[error("le dépôt ou Keycloak ont changé depuis le plan : le nouveau plan est disponible, relisez-le")]
    PlanPerime,
    #[error("{n} changements dépassent le seuil de {seuil} : confirmation forte requise")]
    ConfirmationRequise { n: usize, seuil: usize },
    #[error("sélection invalide : {0}")]
    SelectionInvalide(String),
    #[error("confirmation insuffisante : {0}")]
    ConfirmationInsuffisante(String),
    #[error(
        "confirmation trop rapide : attendez encore {0} s après l'ouverture de l'étape finale"
    )]
    ConfirmationTropTot(u64),
    #[error("suppression refusée : {0}")]
    SuppressionRefusee(String),
    #[error("{deja} écriture(s) sur 24 h + {n} dépassent le plafond de {plafond} : confirmation forte requise")]
    PlafondJournalier {
        deja: usize,
        n: usize,
        plafond: usize,
    },
    #[error("écriture interrompue après {} changement(s) ; échec : {echec}", .fait.len())]
    EcritureEchouee { fait: Vec<String>, echec: String },
    #[error("configuration invalide : {}", .0.join(" ; "))]
    Invalide(Vec<String>),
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
            LienError::DejaDeclare(_) => "deja_declare",
            LienError::DejaAuBrouillon { .. } => "deja_au_brouillon",
            LienError::Invalide(_) => "configuration_invalide",
            LienError::ModeNonEcriture => "mode_ecriture_requis",
            LienError::PlanAbsent => "plan_absent",
            LienError::PlanExpire => "plan_expire",
            LienError::PlanDejaApplique => "plan_deja_applique",
            LienError::PlanPerime => "plan_perime",
            LienError::ConfirmationRequise { .. } => "confirmation_requise",
            LienError::PlafondJournalier { .. } => "plafond_journalier",
            LienError::SelectionInvalide(_) => "selection_invalide",
            LienError::ConfirmationInsuffisante(_) => "confirmation_insuffisante",
            LienError::ConfirmationTropTot(_) => "confirmation_trop_tot",
            LienError::SuppressionRefusee(_) => "suppression_refusee",
            LienError::EcritureEchouee { .. } => "ecriture_echouee",
            LienError::FichierNonModifiable(_) => "fichier_non_modifiable",
            LienError::Keycloak(_) => "keycloak_indisponible",
            LienError::Interne(_) => "erreur_interne",
        }
    }
    pub fn status(&self) -> u16 {
        match self {
            LienError::ModeOff
            | LienError::DejaGere
            | LienError::AExaminer(_)
            | LienError::DejaDeclare(_)
            | LienError::DejaAuBrouillon { .. }
            | LienError::Invalide(_)
            | LienError::ModeNonEcriture
            | LienError::PlanAbsent
            | LienError::PlanExpire
            | LienError::PlanDejaApplique
            | LienError::PlanPerime
            | LienError::ConfirmationRequise { .. }
            | LienError::PlafondJournalier { .. }
            | LienError::ConfirmationInsuffisante(_)
            | LienError::ConfirmationTropTot(_)
            | LienError::SuppressionRefusee(_)
            | LienError::FichierNonModifiable(_) => 409,
            LienError::SelectionInvalide(_) => 400,
            LienError::RealmNonCouvert(_) | LienError::RessourceInconnue(_) => 422,
            LienError::ClientIntrouvable(_) => 404,
            LienError::Systeme(_) => 403,
            LienError::Keycloak(_) | LienError::EcritureEchouee { .. } => 502,
            LienError::Interne(_) => 500,
        }
    }
}

pub struct KeycloakService {
    pub mode: Mode,
    reader: Arc<dyn KeycloakReader>,
    config: Arc<dyn ConfigSource>,
    repo: Arc<dyn InfraRepo>,
    clock: Arc<dyn Clock>,
    acces_supplementaires: Vec<String>,
    dernier: Mutex<Option<Inventaire>>,
    plan: Mutex<Option<Plan>>,
    /// Empreinte du dernier plan appliqué : un plan ne s'applique qu'une fois.
    applique: Mutex<Option<String>>,
    ecriture: Option<(Arc<dyn KeycloakWriter>, Arc<dyn AuditStore>)>,
    injection: Option<(Arc<dyn KeycloakSecrets>, Arc<dyn CoolifyVariables>)>,
    plans: Option<Arc<dyn PlanStore>>,
    /// Délai de base entre deux essais d'écriture d'une variable (croissant) ; nul dans les tests.
    pub delai_reprise: std::time::Duration,
    /// Délai minimal entre l'ouverture de l'étape finale d'une suppression et son exécution (non contournable : vérifié ici).
    pub delai_suppression: std::time::Duration,
    /// Ouvertures de l'étape finale d'une suppression : `realm/client_id` → instant de l'ouverture.
    ouvertures: Mutex<std::collections::HashMap<String, (std::time::Instant, String)>>,
    /// Liens en attente dans le brouillon (`realm/client_id`) : un client en brouillon de lien n'est pas supprimable. Posé après coup.
    brouillons: Mutex<Option<FournisseurBrouillons>>,
}

/// Lecture des liens en attente dans le brouillon (`realm/client_id`).
pub type FournisseurBrouillons = std::sync::Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// Durée de validité d'une ouverture de l'étape finale de suppression.
const OUVERTURE_VALIDE: std::time::Duration = std::time::Duration::from_secs(15 * 60);

/// Confirmation forte d'une suppression : tout est revérifié côté serveur (jamais confiance à l'interface).
#[derive(Debug, Clone, Default)]
pub struct ConfirmationSuppression {
    pub client_id: String,
    pub realm: String,
    /// Case « je comprends que c'est irréversible » cochée.
    pub comprend: bool,
}

/// Impact d'une suppression, calculé à l'ouverture de l'étape finale (aucun secret).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct ImpactSuppression {
    pub realm: String,
    pub client_id: String,
    pub nom: Option<String>,
    pub actif: bool,
    pub redirections: Vec<String>,
    pub fiche: FicheClient,
    /// Variables d'environnement Coolify encore liées à ce client (état connu, sans valeur).
    pub variables: Vec<String>,
    pub delai_minimal_s: u64,
    pub valide_minutes: u64,
}

impl KeycloakService {
    pub fn new(
        mode: Mode,
        reader: Arc<dyn KeycloakReader>,
        config: Arc<dyn ConfigSource>,
        repo: Arc<dyn InfraRepo>,
        clock: Arc<dyn Clock>,
        acces_supplementaires: Vec<String>,
    ) -> Self {
        KeycloakService {
            mode,
            reader,
            config,
            repo,
            clock,
            acces_supplementaires,
            dernier: Mutex::new(None),
            plan: Mutex::new(None),
            applique: Mutex::new(None),
            ecriture: None,
            injection: None,
            plans: None,
            delai_reprise: std::time::Duration::from_secs(2),
            delai_suppression: std::time::Duration::from_secs(5),
            ouvertures: Mutex::new(std::collections::HashMap::new()),
            brouillons: Mutex::new(None),
        }
    }

    /// Monte l'écriture (étape 4) : port d'écriture et audit. Sans cet appel, `appliquer` refuse toujours.
    pub fn avec_ecriture(
        mut self,
        writer: Arc<dyn KeycloakWriter>,
        audit: Arc<dyn AuditStore>,
    ) -> Self {
        self.ecriture = Some((writer, audit));
        self
    }

    /// Persiste le dernier plan : relu au démarrage (un plan expiré reste expiré), l'état « déjà appliqué » est conservé.
    pub fn avec_persistance(self, store: Arc<dyn PlanStore>) -> Self {
        if let Ok(Some((plan, applique))) = store.charger() {
            *self.plan.lock().unwrap() = Some(plan);
            *self.applique.lock().unwrap() = applique;
        }
        Self {
            plans: Some(store),
            ..self
        }
    }

    fn garder_plan(&self, plan: &Plan) {
        *self.plan.lock().unwrap() = Some(plan.clone());
        if let Some(s) = &self.plans {
            if let Err(e) = s.enregistrer(plan) {
                tracing::warn!(error = %e, "plan Keycloak non persisté");
            }
        }
    }

    /// Monte l'injection des variables (étape 5) : lecture du secret d'un client géré et écriture dans les ressources Coolify.
    pub fn avec_injection(
        mut self,
        secrets: Arc<dyn KeycloakSecrets>,
        coolify: Arc<dyn CoolifyVariables>,
    ) -> Self {
        self.injection = Some((secrets, coolify));
        self
    }

    /// Dernier inventaire lu dans ce processus (aucune lecture de Keycloak).
    pub fn dernier(&self) -> Option<Inventaire> {
        self.dernier.lock().unwrap().clone()
    }

    /// Liens déduits des `keycloak.yaml` du dépôt (clone existant), avec les problèmes de lecture éventuels.
    pub async fn liens(&self) -> (Vec<Lien>, Vec<StackDeclaration>, Vec<String>) {
        let cfg = self.config.load().await;
        (liens_de(&cfg.stacks), cfg.stacks, cfg.problemes)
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
                let ressource = ressource_de(&s.fichier, c);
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
        let protections = match self.reader.url_keycloak() {
            Some(u) => protections.avec_url_keycloak(&u),
            None => protections,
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
                        .and_then(|l| l.ressource.clone())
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
        let liens = liens_de(&cfg.stacks);
        let mut realms = vec![];
        if self.reader.url_keycloak().is_none() {
            problemes.push("KEYCLOAK_BASE_URL absente : la règle « un client dont une URL pointe vers Keycloak est système » n'est pas appliquée".into());
        }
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

    /// Dernier plan calculé (expiré ou non : l'appelant vérifie `expire`).
    pub fn dernier_plan(&self) -> Option<Plan> {
        self.plan.lock().unwrap().clone()
    }

    /// Plan **sans écriture** : valide les fichiers du clone (mêmes règles que `valider-keycloak`), lit les clients de chaque realm
    /// concerné et calcule ce qui serait créé, mis à jour, refusé ou en attente d'adoption. Un fichier invalide ou un realm
    /// illisible n'est jamais contourné : erreur (validation) ou ligne refusée (realm).
    pub async fn planifier(&self) -> Result<Plan, LienError> {
        let c = self.calculer().await?;
        self.garder_plan(&c.plan);
        Ok(c.plan)
    }

    /// Dérive entre le dépôt et Keycloak : lignes du plan qui écriraient ou demanderaient une adoption. Lecture seule ; ne remplace pas le
    /// plan mémorisé (celui que l'on s'apprête peut-être à appliquer).
    pub async fn derive(&self) -> Result<Vec<LignePlan>, LienError> {
        let c = self.calculer().await?;
        Ok(c.plan
            .lignes
            .into_iter()
            .filter(|l| {
                matches!(
                    l.action,
                    Action::Creer | Action::MettreAJour | Action::AdoptionRequise
                )
            })
            .collect())
    }

    async fn calculer(&self) -> Result<Calcul, LienError> {
        if self.mode == Mode::Off {
            return Err(LienError::ModeOff);
        }
        let (cfg, _, prot, mut problemes) = self.contexte().await;
        let Some(central) = &cfg.central else {
            return Err(LienError::Interne(
                "fichier central keycloak.yaml absent ou invalide".into(),
            ));
        };
        let catalogue: BTreeSet<String> = self
            .repo
            .catalog()
            .await
            .map_err(|e| LienError::Interne(e.to_string()))?
            .nodes
            .keys()
            .cloned()
            .collect();
        let fichiers: Vec<(String, StackFile)> = cfg
            .stacks
            .iter()
            .map(|s| (s.fichier.clone(), s.contenu.clone()))
            .collect();
        for p in valider_depot(central, &fichiers, Some(&catalogue)) {
            if p.niveau == Niveau::Erreur {
                problemes.push(format!("{} : {}", p.fichier, p.message));
            }
        }
        if !problemes.is_empty() {
            return Err(LienError::Invalide(problemes));
        }
        let gerees: Vec<(String, ClientDecl)> = cfg
            .stacks
            .iter()
            .flat_map(|s| {
                s.contenu
                    .clients
                    .iter()
                    .filter(|c| !c.observe())
                    .map(|c| (s.fichier.clone(), c.clone()))
            })
            .collect();
        let mut observes = std::collections::BTreeMap::new();
        for r in gerees
            .iter()
            .map(|(_, c)| c.realm.clone())
            .collect::<BTreeSet<_>>()
        {
            if let Ok(mut clients) = self.reader.clients(&r).await {
                // rôles des clients gérés qui déclarent une section `roles` (lecture seule) ; illisibles : non comparés
                for (_, d) in gerees
                    .iter()
                    .filter(|(_, d)| d.realm == r && d.roles.is_some())
                {
                    if let Some(c) = clients.iter_mut().find(|c| c.client_id == d.client_id) {
                        c.roles = self.reader.roles(&r, &c.uuid).await.ok().flatten();
                    }
                }
                observes.insert(r, clients);
            }
        }
        let plan = planifier(&gerees, &observes, &prot, self.clock.now());
        Ok(Calcul {
            plan,
            gerees,
            prot,
            seuil: central.validation_supplementaire.clients_modifies_plus_de as usize,
            par_jour: central.validation_supplementaire.ecritures_par_jour as usize,
        })
    }

    /// Applique **un plan précis** (étape 4). Refus par défaut : mode `ecriture` requis, plan connu, non expiré, jamais appliqué, et
    /// **identique** à celui recalculé à l'instant (le dépôt ou Keycloak n'ont pas bougé) ; au-delà du seuil, confirmation forte.
    /// Avant chaque écriture, le client est relu et reclassé (TOCTOU) ; chaque tentative et chaque résultat entrent dans l'audit
    /// chaîné. Le premier échec arrête l'application et le dit : rien n'est retenté en silence.
    pub async fn appliquer(
        &self,
        empreinte: &str,
        confirmation_forte: bool,
        acteur: &str,
        role: &str,
    ) -> Result<Vec<String>, LienError> {
        self.appliquer_selection(empreinte, None, confirmation_forte, acteur, role)
            .await
    }

    /// Application **sélective** : `selection` = identifiants de lignes (`realm/client_id`) cochés. Le plan complet reste identifié par
    /// son empreinte (recalculée et comparée) ; seules les lignes choisies sont écrites ; une ligne inconnue, refusée, conforme ou sans
    /// écriture (adoption) est un `400`. Les seuils (changements, plafond journalier) comptent les lignes choisies ; l'audit garde le
    /// plan, les lignes choisies **et** les lignes non choisies. Après une application partielle, le plan est recalculé et mémorisé :
    /// il ne contient plus que les lignes restantes.
    pub async fn appliquer_selection(
        &self,
        empreinte: &str,
        selection: Option<&[String]>,
        confirmation_forte: bool,
        acteur: &str,
        role: &str,
    ) -> Result<Vec<String>, LienError> {
        if self.mode != Mode::Ecriture {
            return Err(LienError::ModeNonEcriture);
        }
        let Some((writer, audit)) = &self.ecriture else {
            return Err(LienError::ModeNonEcriture);
        };
        if self.applique.lock().unwrap().as_deref() == Some(empreinte) {
            return Err(LienError::PlanDejaApplique);
        }
        let connu = self
            .dernier_plan()
            .filter(|p| p.empreinte == empreinte)
            .ok_or(LienError::PlanAbsent)?;
        if connu.expire(self.clock.now()) {
            return Err(LienError::PlanExpire);
        }
        let frais = self.calculer().await?;
        if frais.plan.empreinte != empreinte {
            self.garder_plan(&frais.plan);
            return Err(LienError::PlanPerime);
        }
        let ecrivables: Vec<String> = frais
            .plan
            .lignes
            .iter()
            .filter(|l| matches!(l.action, Action::Creer | Action::MettreAJour))
            .map(|l| format!("{}/{}", l.realm, l.client_id))
            .collect();
        let choisies: Vec<String> = match selection {
            None => ecrivables.clone(),
            Some(sel) => {
                let mut v: Vec<String> = vec![];
                for id in sel {
                    if !ecrivables.contains(id) {
                        let why = match frais.plan.lignes.iter().find(|l| &l.cle() == id) {
                            None => "ligne inconnue",
                            Some(l) if l.action == Action::SupprimerRole => "suppression de rôle : action destructive réservée à la pipeline administrateur dédiée, jamais appliquée par le plan ordinaire",
                            Some(_) => "ligne non applicable (refusée, conforme ou adoption : utilisez l'assistant d'adoption)",
                        };
                        return Err(LienError::SelectionInvalide(format!("{id} : {why}")));
                    }
                    if !v.contains(id) {
                        v.push(id.clone());
                    }
                }
                if v.is_empty() {
                    return Err(LienError::SelectionInvalide(
                        "aucune ligne sélectionnée".into(),
                    ));
                }
                v
            }
        };
        let n = choisies.len();
        let non_choisies: Vec<&String> = ecrivables
            .iter()
            .filter(|i| !choisies.contains(i))
            .collect();
        if n > frais.seuil && !confirmation_forte {
            return Err(LienError::ConfirmationRequise {
                n,
                seuil: frais.seuil,
            });
        }
        // plafond journalier : une validation supplémentaire, jamais un blocage
        let ecrites = self.ecriture.as_ref().map(|(_, a)| a.clone());
        if let Some(a) = &ecrites {
            let deja = a
                .ecritures_depuis(self.clock.now() - chrono::Duration::hours(24))
                .map_err(|e| LienError::Interne(e.to_string()))?;
            if deja + n > frais.par_jour && !confirmation_forte {
                return Err(LienError::PlafondJournalier {
                    deja,
                    n,
                    plafond: frais.par_jour,
                });
            }
        }
        let interne = |e: crate::AppError| LienError::Interne(e.to_string());
        let note = |action: &str, realm: &str, client: &str, diff: String, resultat: String| {
            NouvelleEntree {
                at: self.clock.now(),
                acteur: acteur.into(),
                role: role.into(),
                action: action.into(),
                realm: realm.into(),
                client_id: client.into(),
                diff_redige: diff,
                resultat,
                plan: empreinte.into(),
                ..Default::default()
            }
        };
        audit
            .ajouter(&note(
                "application",
                "",
                "",
                format!(
                    "{n} sur {} sélectionnée(s) : {} ; non sélectionnées : {}",
                    ecrivables.len(),
                    choisies.join(", "),
                    if non_choisies.is_empty() {
                        "aucune".to_string()
                    } else {
                        non_choisies
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    }
                ),
                "tentative".into(),
            ))
            .map_err(interne)?;
        let mut faits = vec![];
        for l in frais
            .plan
            .lignes
            .iter()
            .filter(|l| matches!(l.action, Action::Creer | Action::MettreAJour))
            .filter(|l| choisies.contains(&format!("{}/{}", l.realm, l.client_id)))
        {
            let diff = l
                .ecarts
                .iter()
                .map(|e| format!("{}: {} → {}", e.champ, e.actuel, e.voulu))
                .collect::<Vec<_>>()
                .join("; ");
            let action = if l.action == Action::Creer {
                "creer"
            } else {
                "mettre_a_jour"
            };
            let Some((_, decl)) = frais
                .gerees
                .iter()
                .find(|(_, d)| d.realm == l.realm && d.client_id == l.client_id)
            else {
                continue;
            };
            let Some(voulu) = souhaite(decl) else {
                continue;
            };
            audit
                .ajouter(&note(
                    action,
                    &l.realm,
                    &l.client_id,
                    diff.clone(),
                    "tentative".into(),
                ))
                .map_err(interne)?;
            // relecture du client vivant juste avant l'écriture
            let r: Result<(), String> = async {
                let clients = self
                    .reader
                    .clients(&l.realm)
                    .await
                    .map_err(|e| e.to_string())?;
                if l.action == Action::Creer {
                    let c = a_creer(decl, &clients, &frais.prot)?;
                    writer.creer(&c, &voulu).await.map_err(|e| e.to_string())
                } else {
                    let decls = Declarations::new(vec![deployer_domain::keycloak::Declare {
                        realm: decl.realm.clone(),
                        id: decl.id.clone(),
                        client_id: decl.client_id.clone(),
                        ressource: decl.ressource.clone(),
                    }])
                    .avec_observes(&clients);
                    let vivant = clients
                        .iter()
                        .find(|c| c.client_id == l.client_id)
                        .ok_or("client disparu")?;
                    match classify(vivant, &decls, &frais.prot) {
                        Classe::Gere(g) => writer
                            .mettre_a_jour(&g, &voulu)
                            .await
                            .map_err(|e| e.to_string()),
                        autre => Err(format!("classe devenue {} : écriture refusée", autre.nom())),
                    }
                }
            }
            .await;
            match r {
                Ok(()) => {
                    audit
                        .ajouter(&note(action, &l.realm, &l.client_id, diff, "ok".into()))
                        .map_err(interne)?;
                    faits.push(format!("{action} {}/{}", l.realm, l.client_id));
                }
                Err(m) => {
                    audit
                        .ajouter(&note(
                            action,
                            &l.realm,
                            &l.client_id,
                            diff,
                            format!("echec : {m}"),
                        ))
                        .map_err(interne)?;
                    return Err(LienError::EcritureEchouee {
                        fait: faits,
                        echec: format!("{}/{} : {m}", l.realm, l.client_id),
                    });
                }
            }
        }
        audit
            .ajouter(&note(
                "application",
                "",
                "",
                format!("{} écrit(s)", faits.len()),
                "ok".into(),
            ))
            .map_err(interne)?;
        *self.applique.lock().unwrap() = Some(empreinte.into());
        if let Some(s) = &self.plans {
            if let Err(e) = s.marquer_applique(empreinte) {
                tracing::warn!(error = %e, "état « appliqué » non persisté");
            }
        }
        // application partielle : le plan recalculé (lignes restantes seulement) remplace le plan mémorisé ; les suppressions de rôles
        // (jamais appliquées ici) restent à traiter
        if !non_choisies.is_empty()
            || frais
                .plan
                .lignes
                .iter()
                .any(|l| l.action == Action::SupprimerRole)
        {
            if let Ok(c) = self.calculer().await {
                self.garder_plan(&c.plan);
            }
        }
        Ok(faits)
    }

    /// Applique les **suppressions de rôles** (et retraits d'agrégats) choisies d'un plan : destructif, administrateur et validation
    /// supplémentaire exigés par la pipeline. `lignes` : clés `realm/client#role:NOM[#agrege:ENFANT]` ; `confirmation` : le nom de chaque
    /// rôle (ou `rôle/agrégat`) retapé à l'identique, ni plus ni moins. Seuils, plafond journalier, relecture du client (reclassé
    /// « géré »), audit chaîné : comme pour les autres écritures. Jamais appelé pour un rôle de realm ni d'un client intégré : le plan n'en
    /// produit pas et le port n'en reçoit pas.
    pub async fn appliquer_suppressions_roles(
        &self,
        empreinte: &str,
        lignes: &[String],
        confirmation: &[String],
        confirmation_forte: bool,
        acteur: &str,
        role: &str,
    ) -> Result<Vec<String>, LienError> {
        if self.mode != Mode::Ecriture {
            return Err(LienError::ModeNonEcriture);
        }
        let Some((writer, audit)) = &self.ecriture else {
            return Err(LienError::ModeNonEcriture);
        };
        if self.applique.lock().unwrap().as_deref() == Some(empreinte) {
            return Err(LienError::PlanDejaApplique);
        }
        let connu = self
            .dernier_plan()
            .filter(|p| p.empreinte == empreinte)
            .ok_or(LienError::PlanAbsent)?;
        if connu.expire(self.clock.now()) {
            return Err(LienError::PlanExpire);
        }
        let frais = self.calculer().await?;
        if frais.plan.empreinte != empreinte {
            self.garder_plan(&frais.plan);
            return Err(LienError::PlanPerime);
        }
        if lignes.is_empty() {
            return Err(LienError::SelectionInvalide(
                "aucune suppression sélectionnée".into(),
            ));
        }
        let mut choisies: Vec<&LignePlan> = vec![];
        for id in lignes {
            let Some(l) = frais
                .plan
                .lignes
                .iter()
                .find(|l| &l.cle() == id && l.action == Action::SupprimerRole)
            else {
                return Err(LienError::SelectionInvalide(format!(
                    "{id} : pas une suppression de rôle de ce plan"
                )));
            };
            if !choisies.iter().any(|c| c.cle() == l.cle()) {
                choisies.push(l);
            }
        }
        // confirmation dédiée : la liste des rôles à supprimer, retapée à l'identique
        let mut attendu: Vec<String> = choisies.iter().filter_map(|l| l.confirmation()).collect();
        let mut recu: Vec<String> = confirmation.iter().map(|c| c.trim().to_string()).collect();
        attendu.sort();
        recu.sort();
        if attendu != recu {
            return Err(LienError::ConfirmationInsuffisante(format!(
                "retapez exactement, un par ligne, les rôles à supprimer : {}",
                attendu.join(", ")
            )));
        }
        let n = choisies.len();
        if n > frais.seuil && !confirmation_forte {
            return Err(LienError::ConfirmationRequise {
                n,
                seuil: frais.seuil,
            });
        }
        if let Some((_, a)) = &self.ecriture {
            let deja = a
                .ecritures_depuis(self.clock.now() - chrono::Duration::hours(24))
                .map_err(|e| LienError::Interne(e.to_string()))?;
            if deja + n > frais.par_jour && !confirmation_forte {
                return Err(LienError::PlafondJournalier {
                    deja,
                    n,
                    plafond: frais.par_jour,
                });
            }
        }
        let interne = |e: crate::AppError| LienError::Interne(e.to_string());
        let note =
            |action: &str, l: Option<&LignePlan>, diff: String, resultat: String| NouvelleEntree {
                at: self.clock.now(),
                acteur: acteur.into(),
                role: role.into(),
                action: action.into(),
                realm: l.map(|l| l.realm.clone()).unwrap_or_default(),
                client_id: l.map(|l| l.client_id.clone()).unwrap_or_default(),
                diff_redige: diff,
                resultat,
                plan: empreinte.into(),
                ..Default::default()
            };
        audit
            .ajouter(&note(
                "application",
                None,
                format!(
                    "{n} suppression(s) de rôle : {}",
                    choisies
                        .iter()
                        .map(|l| l.cle())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                "tentative".into(),
            ))
            .map_err(interne)?;
        let mut faits = vec![];
        for l in choisies {
            let action = if l.agrege.is_some() {
                "retirer_agregat"
            } else {
                "supprimer_role"
            };
            let diff = l.cle();
            let Some((_, decl)) = frais
                .gerees
                .iter()
                .find(|(_, d)| d.realm == l.realm && d.client_id == l.client_id)
            else {
                continue;
            };
            audit
                .ajouter(&note(action, Some(l), diff.clone(), "tentative".into()))
                .map_err(interne)?;
            let r: Result<(), String> = async {
                let clients = self
                    .reader
                    .clients(&l.realm)
                    .await
                    .map_err(|e| e.to_string())?;
                let decls = Declarations::new(vec![deployer_domain::keycloak::Declare {
                    realm: decl.realm.clone(),
                    id: decl.id.clone(),
                    client_id: decl.client_id.clone(),
                    ressource: decl.ressource.clone(),
                }])
                .avec_observes(&clients);
                let vivant = clients
                    .iter()
                    .find(|c| c.client_id == l.client_id)
                    .ok_or("client disparu")?;
                let role_nom = l.role.as_deref().ok_or("ligne sans rôle")?;
                match classify(vivant, &decls, &frais.prot) {
                    Classe::Gere(g) => match &l.agrege {
                        Some(enfant) => writer
                            .retirer_agregat(&g, role_nom, enfant)
                            .await
                            .map_err(|e| e.to_string()),
                        None => writer
                            .supprimer_role(&g, role_nom)
                            .await
                            .map_err(|e| e.to_string()),
                    },
                    autre => Err(format!("classe devenue {} : écriture refusée", autre.nom())),
                }
            }
            .await;
            match r {
                Ok(()) => {
                    audit
                        .ajouter(&note(action, Some(l), diff, "ok".into()))
                        .map_err(interne)?;
                    faits.push(format!("{action} {}", l.cle()));
                }
                Err(m) => {
                    audit
                        .ajouter(&note(action, Some(l), diff, format!("echec : {m}")))
                        .map_err(interne)?;
                    return Err(LienError::EcritureEchouee {
                        fait: faits,
                        echec: format!("{} : {m}", l.cle()),
                    });
                }
            }
        }
        audit
            .ajouter(&note(
                "application",
                None,
                format!("{} suppression(s) de rôle", faits.len()),
                "ok".into(),
            ))
            .map_err(interne)?;
        *self.applique.lock().unwrap() = Some(empreinte.into());
        if let Some(s) = &self.plans {
            if let Err(e) = s.marquer_applique(empreinte) {
                tracing::warn!(error = %e, "état « appliqué » non persisté");
            }
        }
        if let Ok(c) = self.calculer().await {
            self.garder_plan(&c.plan);
        }
        Ok(faits)
    }

    /// Prépare le changement du dépôt qui relie un client **non lié** à une ressource : ajout d'une entrée `mode: observe` dans le
    /// `keycloak.yaml` de la stack. **Rien n'est écrit** (ni base, ni Keycloak, ni dépôt) : le résultat est un texte et un diff, à
    /// proposer en pull request. Le client est relu et reclassé à cet instant : système, géré ou à examiner sont refusés.
    /// Lit (lecture seule, aucune écriture, aucun secret) la configuration complète d'un client EXISTANT d'un realm couvert.
    /// Les clients système sont lisibles : c'est de la consultation. `ClientIntrouvable` si le client n'existe pas dans ce realm.
    pub async fn fiche_client(
        &self,
        realm: &str,
        client_id: &str,
    ) -> Result<FicheClient, LienError> {
        if self.mode == Mode::Off {
            return Err(LienError::ModeOff);
        }
        let (cfg, _, _, _) = self.contexte().await;
        if !realm_valide(realm)
            || !cfg
                .central
                .as_ref()
                .is_some_and(|c| c.realm(realm).is_some())
        {
            return Err(LienError::RealmNonCouvert(realm.into()));
        }
        let clients = self
            .reader
            .clients(realm)
            .await
            .map_err(|e| LienError::Keycloak(e.to_string()))?;
        let Some(client) = clients.iter().find(|c| c.client_id == client_id) else {
            return Err(LienError::ClientIntrouvable(client_id.into()));
        };
        let minimale = entree_minimale(client_id, realm, client_id);
        Ok(match self.reader.detail(realm, &client.uuid).await {
            Ok(Some(d)) => {
                let r = reprendre(client_id, realm, client_id, &d);
                FicheClient {
                    realm: realm.into(),
                    client_id: client_id.into(),
                    lue: true,
                    entree: r.entree,
                    rapport: r.rapport,
                }
            }
            Ok(None) => FicheClient {
                realm: realm.into(),
                client_id: client_id.into(),
                lue: false,
                entree: minimale,
                rapport: vec![],
            },
            Err(e) => FicheClient {
                realm: realm.into(),
                client_id: client_id.into(),
                lue: false,
                entree: minimale,
                rapport: vec![LigneRapport {
                    section: "client".into(),
                    origine: Origine::NonRepris,
                    detail: format!("lecture détaillée impossible : {e}"),
                }],
            },
        })
    }

    pub async fn preparer_lien(
        &self,
        realm: &str,
        client_id: &str,
        ressource: &str,
    ) -> Result<LienPrepare, LienError> {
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
        if !catalogue.nodes.contains_key(ressource) || !chemin_ressource_valide(ressource) {
            return Err(LienError::RessourceInconnue(ressource.into()));
        }
        if let Some(l) = liens_de(&cfg.stacks)
            .iter()
            .find(|l| l.realm == realm && l.client_id == client_id)
        {
            return Err(LienError::DejaDeclare(l.fichier.clone()));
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
        let fichier = format!("src/{ressource}/keycloak.yaml");
        let avant = self
            .config
            .lire_fichier(&fichier)
            .await
            .map_err(|e| LienError::Interne(format!("{fichier} : {e}")))?;
        let ids: BTreeSet<&str> = decls.declares().iter().map(|d| d.id.as_str()).collect();
        let id = id_logique(client_id, realm, &ids);
        // Entrée constituée à partir de la représentation complète du client ; repli sur l'identité seule si la lecture détaillée
        // échoue ou si le résultat ne passe pas la validation du dépôt (le motif est dans le rapport).
        let mut rapport = vec![];
        let minimale = entree_minimale(&id, realm, client_id);
        let entree = match self.reader.detail(realm, &client.uuid).await {
            Ok(Some(d)) => {
                let r = reprendre(&id, realm, client_id, &d);
                match self.valider_entree(
                    &fichier,
                    avant.as_deref(),
                    ressource,
                    &r.entree,
                    &cfg,
                    &catalogue,
                ) {
                    Ok(()) => {
                        rapport = r.rapport;
                        r.entree
                    }
                    Err(m) => {
                        rapport.push(LigneRapport {
                            section: "reprise".into(),
                            origine: Origine::NonRepris,
                            detail: format!(
                                "configuration complète non reprise ({m}) : identité seule"
                            ),
                        });
                        minimale
                    }
                }
            }
            Ok(None) => {
                rapport.push(LigneRapport {
                    section: "reprise".into(),
                    origine: Origine::NonRepris,
                    detail: "lecture détaillée du client indisponible : identité seule".into(),
                });
                minimale
            }
            Err(e) => {
                rapport.push(LigneRapport {
                    section: "reprise".into(),
                    origine: Origine::NonRepris,
                    detail: format!("lecture détaillée impossible ({e}) : identité seule"),
                });
                minimale
            }
        };
        let contenu = ajouter_entree(&fichier, ressource, avant.as_deref(), &entree)
            .map_err(LienError::FichierNonModifiable)?;
        // Le résultat doit rester lisible par le deployer lui-même.
        StackFile::from_yaml(&contenu)
            .map_err(|e| LienError::FichierNonModifiable(format!("{fichier} : {e}")))?;
        let diff = unified_diff(&fichier, avant.as_deref().unwrap_or(""), &contenu);
        Ok(LienPrepare {
            realm: realm.into(),
            client_id: client_id.into(),
            ressource: ressource.into(),
            id,
            fichier,
            nouveau: avant.is_none(),
            entree,
            contenu,
            diff,
            rapport,
            base: avant,
        })
    }

    /// L'entrée générée doit passer la validation du dépôt (celle du plan), dans le fichier tel qu'il serait.
    fn valider_entree(
        &self,
        fichier: &str,
        avant: Option<&str>,
        ressource: &str,
        entree: &str,
        cfg: &KeycloakConfig,
        catalogue: &deployer_domain::Catalog,
    ) -> Result<(), String> {
        let contenu = ajouter_entree(fichier, ressource, avant, entree)?;
        let nouveau = StackFile::from_yaml(&contenu).map_err(|e| e.to_string())?;
        let Some(central) = cfg.central.as_ref() else {
            return Ok(());
        };
        let mut stacks: Vec<(String, StackFile)> = cfg
            .stacks
            .iter()
            .filter(|d| d.fichier != fichier)
            .map(|d| (d.fichier.clone(), d.contenu.clone()))
            .collect();
        stacks.push((fichier.to_string(), nouveau));
        let res: BTreeSet<String> = catalogue.nodes.keys().cloned().collect();
        let pb: Vec<String> = valider_depot(central, &stacks, Some(&res))
            .into_iter()
            .filter(|p| p.niveau == Niveau::Erreur && p.fichier == fichier)
            .map(|p| p.message)
            .collect();
        if pb.is_empty() {
            Ok(())
        } else {
            Err(pb.join(" ; "))
        }
    }
}

struct Calcul {
    plan: Plan,
    gerees: Vec<(String, ClientDecl)>,
    prot: Protections,
    seuil: usize,
    par_jour: usize,
}

/// Fiche complète d'un client en lecture seule (panneau de l'interface) : même reprise que l'assistant de lien, jamais de secret.
/// `lue: false` : la lecture détaillée n'est pas disponible (droits insuffisants, lecteur sans détail) ; l'entrée se limite à l'identité.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct FicheClient {
    pub realm: String,
    pub client_id: String,
    pub lue: bool,
    pub entree: String,
    pub rapport: Vec<LigneRapport>,
}

/// Changement du dépôt qui lie un client : fichier cible, entrée ajoutée, contenu complet et diff.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct LienPrepare {
    pub realm: String,
    pub client_id: String,
    pub ressource: String,
    /// Identifiant logique de la nouvelle entrée.
    pub id: String,
    pub fichier: String,
    /// Le fichier n'existe pas : il serait créé.
    pub nouveau: bool,
    /// Texte de l'entrée seule (à coller dans `clients:`).
    pub entree: String,
    /// Contenu complet du fichier après le changement.
    pub contenu: String,
    pub diff: String,
    /// Ce qui a été repris du client Keycloak (déduit / repris / non repris).
    pub rapport: Vec<LigneRapport>,
    /// Texte du fichier lu dans le dépôt (`None` : à créer), base du brouillon.
    #[serde(skip)]
    pub base: Option<String>,
}

/// Ressource d'une déclaration : champ `ressource`, première cible d'injection, sinon la stack du fichier (`src/<serveur>/<stack>/`).
fn ressource_de(fichier: &str, c: &ClientDecl) -> Option<String> {
    c.ressource
        .clone()
        .or_else(|| {
            c.injection.iter().find_map(|i| {
                i.ressource
                    .clone()
                    .or_else(|| i.ressources.first().cloned())
            })
        })
        .or_else(|| {
            // `src/<serveur>/<stack…>/keycloak.yaml` → `<serveur>/<stack…>` (ex. `data2/backups/zerobyte`).
            let dossier = fichier
                .strip_prefix("src/")?
                .strip_suffix("/keycloak.yaml")?;
            (dossier.split('/').count() >= 2).then(|| dossier.to_string())
        })
}

fn liens_de(stacks: &[StackDeclaration]) -> Vec<Lien> {
    stacks
        .iter()
        .flat_map(|s| {
            s.contenu.clients.iter().map(|c| Lien {
                realm: c.realm.clone(),
                client_id: c.client_id.clone(),
                ressource: ressource_de(&s.fichier, c),
                fichier: s.fichier.clone(),
                observe: c.observe(),
            })
        })
        .collect()
}

/// `serveur/stack` (ou `serveur/stack/sous-stack`), composants simples : le chemin du fichier cible ne sort jamais de `src/`.
fn chemin_ressource_valide(r: &str) -> bool {
    let p: Vec<&str> = r.split('/').collect();
    (2..=3).contains(&p.len())
        && p.iter().all(|c| {
            !c.is_empty()
                && !c.starts_with('.')
                && c.chars()
                    .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_' | '.'))
        })
}

/// Identifiant logique stable, unique dans le dépôt : `client_id` assaini, suffixé par le realm en cas de collision.
fn id_logique(client_id: &str, realm: &str, pris: &BTreeSet<&str>) -> String {
    let slug = |t: &str| {
        let s: String = t
            .to_ascii_lowercase()
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        s.trim_matches('-').to_string()
    };
    let base = match slug(client_id) {
        s if s.is_empty() => "client".to_string(),
        s => s,
    };
    let mut id = base.clone();
    if pris.contains(id.as_str()) {
        id = format!("{base}-{}", slug(realm));
    }
    let mut n = 2;
    while pris.contains(id.as_str()) {
        id = format!("{base}-{}-{n}", slug(realm));
        n += 1;
    }
    id
}

/// Ajoute `entree` à la liste `clients:` du fichier (ou crée le fichier). Les commentaires et le reste du texte sont conservés ;
/// si `clients:` n'est pas la dernière clé du fichier, le texte n'est pas modifié automatiquement.
pub(crate) fn ajouter_entree(
    fichier: &str,
    ressource: &str,
    avant: Option<&str>,
    entree: &str,
) -> Result<String, String> {
    let Some(texte) = avant else {
        return Ok(format!(
            "# Clients Keycloak de {ressource} (schéma : cloud-infra-deployer, docs/rust/KEYCLOAK-CLIENTS.md). Aucun secret ici.\nversion: 1\nclients:\n{entree}"
        ));
    };
    let lignes: Vec<&str> = texte.lines().collect();
    let cles: Vec<usize> = lignes
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            l.chars()
                .next()
                .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        })
        .map(|(i, _)| i)
        .collect();
    let derniere = cles.last().map(|&i| lignes[i].trim_end());
    let ambigu = || {
        format!("{fichier} : `clients:` n'est pas la dernière clé du fichier ; ajouter l'entrée à la main")
    };
    match derniere {
        Some("clients:") => {
            let mut t = texte.trim_end_matches('\n').to_string();
            t.push('\n');
            t.push_str(entree);
            Ok(t)
        }
        Some(l) if l.starts_with("clients:") && l.replace(' ', "") == "clients:[]" => {
            let i = *cles.last().unwrap();
            let mut v: Vec<String> = lignes.iter().map(|l| l.to_string()).collect();
            v[i] = "clients:".into();
            Ok(format!("{}\n{entree}", v.join("\n")))
        }
        _ => Err(ambigu()),
    }
}

/// Une variable à injecter, avec son état. **Jamais la valeur.**
#[derive(Debug, Clone, serde::Serialize)]
pub struct LigneVariable {
    /// Ressource Coolify réellement interrogée (équipe, uuid, type, nom), quand elle a pu être résolue.
    pub coolify: Option<RessourceCoolify>,
    /// Motif lisible de l'état ; jamais de valeur.
    pub motif: String,
    pub realm: String,
    pub client_id: String,
    pub ressource: String,
    pub variable: String,
    pub information: String,
    pub confidentielle: bool,
    pub etat: EtatVariable,
}

const ESSAIS: usize = 3;

impl KeycloakService {
    /// Contexte commun d'une opération administrateur sur UN client : écriture montée et mode `ecriture`, déclarations, client vivant relu.
    async fn client_vivant(
        &self,
        realm: &str,
        client_id: &str,
    ) -> Result<(ClientObserve, Declarations, Protections, Option<ClientDecl>), LienError> {
        if self.mode != Mode::Ecriture || self.ecriture.is_none() {
            return Err(LienError::ModeNonEcriture);
        }
        let (cfg, decls, prot, problemes) = self.contexte().await;
        if !problemes.is_empty() {
            return Err(LienError::Invalide(problemes));
        }
        if !cfg
            .central
            .as_ref()
            .is_some_and(|c| c.realm(realm).is_some())
        {
            return Err(LienError::RealmNonCouvert(realm.into()));
        }
        let clients = self
            .reader
            .clients(realm)
            .await
            .map_err(|e| LienError::Keycloak(e.to_string()))?;
        let vivant = clients
            .iter()
            .find(|c| c.client_id == client_id)
            .cloned()
            .ok_or_else(|| {
                LienError::Interne(format!(
                    "{realm}/{client_id} : client introuvable dans Keycloak"
                ))
            })?;
        let decl = cfg
            .stacks
            .iter()
            .flat_map(|s| s.contenu.clients.iter())
            .find(|c| c.realm == realm && c.client_id == client_id)
            .cloned();
        Ok((vivant, decls.avec_observes(&clients), prot, decl))
    }

    #[allow(clippy::too_many_arguments)]
    fn entree(
        &self,
        acteur: &str,
        role: &str,
        action: &str,
        realm: &str,
        client: &str,
        diff: &str,
        res: &str,
    ) -> NouvelleEntree {
        NouvelleEntree {
            at: self.clock.now(),
            acteur: acteur.into(),
            role: role.into(),
            action: action.into(),
            realm: realm.into(),
            client_id: client.into(),
            diff_redige: diff.into(),
            resultat: res.into(),
            plan: String::new(),
            ..Default::default()
        }
    }

    /// Adopte un client existant (administrateur Keycloak) : le marque et l'aligne sur sa déclaration. Refusé si le client est protégé,
    /// déjà marqué ou sans déclaration gérée ; le client est relu juste avant.
    pub async fn adopter(
        &self,
        realm: &str,
        client_id: &str,
        acteur: &str,
        role: &str,
    ) -> Result<(), LienError> {
        let (vivant, _, prot, decl) = self.client_vivant(realm, client_id).await?;
        let decl =
            decl.ok_or_else(|| LienError::Interne("aucune déclaration pour ce client".into()))?;
        let cible = a_adopter(&decl, &vivant, &prot).map_err(LienError::Interne)?;
        let voulu = souhaite(&decl)
            .ok_or_else(|| LienError::Interne("profil absent : rien à appliquer".into()))?;
        let (writer, audit) = self.ecriture.as_ref().expect("vérifié");
        let interne = |e: crate::AppError| LienError::Interne(e.to_string());
        let diff = format!("marquage deployer.managed, deployer.id={}", cible.id());
        audit
            .ajouter(&self.entree(
                acteur,
                role,
                "adopter",
                realm,
                client_id,
                &diff,
                "tentative",
            ))
            .map_err(interne)?;
        match writer.adopter(&cible, &voulu).await {
            Ok(()) => {
                audit
                    .ajouter(&self.entree(acteur, role, "adopter", realm, client_id, &diff, "ok"))
                    .map_err(interne)?;
                Ok(())
            }
            Err(e) => {
                audit
                    .ajouter(&self.entree(
                        acteur,
                        role,
                        "adopter",
                        realm,
                        client_id,
                        &diff,
                        &format!("echec : {e}"),
                    ))
                    .map_err(interne)?;
                Err(LienError::Keycloak(e.to_string()))
            }
        }
    }

    /// Branche la lecture des liens en brouillon (`realm/client_id`), consultée par les contrôles de suppression.
    pub fn definir_brouillons(&self, f: FournisseurBrouillons) {
        *self.brouillons.lock().unwrap() = Some(f);
    }

    fn refuser_si_brouillon(&self, realm: &str, client_id: &str) -> Result<(), LienError> {
        if self.en_brouillon(realm, client_id) {
            return Err(LienError::SuppressionRefusee(format!(
                "{client_id} est au brouillon de liens : retirez d'abord le brouillon de ce client (page de validation du brouillon), puis revenez ici."
            )));
        }
        Ok(())
    }

    fn en_brouillon(&self, realm: &str, client_id: &str) -> bool {
        let cle = format!("{realm}/{client_id}");
        self.brouillons
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|f| f().contains(&cle))
    }

    /// Vérifie qu'un client peut être supprimé (hors confirmation) et dit pourquoi sinon, avec la marche à suivre.
    fn eligible_suppression(
        vivant: &ClientObserve,
        decls: &Declarations,
        prot: &Protections,
        declare: &Option<ClientDecl>,
    ) -> Result<ClientASupprimer, LienError> {
        if declare.is_some() {
            return Err(LienError::SuppressionRefusee(format!(
                "{} est déclaré dans un keycloak.yaml (lien ou client géré) : retirez d'abord l'entrée du keycloak.yaml (assistant de liens puis pull request), attendez que le dépôt soit à jour, puis revenez ici.",
                vivant.client_id
            )));
        }
        a_supprimer(vivant, decls, prot, &vivant.client_id).map_err(|m| {
            LienError::SuppressionRefusee(if m.contains("encore déclaré") {
                format!("{m}. Pour le délier : retirez l'entrée du keycloak.yaml (assistant de liens puis pull request), attendez que le dépôt soit à jour, puis revenez ici.")
            } else {
                m
            })
        })
    }

    /// Ouvre l'étape finale d'une suppression : revérifie l'éligibilité, calcule l'impact (aucun secret) et enregistre l'ouverture
    /// (le délai minimal court à partir d'ici). Journalisé dans l'audit.
    pub async fn preparer_suppression(
        &self,
        realm: &str,
        client_id: &str,
        acteur: &str,
        role: &str,
    ) -> Result<ImpactSuppression, LienError> {
        let (vivant, decls, prot, declare) = self.client_vivant(realm, client_id).await?;
        Self::eligible_suppression(&vivant, &decls, &prot, &declare)?;
        self.refuser_si_brouillon(realm, client_id)?;
        let fiche = self.fiche_client(realm, client_id).await?;
        let variables = match self.etat_variables().await {
            Ok(v) => v
                .into_iter()
                .filter(|x| x.realm == realm && x.client_id == client_id)
                .map(|x| format!("{}:{}", x.ressource, x.variable))
                .collect(),
            Err(_) => vec![],
        };
        self.ouvertures.lock().unwrap().insert(
            format!("{realm}/{client_id}"),
            (std::time::Instant::now(), vivant.uuid.clone()),
        );
        if let Some((_, audit)) = self.ecriture.as_ref() {
            audit
                .ajouter(&self.entree(
                    acteur,
                    role,
                    "supprimer",
                    realm,
                    client_id,
                    "ouverture de l'étape finale de suppression",
                    "ouverture",
                ))
                .map_err(|e| LienError::Interne(e.to_string()))?;
        }
        Ok(ImpactSuppression {
            realm: realm.into(),
            client_id: client_id.into(),
            nom: vivant.nom.clone(),
            actif: vivant.actif,
            redirections: vivant.redirections.clone(),
            fiche,
            variables,
            delai_minimal_s: self.delai_suppression.as_secs(),
            valide_minutes: OUVERTURE_VALIDE.as_secs() / 60,
        })
    }

    /// Supprime un client orphelin créé par le deployer (administrateur Keycloak). Confirmation forte revérifiée ici : `client_id` ET
    /// realm retapés, case cochée, étape finale ouverte (préparation) depuis au moins `delai_suppression` et au plus 15 minutes.
    pub async fn supprimer(
        &self,
        realm: &str,
        client_id: &str,
        conf: &ConfirmationSuppression,
        acteur: &str,
        role: &str,
    ) -> Result<(), LienError> {
        let (vivant, decls, prot, declare) = self.client_vivant(realm, client_id).await?;
        let cible = Self::eligible_suppression(&vivant, &decls, &prot, &declare)?;
        if conf.client_id != client_id {
            return Err(LienError::ConfirmationInsuffisante(
                "retapez le client_id exact".into(),
            ));
        }
        if conf.realm != realm {
            return Err(LienError::ConfirmationInsuffisante(
                "retapez le nom exact du realm".into(),
            ));
        }
        if !conf.comprend {
            return Err(LienError::ConfirmationInsuffisante(
                "cochez la case de confirmation d'irréversibilité".into(),
            ));
        }
        let cle = format!("{realm}/{client_id}");
        let ouverte = self.ouvertures.lock().unwrap().get(&cle).cloned();
        let Some((ouverte, uuid_ouvert)) = ouverte else {
            return Err(LienError::ConfirmationInsuffisante(
                "étape finale non ouverte : relancez la préparation de la suppression".into(),
            ));
        };
        let ecoule = ouverte.elapsed();
        if ecoule > OUVERTURE_VALIDE {
            self.ouvertures.lock().unwrap().remove(&cle);
            return Err(LienError::ConfirmationInsuffisante(
                "étape finale expirée (15 minutes) : recommencez".into(),
            ));
        }
        if ecoule < self.delai_suppression {
            return Err(LienError::ConfirmationTropTot(
                (self.delai_suppression - ecoule).as_secs() + 1,
            ));
        }
        self.ouvertures.lock().unwrap().remove(&cle);
        // Anti-course : le client lu maintenant est bien celui qui a été examiné à l'ouverture (même identifiant interne), hors brouillon.
        if vivant.uuid != uuid_ouvert {
            return Err(LienError::ConfirmationInsuffisante(
                "le client a changé dans Keycloak depuis l'ouverture de l'étape finale (identifiant interne différent) : recommencez".into(),
            ));
        }
        self.refuser_si_brouillon(realm, client_id)?;
        let (writer, audit) = self.ecriture.as_ref().expect("vérifié");
        let interne = |e: crate::AppError| LienError::Interne(e.to_string());
        let diff = "suppression du client".to_string();
        audit
            .ajouter(&self.entree(
                acteur,
                role,
                "supprimer",
                realm,
                client_id,
                &diff,
                "tentative",
            ))
            .map_err(interne)?;
        match writer.supprimer(&cible).await {
            Ok(()) => {
                audit
                    .ajouter(&self.entree(acteur, role, "supprimer", realm, client_id, &diff, "ok"))
                    .map_err(interne)?;
                Ok(())
            }
            Err(e) => {
                audit
                    .ajouter(&self.entree(
                        acteur,
                        role,
                        "supprimer",
                        realm,
                        client_id,
                        &diff,
                        &format!("echec : {e}"),
                    ))
                    .map_err(interne)?;
                Err(LienError::Keycloak(e.to_string()))
            }
        }
    }
}

impl KeycloakService {
    /// Valeur voulue d'une cible : secret lu dans Keycloak (client géré vivant), sinon calculée depuis le fichier central.
    async fn valeur_voulue(
        &self,
        base_url: &str,
        decl: &ClientDecl,
        cible: &VariableCible,
        vivant: &Classe,
    ) -> Result<Secret, String> {
        if cible.confidentielle() {
            // Le secret n'est lu que pour un client géré, en mode écriture, et seulement pour comparer : chaque refus dit quoi faire.
            let Classe::Gere(g) = vivant else {
                return Err("client non géré : le secret n'est jamais lu. Adoptez le client (administrateur, mode écriture) ou créez-le par un plan".into());
            };
            if self.mode != Mode::Ecriture {
                return Err("mode lecture : le secret n'est pas lu. Passez DEPLOYER_KEYCLOAK_MODE à ecriture pour comparer et injecter".into());
            }
            let (secrets, _) = self.injection.as_ref().ok_or("injection non montée")?;
            secrets.secret(g).await.map_err(|e| match e {
                KeycloakError::Refuse(_) => format!(
                    "droit manage-clients manquant pour lire le secret : accordez-le au client d'accès du realm {} ({e})",
                    g.realm()
                ),
                autre => format!("lecture du secret Keycloak impossible : {autre}"),
            })
        } else {
            valeur_information(
                &cible.information,
                base_url,
                &decl.realm,
                &decl.client_id,
                souhaite(decl).as_ref(),
            )
            .map(Secret::new)
            .ok_or_else(|| format!("information {} sans valeur", cible.information))
        }
    }

    async fn classe_vivante(&self, decl: &ClientDecl, prot: &Protections) -> Classe {
        let clients = self.reader.clients(&decl.realm).await.unwrap_or_default();
        let decls = Declarations::new(vec![deployer_domain::keycloak::Declare {
            realm: decl.realm.clone(),
            id: decl.id.clone(),
            client_id: decl.client_id.clone(),
            ressource: decl.ressource.clone(),
        }])
        .avec_observes(&clients);
        match clients.iter().find(|c| c.client_id == decl.client_id) {
            Some(c) => classify(c, &decls, prot),
            None => Classe::NonLie,
        }
    }

    /// État `ok` / `divergent` / `absent` de chaque variable listée (lecture seule ; aucune valeur n'est renvoyée).
    pub async fn etat_variables(&self) -> Result<Vec<LigneVariable>, LienError> {
        self.parcourir_variables(None, None).await.map(|(l, _)| l)
    }

    async fn parcourir_variables(
        &self,
        ecrire: Option<(&str, &str)>,
        selection: Option<&[String]>,
    ) -> Result<(Vec<LigneVariable>, Vec<String>), LienError> {
        if self.mode == Mode::Off {
            return Err(LienError::ModeOff);
        }
        let Some((_, coolify)) = &self.injection else {
            return Err(LienError::Interne("injection non configurée".into()));
        };
        let c = self.calculer().await?;
        let base = {
            let cfg = self.config.load().await;
            cfg.central.map(|x| x.base_url).unwrap_or_default()
        };
        let audit = self.ecriture.as_ref().map(|(_, a)| a.clone());
        // sélection : identifiants `ressource:variable` ; un identifiant inconnu est refusé avant toute écriture
        if let Some(sel) = selection {
            let connus: Vec<String> = c
                .gerees
                .iter()
                .flat_map(|(_, d)| cibles(d))
                .map(|t| format!("{}:{}", t.ressource, t.variable))
                .collect();
            if sel.is_empty() {
                return Err(LienError::SelectionInvalide(
                    "aucune variable sélectionnée".into(),
                ));
            }
            if let Some(x) = sel.iter().find(|x| !connus.contains(x)) {
                return Err(LienError::SelectionInvalide(format!(
                    "{x} : variable inconnue"
                )));
            }
        }
        let mut lignes = vec![];
        let mut faits = vec![];
        for (_, decl) in &c.gerees {
            let vivant = self.classe_vivante(decl, &c.prot).await;
            for cible in cibles(decl) {
                // La valeur voulue peut être non calculable (secret illisible, mode lecture) : la présence est constatée quand même.
                let voulu = self.valeur_voulue(&base, decl, &cible, &vivant).await;
                let (etat, coolify_res, motif) = match coolify
                    .etat(&cible.ressource, &cible.variable, voulu.as_ref().ok())
                    .await
                {
                    Ok(k) => {
                        let mut m = k.motif;
                        if let (Err(e), EtatVariable::NonVerifiable) = (&voulu, k.etat) {
                            m = format!("présente, non vérifiable — {e}");
                        }
                        (k.etat, Some(k.ressource), m)
                    }
                    Err(e) => (
                        EtatVariable::NonVerifiable,
                        None,
                        format!("lecture Coolify impossible : {e}"),
                    ),
                };
                let mut ligne = LigneVariable {
                    realm: decl.realm.clone(),
                    client_id: decl.client_id.clone(),
                    ressource: cible.ressource.clone(),
                    variable: cible.variable.clone(),
                    information: cible.information.clone(),
                    confidentielle: cible.confidentielle(),
                    etat,
                    coolify: coolify_res,
                    motif,
                };
                let choisie = selection
                    .is_none_or(|s| s.contains(&format!("{}:{}", cible.ressource, cible.variable)));
                if let (Some((acteur, role)), true) = (
                    ecrire,
                    choisie && matches!(etat, EtatVariable::Absent | EtatVariable::Divergent),
                ) {
                    if !matches!(vivant, Classe::Gere(_)) {
                        return Err(LienError::Interne(format!(
                            "{}/{} : client absent ou non géré, rien n'est écrit",
                            decl.realm, decl.client_id
                        )));
                    }
                    let note = |res: &str| NouvelleEntree {
                        at: self.clock.now(),
                        acteur: acteur.into(),
                        role: role.into(),
                        action: "injecter_variable".into(),
                        realm: decl.realm.clone(),
                        client_id: decl.client_id.clone(),
                        // jamais la valeur : seulement la cible et son type
                        diff_redige: format!(
                            "{}:{} ({})",
                            cible.ressource, cible.variable, cible.information
                        ),
                        resultat: res.into(),
                        plan: String::new(),
                        ..Default::default()
                    };
                    let a = audit.as_ref().ok_or(LienError::ModeNonEcriture)?;
                    let interne = |e: crate::AppError| LienError::Interne(e.to_string());
                    a.ajouter(&note("tentative")).map_err(interne)?;
                    let mut derniere = String::new();
                    let mut reussi = false;
                    for essai in 0..ESSAIS {
                        if essai > 0 {
                            tokio::time::sleep(self.delai_reprise * essai as u32).await;
                        }
                        // le secret est relu à chaque essai : jamais conservé entre deux
                        let r = match self
                            .valeur_voulue(
                                &base,
                                decl,
                                &cible,
                                &self.classe_vivante(decl, &c.prot).await,
                            )
                            .await
                        {
                            Ok(v) => coolify
                                .ecrire(
                                    &cible.ressource,
                                    &cible.variable,
                                    &v,
                                    cible.confidentielle(),
                                )
                                .await
                                .map_err(|e| e.to_string()),
                            Err(e) => Err(e),
                        };
                        match r {
                            Ok(()) => {
                                reussi = true;
                                break;
                            }
                            Err(e) => derniere = e,
                        }
                    }
                    if reussi {
                        a.ajouter(&note("ok")).map_err(interne)?;
                        ligne.etat = EtatVariable::Ok;
                        faits.push(format!("{}:{}", cible.ressource, cible.variable));
                    } else {
                        a.ajouter(&note(&format!("echec après {ESSAIS} essais : {derniere}")))
                            .map_err(interne)?;
                        ligne.etat = EtatVariable::Divergent;
                        lignes.push(ligne);
                        return Err(LienError::EcritureEchouee {
                            fait: faits,
                            echec: format!("{}:{} : {derniere}", cible.ressource, cible.variable),
                        });
                    }
                }
                lignes.push(ligne);
            }
        }
        Ok((lignes, faits))
    }

    /// Écrit les variables `absent` ou `divergent` dans les ressources Coolify (secret relu dans Keycloak à chaque essai, jamais gardé,
    /// jamais journalisé). Trois essais par variable ; un échec définitif arrête la tâche (pas de retour arrière) : l'état affiché montre
    /// ce qui reste et « Reprendre » relance seulement les écritures manquantes.
    pub async fn injecter_variables(
        &self,
        acteur: &str,
        role: &str,
    ) -> Result<Vec<String>, LienError> {
        self.injecter_selection(acteur, role, None).await
    }

    /// Comme `injecter_variables`, limité aux variables cochées (`ressource:variable`) ; inconnue ou vide : 400.
    pub async fn injecter_selection(
        &self,
        acteur: &str,
        role: &str,
        selection: Option<&[String]>,
    ) -> Result<Vec<String>, LienError> {
        if self.mode != Mode::Ecriture {
            return Err(LienError::ModeNonEcriture);
        }
        self.parcourir_variables(Some((acteur, role)), selection)
            .await
            .map(|(_, f)| f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ajoute_a_un_fichier_existant_sans_toucher_au_reste() {
        let avant = "# en-tête\nversion: 1\nclients:\n  - {id: a, realm: R, client_id: a, profil: service}\n";
        let e = "  - id: b\n    realm: R\n    client_id: b\n    mode: observe\n";
        let apres = ajouter_entree("f", "x/y", Some(avant), e).unwrap();
        assert!(apres.starts_with(avant));
        assert!(apres.ends_with(e));
        assert!(StackFile::from_yaml(&apres).is_ok());
    }

    #[test]
    fn liste_vide_en_ligne_et_cle_suivante_et_creation() {
        let e = "  - id: b\n    realm: R\n    client_id: b\n    mode: observe\n";
        let vide = ajouter_entree("f", "x/y", Some("version: 1\nclients: []\n"), e).unwrap();
        assert_eq!(StackFile::from_yaml(&vide).unwrap().clients.len(), 1);
        assert!(ajouter_entree(
            "f",
            "x/y",
            Some("version: 1\nclients:\n  - {id: a}\nautre: 1\n"),
            e
        )
        .is_err());
        let neuf = ajouter_entree("f", "x/y", None, e).unwrap();
        assert!(neuf.contains("version: 1\nclients:\n  - id: b"));
        assert_eq!(StackFile::from_yaml(&neuf).unwrap().clients.len(), 1);
    }

    #[test]
    fn identifiant_logique_unique_et_chemin_borne() {
        let pris = BTreeSet::from(["hub"]);
        assert_eq!(id_logique("Hub Git", "R", &BTreeSet::new()), "hub-git");
        assert_eq!(id_logique("hub", "Silvain.Eu", &pris), "hub-silvain-eu");
        assert!(chemin_ressource_valide("data2/dozzle"));
        for ko in ["a", "a/b/c/d", "../x", "a/..", "a/b c", "/a"] {
            assert!(!chemin_ressource_valide(ko), "{ko}");
        }
    }
}

#[cfg(test)]
mod tests_ressource {
    use super::*;

    fn decl() -> ClientDecl {
        StackFile::from_yaml(
            "version: 1\nclients:\n  - {id: z, realm: Silvain.Eu, client_id: z, mode: observe}\n",
        )
        .unwrap()
        .clients
        .remove(0)
    }

    #[test]
    fn la_ressource_vient_du_dossier_a_toute_profondeur_de_stack() {
        for (fichier, attendu) in [
            ("src/data2/dozzle/keycloak.yaml", Some("data2/dozzle")),
            (
                "src/data2/backups/zerobyte/keycloak.yaml",
                Some("data2/backups/zerobyte"),
            ),
            ("src/data2/keycloak.yaml", None),
            ("data2/dozzle/keycloak.yaml", None),
        ] {
            assert_eq!(
                ressource_de(fichier, &decl()).as_deref(),
                attendu,
                "{fichier}"
            );
        }
    }

    #[test]
    fn le_message_dit_si_la_declaration_vient_du_depot_ou_du_brouillon() {
        let depot = LienError::DejaDeclare("src/data2/pelican/keycloak.yaml".into());
        assert_eq!(depot.code(), "deja_declare");
        assert!(
            depot.to_string().contains("DÉPÔT")
                && depot
                    .to_string()
                    .contains("src/data2/pelican/keycloak.yaml")
        );
        let brouillon = LienError::DejaAuBrouillon {
            fichier: "src/data2/pelican/keycloak.yaml".into(),
            par: "ludwig".into(),
            le: "26/12/2026 19:00 UTC".into(),
        };
        assert_eq!(
            (brouillon.code(), brouillon.status()),
            ("deja_au_brouillon", 409)
        );
        let m = brouillon.to_string();
        assert!(
            m.contains("BROUILLON")
                && m.contains("ludwig")
                && m.contains("26/12/2026")
                && m.contains("Retirer le brouillon")
        );
        assert!(!m.contains("DÉPÔT"));
    }

    #[test]
    fn l_ajout_d_un_second_client_et_le_fichier_neuf_respectent_l_indentation_de_yamllint() {
        use deployer_domain::keycloak::{entree_minimale, violations_yamllint};
        let premier = ajouter_entree(
            "src/data2/pelican/keycloak.yaml",
            "data2/pelican",
            None,
            &entree_minimale("a", "R", "a"),
        )
        .unwrap();
        assert!(violations_yamllint(&premier).is_empty(), "{premier}");
        // un premier client déjà indenté (convention du dépôt) puis un second ajouté par le deployer
        let existant = "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    mode: observe\n    roles:\n      client:\n        - uma_protection\n";
        let second = ajouter_entree(
            "f",
            "data2/pelican",
            Some(existant),
            &entree_minimale("b", "S", "b"),
        )
        .unwrap();
        assert!(violations_yamllint(&second).is_empty(), "{second}");
        assert!(StackFile::from_yaml(&second).unwrap().clients.len() == 2);
    }
}
