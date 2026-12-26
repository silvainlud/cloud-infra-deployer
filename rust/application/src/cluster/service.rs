//! Lecture et redémarrage de clusters (spec `docs/rust/CLUSTERS-REDEMARRAGE.md` §7 à §9, §14). Le service reçoit les ports ; toute
//! attente passe par `tokio::time` (aucun temps réel dans les tests : `start_paused`).

use super::ports::{
    ClustersLus, Controles, CoolifyCluster, DepotClusters, Liaison, StatutRessource,
};
use crate::keycloak::AuditStore;
use crate::pipelines::{RunContext, StepOutcome};
use crate::ports::{Clock, RunStore};
use crate::AppError;
use deployer_domain::cluster::{
    avec_hote, cle_exclusion, meme_mineure, planifier, ActionMembre, Cluster, Controle,
    ControleEvalue, EtatCluster, EtatControle, EtatGlobal, EtatMembre, Mode, ModeEcriture,
    RefusPlan, PIPELINE_CLUSTER_REDEMARRAGE,
};
use deployer_domain::keycloak::{NouvelleEntree, DOMAINE_CLUSTER};
use deployer_domain::{Finding, Report, Run, RunStatus, Severity, StepElement, StepStatus};
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// Intervalle d'un tour d'attente.
pub const TOUR: Duration = Duration::from_secs(5);
/// Une trace d'avancement toutes les 30 s pendant les longues attentes.
const AVANCEMENT: Duration = Duration::from_secs(30);

/// Mode d'écriture : global puis par cluster (`DEPLOYER_CLUSTER_<NOM>_MODE`), réglé dans Coolify, jamais dans le dépôt.
#[derive(Debug, Clone, Default)]
pub struct ConfigCluster {
    pub mode: ModeEcriture,
    pub modes: BTreeMap<String, ModeEcriture>,
}

impl ConfigCluster {
    /// Mode d'un cluster : surcharge `DEPLOYER_CLUSTER_<NOM>_MODE` (clé normalisée, voir `cle_env`) sinon le mode global.
    pub fn mode_de(&self, cluster: &str) -> ModeEcriture {
        self.modes
            .get(&deployer_domain::cluster::cle_env(cluster))
            .or_else(|| self.modes.get(cluster))
            .copied()
            .unwrap_or(self.mode)
    }
}

/// Entrées de `cluster-redemarrage`, relues depuis les paramètres de la tâche.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Demande {
    pub cluster: String,
    pub mode: Mode,
    pub membres: Vec<String>,
    pub avec_optionnelles: bool,
    pub reprise_de: Option<String>,
    pub apercu: bool,
}

impl Demande {
    pub fn depuis(p: &Value) -> Result<Self, String> {
        let s = |k: &str| p.get(k).and_then(Value::as_str).map(str::to_string);
        let cluster = s("cluster").ok_or("entrée cluster manquante")?;
        let mode = match s("mode") {
            None => Mode::Redemarrer,
            Some(m) => Mode::parse(&m).ok_or_else(|| format!("mode inconnu : {m}"))?,
        };
        Ok(Self {
            cluster,
            mode,
            membres: p
                .get("membres")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default(),
            avec_optionnelles: p
                .get("avec_optionnelles")
                .and_then(Value::as_bool)
                .unwrap_or(false),
            reprise_de: s("reprise_de"),
            apercu: p.get("apercu").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct VueRessource {
    pub stack: String,
    pub role: String,
    pub optionnelle: bool,
    pub uuid: Option<String>,
    pub equipe: Option<String>,
    pub statut: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct VueMembre {
    pub id: String,
    pub titre: String,
    pub sain: bool,
    pub injoignable: bool,
    pub etat: EtatMembre,
    pub ressources: Vec<VueRessource>,
}

#[derive(Debug, Clone, Serialize)]
pub struct DerniereOperation {
    pub run_id: String,
    pub statut: RunStatus,
    pub mode: String,
    pub acteur: String,
    pub debut: chrono::DateTime<chrono::Utc>,
    pub resume: String,
}

/// Carte d'un cluster : état lu, sans rien écrire.
#[derive(Debug, Clone, Serialize)]
pub struct VueCluster {
    pub cluster: String,
    pub titre: String,
    pub mode_ecriture: ModeEcriture,
    pub modes: Vec<Mode>,
    pub etat: EtatGlobal,
    pub complet: bool,
    pub lu_a: chrono::DateTime<chrono::Utc>,
    pub taille_groupe: Option<usize>,
    pub groupe_mesure: bool,
    pub membres: Vec<VueMembre>,
    pub ordre: BTreeMap<String, Vec<String>>,
    pub dependance_du_deployer: bool,
    pub optionnelles: bool,
    pub impact: bool,
    pub seuil_par_jour: u32,
    pub operations_24h: usize,
    pub en_operation: Option<EnOperation>,
    pub derniere_operation: Option<DerniereOperation>,
    /// Une tâche `failed` ou `interrupted` est la dernière : le cluster peut être dans un état intermédiaire (alerte C4).
    pub alerte: Option<String>,
    pub retard_deploiement: Option<bool>,
    pub versions: Vec<String>,
    pub avertissements: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct EnOperation {
    pub run_id: String,
    pub depuis: chrono::DateTime<chrono::Utc>,
}

/// Échec du déroulement : étape, cause lisible, et ce qui a déjà été fait (pour le rapport).
struct Echec {
    etape: String,
    cause: String,
}

/// Résultat par membre, pour le rapport.
#[derive(Debug, Clone, Serialize, Default)]
struct ResultatMembre {
    id: String,
    statut: String,
    avant: String,
    apres: String,
    duree_s: u64,
    /// Le membre porte une ressource à impact (aperçu : l'assistant exige alors la confirmation forte).
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    impact: bool,
    /// Stacks touchées, dans l'ordre (aperçu).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    stacks: Vec<String>,
}

pub struct ClusterService {
    depot: Arc<dyn DepotClusters>,
    coolify: Arc<dyn CoolifyCluster>,
    controles: Arc<dyn Controles>,
    pub(super) audit: Arc<dyn AuditStore>,
    store: Arc<dyn RunStore>,
    pub(super) clock: Arc<dyn Clock>,
    config: ConfigCluster,
    defs: Mutex<ClustersLus>,
    etats: Mutex<BTreeMap<String, VueCluster>>,
    en_cours: Mutex<BTreeMap<String, EnOperation>>,
    /// Surveillance après opération : (génération, état), voir `surveillance.rs`.
    pub(super) surveillances: Mutex<BTreeMap<String, (u64, super::surveillance::VueSurveillance)>>,
}

/// Nom d'une étape par membre et phase : sert aussi à reconnaître, à la reprise, les membres terminés.
pub fn nom_etape(membre: &str, phase: &str) -> String {
    format!("Membre {membre} : {phase}")
}
pub const PHASE_ACTION: &str = "action Coolify";
pub const PHASE_SANTE: &str = "santé";
pub const PHASE_CONTROLES: &str = "contrôles du membre";
pub const PHASE_CONVERGENCE: &str = "convergence du groupe";
pub const PHASE_STABILISATION: &str = "stabilisation";

impl ClusterService {
    pub fn new(
        depot: Arc<dyn DepotClusters>,
        coolify: Arc<dyn CoolifyCluster>,
        controles: Arc<dyn Controles>,
        audit: Arc<dyn AuditStore>,
        store: Arc<dyn RunStore>,
        clock: Arc<dyn Clock>,
        config: ConfigCluster,
    ) -> Arc<Self> {
        Arc::new(Self {
            depot,
            coolify,
            controles,
            audit,
            store,
            clock,
            config,
            defs: Mutex::new(ClustersLus::default()),
            etats: Mutex::new(BTreeMap::new()),
            en_cours: Mutex::new(BTreeMap::new()),
            surveillances: Mutex::new(BTreeMap::new()),
        })
    }

    pub fn config(&self) -> &ConfigCluster {
        &self.config
    }

    /// Relit les définitions du dépôt (le clone est mis à jour par `depot-synchronisation`).
    pub async fn rafraichir(&self) -> ClustersLus {
        let l = self.depot.lire().await;
        *self.defs.lock().unwrap() = l.clone();
        l
    }

    /// Dernière lecture des définitions (synchrone : validation des entrées, conflits déclarés).
    pub fn definitions(&self) -> ClustersLus {
        self.defs.lock().unwrap().clone()
    }

    pub fn definition(&self, nom: &str) -> Option<Cluster> {
        self.defs.lock().unwrap().clusters.get(nom).cloned()
    }

    pub fn en_operation(&self, cluster: &str) -> Option<EnOperation> {
        self.en_cours.lock().unwrap().get(cluster).cloned()
    }

    pub fn dernier(&self, cluster: &str) -> Option<VueCluster> {
        self.etats.lock().unwrap().get(cluster).cloned()
    }

    pub fn derniers(&self) -> Vec<VueCluster> {
        self.etats.lock().unwrap().values().cloned().collect()
    }

    // ------------------------------------------------------------------ lecture

    /// Évalue un membre : tous ses contrôles typés, puis le contrôle de groupe. Un échec de lecture est `Inconnu`, jamais `Ok`.
    async fn lire_membre(
        &self,
        def: &Cluster,
        id: &str,
        liaisons: &BTreeMap<String, Liaison>,
    ) -> (EtatMembre, Vec<VueRessource>) {
        let m = &def.membres[id];
        let mut statuts: BTreeMap<String, Result<StatutRessource, String>> = BTreeMap::new();
        let mut vues = vec![];
        for r in &m.ressources {
            let (statut, uuid, equipe) = match liaisons.get(&r.stack) {
                None => (Err("pas de liaison Coolify".to_string()), None, None),
                Some(l) => (
                    self.coolify
                        .statut_ressource(l)
                        .await
                        .map_err(|e| e.summary()),
                    Some(l.uuid.clone()),
                    Some(l.equipe.clone()),
                ),
            };
            vues.push(VueRessource {
                stack: r.stack.clone(),
                role: format!("{:?}", r.role).to_lowercase(),
                optionnelle: r.optionnelle,
                uuid,
                equipe,
                statut: match &statut {
                    Ok(s) => s.statut.clone(),
                    Err(e) => format!("illisible ({e})"),
                },
            });
            statuts.insert(r.stack.clone(), statut);
        }
        let mut etat = EtatMembre::default();
        for c in &m.controles {
            let e = match c {
                Controle::CoolifySante { ressource, attendu } => {
                    let cibles: Vec<&str> = m
                        .ressources
                        .iter()
                        .filter(|r| match ressource {
                            Some(x) => &r.stack == x,
                            None => !r.optionnelle,
                        })
                        .map(|r| r.stack.as_str())
                        .collect();
                    let mut res = EtatControle::Ok;
                    for s in cibles {
                        match &statuts[s] {
                            Err(e) => {
                                res = EtatControle::Inconnu(format!("{s} : {e}"));
                                break;
                            }
                            Ok(st) if &st.statut != attendu => {
                                res = EtatControle::Ko(format!(
                                    "{s} : {} (attendu {attendu})",
                                    if st.statut.is_empty() {
                                        "inconnu"
                                    } else {
                                        &st.statut
                                    }
                                ));
                                break;
                            }
                            Ok(_) => {}
                        }
                    }
                    res
                }
                autre => {
                    self.controles
                        .evaluer(&avec_hote(autre, m.hote.as_deref()), def.membres.len())
                        .await
                }
            };
            etat.controles.push(ControleEvalue {
                libelle: c.libelle(),
                etat: e,
            });
        }
        if let Some(g) = &def.groupe {
            let c = avec_hote(&g.controle, m.hote.as_deref());
            let e = self.controles.evaluer(&c, def.membres.len()).await;
            etat.groupe = Some(ControleEvalue {
                libelle: c.libelle(),
                etat: e,
            });
        }
        if let Some(cp) = &def.compatibilite {
            if let Some(h) = &m.hote {
                etat.version = self.controles.version_en_marche(h, &cp.source).await;
            }
        }
        etat.commit = m
            .ressources
            .iter()
            .find_map(|r| match statuts.get(&r.stack) {
                Some(Ok(s)) => s.commit.clone(),
                _ => None,
            });
        (etat, vues)
    }

    async fn lire_tous(
        &self,
        def: &Cluster,
        liaisons: &BTreeMap<String, Liaison>,
    ) -> (EtatCluster, BTreeMap<String, Vec<VueRessource>>) {
        let mut e = EtatCluster::default();
        let mut v = BTreeMap::new();
        for id in def.membres.keys() {
            let (m, r) = self.lire_membre(def, id, liaisons).await;
            e.membres.insert(id.clone(), m);
            v.insert(id.clone(), r);
        }
        (e, v)
    }

    /// Opérations d'écriture de ce cluster lancées depuis `depuis` (hors aperçus) : base du seuil journalier.
    pub async fn operations_depuis(
        &self,
        cluster: &str,
        depuis: chrono::DateTime<chrono::Utc>,
    ) -> usize {
        self.store
            .list(500)
            .await
            .unwrap_or_default()
            .iter()
            .filter(|r| r.pipeline == PIPELINE_CLUSTER_REDEMARRAGE && r.started_at >= depuis)
            .filter(|r| r.params.get("cluster").and_then(Value::as_str) == Some(cluster))
            .filter(|r| r.params.get("apercu").and_then(Value::as_bool) != Some(true))
            .count()
    }

    /// Validation supplémentaire (second écran + `confirmation_forte`) : seuil quotidien dépassé ou ressource à impact incluse.
    pub async fn confirmation_forte_requise(&self, demande: &Demande) -> bool {
        let Some(def) = self.definition(&demande.cluster) else {
            return true;
        };
        let impact = demande.avec_optionnelles
            && def
                .membres
                .values()
                .flat_map(|m| &m.ressources)
                .any(|r| r.optionnelle && r.impact.is_some());
        let n = self
            .operations_depuis(
                &demande.cluster,
                self.clock.now() - chrono::Duration::hours(24),
            )
            .await;
        impact || n >= def.seuils.operations_par_jour as usize
    }

    /// Lit l'état d'un cluster (lecture seule) et le garde pour les pages.
    pub async fn lire(&self, nom: &str) -> Result<VueCluster, AppError> {
        let lus = self.rafraichir().await;
        let Some(def) = lus.clusters.get(nom).cloned() else {
            return Err(AppError::NotFound(format!("cluster {nom} inconnu")));
        };
        let liaisons = self.depot.liaisons(&def).await;
        let (etat, vues) = self.lire_tous(&def, &liaisons).await;
        let mut avert = vec![];
        let runs = self.store.list(500).await.unwrap_or_default();
        let mine: Vec<&Run> = runs
            .iter()
            .filter(|r| r.pipeline == PIPELINE_CLUSTER_REDEMARRAGE)
            .filter(|r| r.params.get("cluster").and_then(Value::as_str) == Some(nom))
            .filter(|r| r.params.get("apercu").and_then(Value::as_bool) != Some(true))
            .collect();
        let der = mine.first().map(|r| DerniereOperation {
            run_id: r.id.clone(),
            statut: r.status,
            mode: r
                .params
                .get("mode")
                .and_then(Value::as_str)
                .unwrap_or("redemarrer")
                .into(),
            acteur: r.trigger.actor.clone(),
            debut: r.started_at,
            resume: r
                .report
                .as_ref()
                .map(|x| x.summary.clone())
                .unwrap_or_default(),
        });
        let alerte = mine.first().and_then(|r| match r.status {
            RunStatus::Failed | RunStatus::Interrupted => Some(format!(
                "le cluster {nom} peut être dans un état intermédiaire : la dernière opération ({}) s'est terminée en {}",
                r.id,
                if r.status == RunStatus::Failed { "échec" } else { "interruption" }
            )),
            _ => None,
        });
        let operations_24h = mine
            .iter()
            .filter(|r| r.started_at >= self.clock.now() - chrono::Duration::hours(24))
            .count();
        let en_op = self.en_operation(nom);
        let complet = etat.complet();
        let global = if en_op.is_some() {
            EtatGlobal::EnOperation
        } else if etat.membres.values().all(|m| m.injoignable()) {
            EtatGlobal::Inconnu
        } else if complet {
            EtatGlobal::Complet
        } else {
            EtatGlobal::Degrade
        };
        if !etat.groupe_mesure() {
            avert.push("convergence non mesurée".into());
        }
        let mut versions: Vec<String> = etat
            .membres
            .values()
            .filter_map(|m| m.version.clone())
            .collect();
        versions.sort();
        versions.dedup();
        let retard = match (
            self.depot.dernier_commit(&def).await,
            etat.membres.values().find_map(|m| m.commit.clone()),
        ) {
            (Some(d), Some(c)) if !c.is_empty() => Some(!(d.starts_with(&c) || c.starts_with(&d))),
            _ => None,
        };
        let vue = VueCluster {
            cluster: def.cluster.clone(),
            titre: def.titre.clone(),
            mode_ecriture: self.config.mode_de(nom),
            modes: def.modes.clone(),
            etat: global,
            complet,
            lu_a: self.clock.now(),
            taille_groupe: None,
            groupe_mesure: etat.groupe_mesure(),
            membres: def
                .membres
                .iter()
                .map(|(id, m)| {
                    let e = etat.membres[id].clone();
                    VueMembre {
                        id: id.clone(),
                        titre: m.titre.clone(),
                        sain: e.sain(),
                        injoignable: e.injoignable(),
                        etat: e,
                        ressources: vues.get(id).cloned().unwrap_or_default(),
                    }
                })
                .collect(),
            ordre: [
                ("redemarrer".to_string(), def.ordre.redemarrer.clone()),
                ("redeployer".to_string(), def.ordre.redeployer.clone()),
            ]
            .into(),
            dependance_du_deployer: def.dependance_du_deployer,
            optionnelles: def
                .membres
                .values()
                .any(|m| m.ressources.iter().any(|r| r.optionnelle)),
            impact: def
                .membres
                .values()
                .flat_map(|m| &m.ressources)
                .any(|r| r.impact.is_some()),
            seuil_par_jour: def.seuils.operations_par_jour,
            operations_24h,
            en_operation: en_op,
            derniere_operation: der,
            alerte,
            retard_deploiement: retard,
            versions,
            avertissements: avert,
        };
        self.etats
            .lock()
            .unwrap()
            .insert(nom.to_string(), vue.clone());
        Ok(vue)
    }

    // ------------------------------------------------------------------ attentes

    /// Attend qu'une condition soit remplie : `test` renvoie `Err(cause)` tant qu'elle ne l'est pas. Arrêt au délai de la phase ou au
    /// délai total (arrêt dur). Une trace d'avancement toutes les 30 s ; une trace `debug` à chaque tour.
    async fn attendre<F, Fut>(
        &self,
        ctx: &RunContext,
        etape: &str,
        quoi: &str,
        delai: Duration,
        total: Instant,
        mut test: F,
    ) -> Result<(), String>
    where
        F: FnMut() -> Fut,
        Fut: std::future::Future<Output = Result<(), String>>,
    {
        let debut = Instant::now();
        let mut derniere = debut;
        loop {
            let cause = match test().await {
                Ok(()) => return Ok(()),
                Err(c) => c,
            };
            if let Some(f) = cause.strip_prefix("FATAL:") {
                return Err(f.to_string());
            }
            ctx.log(
                deployer_domain::Level::Debug,
                etape,
                format!("{quoi} : {cause}"),
            );
            let ecoule = Instant::now() - debut;
            if Instant::now() >= total {
                return Err(format!(
                    "délai total de l'opération dépassé ({quoi} : {cause})"
                ));
            }
            if ecoule >= delai {
                return Err(format!(
                    "délai de {} s dépassé ({quoi}) : {cause}",
                    delai.as_secs()
                ));
            }
            if Instant::now() - derniere >= AVANCEMENT {
                derniere = Instant::now();
                ctx.info(
                    etape,
                    format!(
                        "{quoi} : attente, {} s / {} s ({cause})",
                        ecoule.as_secs(),
                        delai.as_secs()
                    ),
                );
            }
            let reste = delai.saturating_sub(ecoule).min(total - Instant::now());
            tokio::time::sleep(TOUR.min(reste.max(Duration::from_millis(1)))).await;
        }
    }

    // ------------------------------------------------------------------ audit

    fn noter(
        &self,
        ctx: &RunContext,
        action: &str,
        cluster: &str,
        membre: &str,
        diff: String,
        resultat: &str,
    ) -> Result<(), String> {
        self.audit
            .ajouter(&NouvelleEntree {
                at: self.clock.now(),
                acteur: ctx.actor(),
                role: "administrateur".into(),
                action: action.into(),
                realm: cluster.into(),
                client_id: membre.into(),
                diff_redige: diff,
                resultat: resultat.into(),
                plan: ctx.run_id(),
                domaine: DOMAINE_CLUSTER.into(),
                ip: None,
                run_id: Some(ctx.run_id()),
            })
            .map(|_| ())
            .map_err(|e| format!("journal d'audit : {e}"))
    }

    // ------------------------------------------------------------------ exécution

    /// Reprise : membres dont la phase « contrôles du membre » est terminée en succès dans la tâche `id`.
    async fn termines_de(&self, id: &str, d: &Demande) -> Result<Vec<String>, String> {
        let Some(run) = self.store.get(id).await.map_err(|e| e.to_string())? else {
            return Err(format!("tâche {id} introuvable"));
        };
        if run.pipeline != PIPELINE_CLUSTER_REDEMARRAGE
            || run.params.get("cluster").and_then(Value::as_str) != Some(&d.cluster)
        {
            return Err(format!(
                "la tâche {id} n'est pas un redémarrage de {}",
                d.cluster
            ));
        }
        if !matches!(run.status, RunStatus::Failed | RunStatus::Interrupted) {
            return Err(format!(
                "la tâche {id} n'est ni en échec ni interrompue : rien à reprendre"
            ));
        }
        let steps = run.report.map(|r| r.steps).unwrap_or_default();
        Ok(steps
            .iter()
            .filter(|s| s.status != StepStatus::Failed)
            .filter_map(|s| {
                s.name
                    .strip_prefix("Membre ")
                    .and_then(|x| x.strip_suffix(&format!(" : {PHASE_CONTROLES}")))
                    .map(str::to_string)
            })
            .collect())
    }

    pub async fn executer(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let d = Demande::depuis(ctx.params()).map_err(AppError::Other)?;
        let debut = Instant::now();
        let mut resultats: Vec<ResultatMembre> = vec![];
        let r = self.derouler(ctx, &d, &mut resultats).await;
        self.en_cours.lock().unwrap().remove(&d.cluster);
        let steps = ctx.steps.lock().unwrap().clone();
        let duree = (Instant::now() - debut).as_secs();
        let membres_json = json!(resultats);
        Ok(match r {
            Ok((resume, commit, avert)) => {
                if !d.apercu {
                    let _ = self.noter(ctx, "cluster.fin", &d.cluster, "", resume.clone(), "ok");
                }
                Report {
                    summary: resume,
                    steps,
                    findings: avert
                        .into_iter()
                        .map(|a| {
                            Finding::new(
                                "cluster-avertissement",
                                Severity::Warning,
                                d.cluster.clone(),
                                a,
                            )
                        })
                        .collect(),
                    result: json!({
                        "cluster": d.cluster, "mode": d.mode.nom(), "apercu": d.apercu,
                        "membres": membres_json, "commit": commit, "duree_s": duree,
                    }),
                }
            }
            Err(e) => {
                let etat = self.etat_en_clair(&d, &resultats);
                if !d.apercu {
                    let _ = self.noter(
                        ctx,
                        "cluster.fin",
                        &d.cluster,
                        "",
                        etat.clone(),
                        &format!("echec : {}", e.cause),
                    );
                }
                Report {
                    summary: format!("échec ({}) : {} — {etat}", e.etape, e.cause),
                    steps,
                    findings: vec![Finding::new(
                        "cluster-echec",
                        Severity::Error,
                        d.cluster.clone(),
                        format!("{} : {} — {etat}", e.etape, e.cause),
                    )],
                    result: json!({
                        "cluster": d.cluster, "mode": d.mode.nom(), "apercu": d.apercu,
                        "membres": membres_json, "duree_s": duree, "echec": {"etape": e.etape, "cause": e.cause},
                    }),
                }
            }
        })
    }

    /// État du cluster en clair, à l'arrêt : qui est sain et non touché, qui est en échec.
    fn etat_en_clair(&self, d: &Demande, r: &[ResultatMembre]) -> String {
        let Some(def) = self.definition(&d.cluster) else {
            return String::new();
        };
        let mut p = vec![];
        for id in def.ordre_pour(d.mode) {
            match r.iter().find(|m| &m.id == id) {
                Some(m) if m.statut == "ok" => p.push(format!("membre {id} redémarré et sain")),
                Some(m) => p.push(format!("membre {id} en échec ({})", m.statut)),
                None => p.push(format!("membre {id} non touché")),
            }
        }
        format!("{} ; aucune action sur les membres suivants", p.join(" ; "))
    }

    async fn derouler(
        &self,
        ctx: &RunContext,
        d: &Demande,
        resultats: &mut Vec<ResultatMembre>,
    ) -> Result<(String, Option<String>, Vec<String>), Echec> {
        let ko = |etape: &str, cause: String| Echec {
            etape: etape.into(),
            cause,
        };
        let mut avertissements: Vec<String> = vec![];
        let ecriture = !d.apercu;
        let mode_ecr = self.config.mode_de(&d.cluster);
        // 1. Plan : définition, mode d'écriture, liaisons.
        let (def, liaisons) = ctx
            .step_with("Plan", async {
                let lus = self.rafraichir().await;
                let def = lus
                    .clusters
                    .get(&d.cluster)
                    .cloned()
                    .ok_or_else(|| AppError::NotFound(format!("cluster {} inconnu", d.cluster)))?;
                if mode_ecr == ModeEcriture::Off {
                    return Err(AppError::Other(
                        "les clusters sont désactivés (mode off)".into(),
                    ));
                }
                if ecriture && mode_ecr != ModeEcriture::Ecriture {
                    return Err(AppError::Other(
                        "mode lecture : le redémarrage est refusé (DEPLOYER_CLUSTER_MODE=ecriture requis)"
                            .into(),
                    ));
                }
                if !def.modes.contains(&d.mode) {
                    return Err(AppError::Other(RefusPlan::ModeInterdit(d.mode).to_string()));
                }
                let liaisons = self.depot.liaisons(&def).await;
                let mut manque = vec![];
                for m in def.membres.values() {
                    for r in &m.ressources {
                        if !liaisons.contains_key(&r.stack) {
                            manque.push(r.stack.clone());
                        }
                    }
                }
                if !manque.is_empty() {
                    return Err(AppError::Other(format!(
                        "ressource(s) sans liaison Coolify : {}",
                        manque.join(", ")
                    )));
                }
                let detail = format!(
                    "cluster {} ({}), mode {}, {} membre(s), ordre {}",
                    def.cluster,
                    def.titre,
                    d.mode.nom(),
                    def.membres.len(),
                    def.ordre_pour(d.mode).join(" → ")
                );
                Ok(((def, liaisons), StepOutcome::ok(detail)))
            })
            .await
            .map_err(|e| ko("Plan", e.to_string()))?;
        // Sélection effective : membres demandés, moins ceux qu'une reprise saute (rejouée sur l'état réel).
        let mut selection = d.membres.clone();
        let mut saute: Vec<String> = vec![];
        if let Some(prec) = &d.reprise_de {
            saute = self.termines_de(prec, d).await.map_err(|e| ko("Plan", e))?;
            let tous: Vec<String> = if selection.is_empty() {
                def.membres.keys().cloned().collect()
            } else {
                selection.clone()
            };
            selection = tous.into_iter().filter(|m| !saute.contains(m)).collect();
            if selection.is_empty() {
                return Err(ko(
                    "Plan",
                    "tous les membres sont déjà terminés : rien à reprendre".into(),
                ));
            }
            ctx.info(
                "Plan",
                format!(
                    "reprise de {prec} : membres déjà terminés {}",
                    saute.join(", ")
                ),
            );
        }
        for s in &selection {
            if !def.membres.contains_key(s) {
                return Err(ko("Plan", RefusPlan::MembreInconnu(s.clone()).to_string()));
            }
        }
        if ecriture {
            self.arreter_surveillance(&d.cluster, "une nouvelle opération a démarré");
            self.en_cours.lock().unwrap().insert(
                d.cluster.clone(),
                EnOperation {
                    run_id: ctx.run_id(),
                    depuis: self.clock.now(),
                },
            );
        }
        // 2. Exclusions : file Coolify (les conflits entre tâches sont refusés par le répartiteur).
        ctx.step_with("Exclusions", async {
            let mut els = vec![];
            let mut occupe = vec![];
            for (id, m) in &def.membres {
                if !selection.is_empty() && !selection.contains(id) {
                    continue;
                }
                for r in &m.ressources {
                    let l = &liaisons[&r.stack];
                    match self.coolify.deploiements_en_cours(l).await {
                        Ok(0) => {}
                        Ok(n) => {
                            occupe.push(format!("{} ({n})", r.stack));
                            els.push(StepElement {
                                kind: "ressource Coolify".into(),
                                key: r.stack.clone(),
                                action: "file occupée".into(),
                                status: StepStatus::Failed,
                                detail: format!("{n} déploiement(s) en cours ou en file"),
                                ..Default::default()
                            });
                        }
                        Err(e) => {
                            occupe.push(format!("{} (illisible : {})", r.stack, e.summary()));
                            els.push(StepElement {
                                kind: "ressource Coolify".into(),
                                key: r.stack.clone(),
                                action: "file illisible".into(),
                                status: StepStatus::Failed,
                                detail: e.summary(),
                                ..Default::default()
                            });
                        }
                    }
                }
            }
            if occupe.is_empty() {
                Ok(((), StepOutcome::ok("aucun déploiement Coolify en cours")))
            } else {
                Err(AppError::Other(format!(
                    "déploiement Coolify en cours ou file illisible : {}",
                    occupe.join(", ")
                )))
            }
        })
        .await
        .map_err(|e| ko("Exclusions", e.to_string()))?;
        // 3. État initial.
        let (avant, _vues) = ctx
            .step_with("État initial", async {
                let (e, v) = self.lire_tous(&def, &liaisons).await;
                let els: Vec<StepElement> = e
                    .membres
                    .iter()
                    .map(|(id, m)| StepElement {
                        kind: "membre".into(),
                        key: id.clone(),
                        action: if m.sain() {
                            "sain".into()
                        } else if m.injoignable() {
                            "injoignable".into()
                        } else {
                            "hors service".into()
                        },
                        status: if m.sain() {
                            StepStatus::Ok
                        } else {
                            StepStatus::Warning
                        },
                        detail: m.causes().join(" ; "),
                        ..Default::default()
                    })
                    .collect();
                let o = StepOutcome::ok(format!(
                    "{} membre(s) sain(s) sur {}",
                    e.membres.values().filter(|m| m.sain()).count(),
                    e.membres.len()
                ))
                .with_elements(els);
                Ok(((e, v), o))
            })
            .await
            .map_err(|e| ko("État initial", e.to_string()))?;
        // 4. Contrôles préalables bloquants.
        let (plan, mut avert) = ctx
            .step_with("Contrôles préalables", async {
                let mut avert: Vec<String> = vec![];
                let uuids: BTreeMap<String, String> = liaisons
                    .iter()
                    .map(|(k, v)| (k.clone(), v.uuid.clone()))
                    .collect();
                let plan = planifier(&def, d.mode, &selection_pour_plan(&def, &selection), d.avec_optionnelles, &avant, &uuids)
                    .map_err(|r| AppError::Other(r.to_string()))?;
                if !avant.groupe_mesure() {
                    avert.push("convergence non mesurée : la définition n'a pas de contrôle de groupe".into());
                }
                // « Automatic Deploy » désactivé sur les ressources visées.
                for a in plan.actions() {
                    for r in &a.ressources {
                        let l = &liaisons[&r.stack];
                        match self.coolify.statut_ressource(l).await {
                            Ok(s) => match s.deploiement_auto {
                                Some(true) => {
                                    return Err(AppError::Other(format!(
                                        "« Automatic Deploy » est actif sur {} : un push relancerait un déploiement non maîtrisé",
                                        r.stack
                                    )))
                                }
                                None => avert.push(format!(
                                    "« Automatic Deploy » non vérifiable sur {} : {}. À vérifier à la main dans Coolify : Configuration > Advanced > Auto Deploy (doit être désactivé)",
                                    r.stack,
                                    s.deploiement_auto_cause.as_deref().unwrap_or("l'API Coolify ne l'indique pas")
                                )),
                                Some(false) => {}
                            },
                            Err(e) => {
                                return Err(AppError::Other(format!("état de {} illisible : {}{}", r.stack, e.summary(), e.hint())))
                            }
                        }
                    }
                }
                // Compatibilité de version.
                if let Some(cp) = &def.compatibilite {
                    let cible = self.depot.version_cible(&def).await;
                    let marche: Vec<(&String, &String)> = avant
                        .membres
                        .iter()
                        .filter_map(|(k, m)| m.version.as_ref().map(|v| (k, v)))
                        .collect();
                    match (&cible, marche.first()) {
                        (Some(c), Some((_, v))) if d.mode == Mode::Redeployer => {
                            if !marche.iter().all(|(_, mv)| meme_mineure(mv, c)) {
                                return Err(AppError::Other(format!(
                                    "versions incompatibles pour un redéploiement progressif (en marche {v}, cible {c}, règle {}) : procédure manuelle d'arrêt complet",
                                    cp.regle
                                )));
                            }
                        }
                        (None, _) | (_, None) if d.mode == Mode::Redeployer => avert.push("compatibilité de version non mesurée".into()),
                        _ => {}
                    }
                }
                if d.mode == Mode::Redeployer {
                    match self.depot.revision().await {
                        Some(r) => ctx.info("Contrôles préalables", format!("commit visé : {r}")),
                        None => avert.push("commit visé inconnu : le clone du dépôt n'indique pas de révision".into()),
                    }
                }
                let detail = format!(
                    "plan : {}{}",
                    plan.membres().join(" → "),
                    if plan.reparation() { " (réparation)" } else { "" }
                );
                let mut o = StepOutcome::ok(detail);
                if !avert.is_empty() {
                    o.status = StepStatus::Warning;
                    o.detail = format!("{} ; {}", o.detail, avert.join(" ; "));
                }
                Ok(((plan, avert), o))
            })
            .await
            .map_err(|e| ko("Contrôles préalables", e.to_string()))?;
        avertissements.append(&mut avert);
        if d.apercu {
            let resume = format!(
                "aperçu : {} {} (aucune écriture) — {}",
                d.mode.nom(),
                plan.membres().join(" → "),
                if plan.impact() {
                    "ressource à impact incluse"
                } else {
                    "sans impact attendu"
                }
            );
            for a in plan.actions() {
                resultats.push(ResultatMembre {
                    id: a.membre.clone(),
                    statut: "aperçu".into(),
                    impact: a.ressources.iter().any(|r| r.impact.is_some()),
                    stacks: a.ressources.iter().map(|r| r.stack.clone()).collect(),
                    ..Default::default()
                });
            }
            return Ok((resume, None, avertissements));
        }
        // 5. Intention d'écriture : journal d'audit avant tout appel à Coolify.
        self.noter(
            ctx,
            "cluster.demarrage",
            &d.cluster,
            "",
            format!(
                "{} {}{}{}",
                d.mode.nom(),
                plan.membres().join(", "),
                if d.avec_optionnelles {
                    ", avec optionnelles"
                } else {
                    ""
                },
                d.reprise_de
                    .as_deref()
                    .map(|r| format!(", reprise de {r}"))
                    .unwrap_or_default()
            ),
            "tentative",
        )
        .map_err(|e| ko("Audit", e))?;
        let total = Instant::now() + Duration::from_secs(def.delais.total);
        // Membres sautés (reprise) : consignés.
        for s in &saute {
            resultats.push(ResultatMembre {
                id: s.clone(),
                statut: "ok".into(),
                avant: "terminé avant la reprise".into(),
                apres: "terminé avant la reprise".into(),
                duree_s: 0,
                ..Default::default()
            });
        }
        let commit_visé = if d.mode == Mode::Redeployer {
            self.depot.revision().await
        } else {
            None
        };
        // 6. Par membre, dans l'ordre : action → santé → contrôles → convergence → stabilisation.
        for a in plan.actions() {
            let t0 = Instant::now();
            let av = description(avant.membres.get(&a.membre));
            self.noter(
                ctx,
                "cluster.membre",
                &d.cluster,
                &a.membre,
                format!("{} (avant : {av})", d.mode.nom()),
                "tentative",
            )
            .map_err(|e| ko("Audit", e))?;
            let r = self.membre(ctx, &def, d, a, &liaisons, total).await;
            let ap = match &r {
                Ok(m) => m.clone(),
                Err(_) => String::new(),
            };
            match r {
                Ok(_) => {
                    let duree = (Instant::now() - t0).as_secs();
                    resultats.push(ResultatMembre {
                        id: a.membre.clone(),
                        statut: "ok".into(),
                        avant: av.clone(),
                        apres: ap.clone(),
                        duree_s: duree,
                        ..Default::default()
                    });
                    let _ = self.noter(
                        ctx,
                        "cluster.membre",
                        &d.cluster,
                        &a.membre,
                        format!("{av} → {ap}"),
                        "ok",
                    );
                }
                Err(e) => {
                    resultats.push(ResultatMembre {
                        id: a.membre.clone(),
                        statut: format!("échec : {}", e.cause),
                        avant: av,
                        apres: String::new(),
                        duree_s: (Instant::now() - t0).as_secs(),
                        ..Default::default()
                    });
                    let _ = self.noter(
                        ctx,
                        "cluster.membre",
                        &d.cluster,
                        &a.membre,
                        e.etape.clone(),
                        &format!("echec : {}", e.cause),
                    );
                    return Err(e);
                }
            }
        }
        // 7. Vérification finale.
        let (resume, commit, mut avert2) = ctx
            .step_with("Vérification finale", async {
                let (e, _) = self.lire_tous(&def, &liaisons).await;
                let mut avert = vec![];
                if !e.complet() {
                    let causes: Vec<String> = e.membres.iter().flat_map(|(k, m)| m.causes().into_iter().map(move |c| format!("{k} : {c}"))).collect();
                    return Err(AppError::Other(format!("le cluster n'est pas complet : {}", causes.join(" ; "))));
                }
                let versions: std::collections::BTreeSet<&String> = e.membres.values().filter_map(|m| m.version.as_ref()).collect();
                if versions.len() > 1 {
                    avert.push(format!("versions différentes entre membres : {}", versions.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
                }
                let commits: std::collections::BTreeSet<&String> = e.membres.values().filter_map(|m| m.commit.as_ref()).filter(|c| !c.is_empty()).collect();
                if d.mode == Mode::Redeployer && commits.len() > 1 {
                    avert.push(format!("les membres n'ont pas déployé le même commit ({}) : un push est probablement survenu pendant l'opération", commits.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")));
                }
                let commit = commits.iter().next().map(|s| (*s).clone()).or(commit_visé.clone());
                let resume = format!(
                    "{} terminé : {} sain(s), cluster complet{}",
                    d.mode.nom(),
                    plan.membres().join(" → "),
                    if e.groupe_mesure() { ", groupe convergé" } else { ", convergence non mesurée" }
                );
                let mut o = StepOutcome::ok(resume.clone());
                if !avert.is_empty() {
                    o.status = StepStatus::Warning;
                    o.detail = format!("{resume} ; {}", avert.join(" ; "));
                }
                Ok(((resume, commit, avert), o))
            })
            .await
            .map_err(|e| ko("Vérification finale", e.to_string()))?;
        avertissements.append(&mut avert2);
        Ok((resume, commit, avertissements))
    }

    /// Traite un membre : renvoie sa description après l'opération.
    async fn membre(
        &self,
        ctx: &RunContext,
        def: &Cluster,
        d: &Demande,
        a: &ActionMembre,
        liaisons: &BTreeMap<String, Liaison>,
        total: Instant,
    ) -> Result<String, Echec> {
        let id = a.membre.as_str();
        let dl = def.delais;
        let m = &def.membres[id];
        let ko = |phase: &str, cause: String| Echec {
            etape: nom_etape(id, phase),
            cause,
        };
        // Action Coolify : redémarrage ou déploiement de chaque ressource, dans l'ordre du plan.
        let appel = |nouvelle: bool| async move {
            let mut deploiements: Vec<(Liaison, Option<String>)> = vec![];
            for r in &a.ressources {
                let l = &liaisons[&r.stack];
                let r = if d.mode == Mode::Redeployer && !nouvelle {
                    self.coolify.deployer(l).await.map(Some)
                } else {
                    self.coolify.redemarrer(l).await
                };
                deploiements.push((l.clone(), r.map_err(|e| e.summary())?));
            }
            Ok::<_, String>(deploiements)
        };
        let nom = nom_etape(id, PHASE_ACTION);
        let deploiements = ctx
            .step_with(&nom, async {
                let dep = appel(false).await.map_err(AppError::Other)?;
                for (l, dep_uuid) in &dep {
                    if let Some(u) = dep_uuid {
                        let l = l.clone();
                        let u = u.clone();
                        self.attendre(
                            ctx,
                            &nom,
                            &format!("déploiement {}", short(&u)),
                            Duration::from_secs(dl.coolify),
                            total,
                            || async {
                                match self.coolify.statut_deploiement(&l, &u).await {
                                    Ok(s) if s.status == "finished" => Ok(()),
                                    Ok(s)
                                        if matches!(
                                            s.status.as_str(),
                                            "failed" | "cancelled-by-user"
                                        ) =>
                                    {
                                        Err(format!(
                                            "FATAL:déploiement {} ({})",
                                            s.status,
                                            short(&u)
                                        ))
                                    }
                                    Ok(s) => Err(format!("déploiement {}", s.status)),
                                    Err(e) => Err(e.summary()),
                                }
                            },
                        )
                        .await
                        .map_err(AppError::Other)?;
                    }
                }
                Ok((
                    dep,
                    StepOutcome::ok(format!(
                        "{} ressource(s) {}",
                        a.ressources.len(),
                        if d.mode == Mode::Redeployer {
                            "déployée(s)"
                        } else {
                            "redémarrée(s)"
                        }
                    )),
                ))
            })
            .await
            .map_err(|e| ko(PHASE_ACTION, e.to_string()))?;
        drop(deploiements);
        // Laisse à Coolify le temps de refléter le redémarrage avant de lire la santé (sinon l'ancien état « healthy » serait lu).
        if d.mode == Mode::Redemarrer {
            tokio::time::sleep(TOUR).await;
        }
        // Santé, avec une seule relance automatique.
        let nom = nom_etape(id, PHASE_SANTE);
        let sante = |c: &Cluster| {
            let c = c.clone();
            let liaisons = liaisons.clone();
            let id = id.to_string();
            async move {
                let (e, _) = self.lire_membre(&c, &id, &liaisons).await;
                let ko: Vec<String> = e
                    .controles
                    .iter()
                    .filter(|x| x.etat != EtatControle::Ok && x.libelle.starts_with("Coolify"))
                    .map(|x| format!("{} : {}", x.libelle, x.etat.cause()))
                    .collect();
                if ko.is_empty() {
                    Ok(())
                } else {
                    Err(ko.join(" ; "))
                }
            }
        };
        ctx.step_with(&nom, async {
            let mut r = self
                .attendre(ctx, &nom, "santé Coolify", Duration::from_secs(dl.sante), total, || sante(def))
                .await;
            if let Err(e) = &r {
                if !e.contains("délai total") {
                    ctx.warn(&nom, format!("Nouvelle tentative : le membre {id} n'est pas revenu sain ({e}) ; second redémarrage de ses ressources"));
                    for res in &a.ressources {
                        self.coolify.redemarrer(&liaisons[&res.stack]).await.map_err(|e| AppError::Other(e.summary()))?;
                    }
                    r = self
                        .attendre(ctx, &nom, "santé Coolify (nouvelle tentative)", Duration::from_secs(dl.sante), total, || sante(def))
                        .await;
                }
            }
            r.map_err(AppError::Other)?;
            Ok(((), StepOutcome::ok(format!("{id} : running:healthy"))))
        })
        .await
        .map_err(|e| ko(PHASE_SANTE, e.to_string()))?;
        // Contrôles du membre (tous Ok ensemble).
        let nom = nom_etape(id, PHASE_CONTROLES);
        ctx.step_with(&nom, async {
            self.attendre(
                ctx,
                &nom,
                "contrôles du membre",
                Duration::from_secs(dl.sante),
                total,
                || async {
                    let (e, _) = self.lire_membre(def, id, liaisons).await;
                    if e.sain() {
                        Ok(())
                    } else {
                        let inj = if e.injoignable() {
                            " (sonde injoignable depuis le deployer)"
                        } else {
                            ""
                        };
                        Err(format!("{}{inj}", e.causes().join(" ; ")))
                    }
                },
            )
            .await
            .map_err(AppError::Other)?;
            Ok((
                (),
                StepOutcome::ok(format!("{} contrôle(s) Ok", m.controles.len())),
            ))
        })
        .await
        .map_err(|e| ko(PHASE_CONTROLES, e.to_string()))?;
        // Convergence du groupe.
        let nom = nom_etape(id, PHASE_CONVERGENCE);
        ctx.step_with(&nom, async {
            if def.groupe.is_none() {
                ctx.warn(
                    &nom,
                    "convergence non mesurée : aucun contrôle de groupe dans la définition",
                );
                let mut o = StepOutcome::ok("convergence non mesurée");
                o.status = StepStatus::Warning;
                return Ok(((), o));
            }
            self.attendre(
                ctx,
                &nom,
                "convergence du groupe",
                Duration::from_secs(dl.convergence),
                total,
                || async {
                    let (e, _) = self.lire_tous(def, liaisons).await;
                    let non: Vec<String> = e
                        .membres
                        .iter()
                        .filter(|(_, m)| !m.groupe_ok())
                        .map(|(k, m)| {
                            format!(
                                "{k} : {}",
                                m.groupe
                                    .as_ref()
                                    .map(|g| g.etat.cause().to_string())
                                    .unwrap_or_default()
                            )
                        })
                        .collect();
                    if non.is_empty() {
                        Ok(())
                    } else {
                        Err(non.join(" ; "))
                    }
                },
            )
            .await
            .map_err(AppError::Other)?;
            Ok(((), StepOutcome::ok("groupe de nouveau complet")))
        })
        .await
        .map_err(|e| ko(PHASE_CONVERGENCE, e.to_string()))?;
        // Stabilisation : pause, puis relecture de la santé de tous les membres.
        let nom = nom_etape(id, PHASE_STABILISATION);
        let apres = ctx
            .step_with(&nom, async {
                tokio::time::sleep(Duration::from_secs(dl.stabilisation)).await;
                let (e, _) = self.lire_tous(def, liaisons).await;
                let tombes: Vec<&String> = e.non_sains();
                if !tombes.is_empty() {
                    return Err(AppError::Other(format!(
                        "après la pause de stabilisation, le membre {} n'est plus sain",
                        tombes
                            .iter()
                            .map(|s| s.as_str())
                            .collect::<Vec<_>>()
                            .join(", ")
                    )));
                }
                let desc = description(e.membres.get(id));
                Ok((
                    desc.clone(),
                    StepOutcome::ok(format!("tous les membres sains ({desc})")),
                ))
            })
            .await
            .map_err(|e| ko(PHASE_STABILISATION, e.to_string()))?;
        Ok(apres)
    }

    /// Clé d'exclusion du cluster (pour la pipeline).
    pub fn cle(&self, cluster: &str) -> String {
        cle_exclusion(cluster)
    }
}

fn selection_pour_plan(def: &Cluster, sel: &[String]) -> Vec<String> {
    // Une sélection qui couvre tous les membres équivaut à « tous » (pas une réparation).
    if sel.len() == def.membres.len() {
        vec![]
    } else {
        sel.to_vec()
    }
}

fn short(s: &str) -> String {
    s.chars().take(8).collect()
}

/// « version 26.8.4, commit a1b2c3 » : jamais de secret.
fn description(m: Option<&EtatMembre>) -> String {
    let Some(m) = m else { return "inconnu".into() };
    let mut p = vec![];
    if let Some(v) = &m.version {
        p.push(format!("version {v}"));
    }
    if let Some(c) = &m.commit {
        if !c.is_empty() {
            p.push(format!("commit {}", c.chars().take(7).collect::<String>()));
        }
    }
    if p.is_empty() {
        p.push(if m.sain() {
            "sain".into()
        } else {
            "hors service".into()
        });
    }
    p.join(", ")
}
