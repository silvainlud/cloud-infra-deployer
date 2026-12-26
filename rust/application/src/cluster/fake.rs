//! Doublures en mémoire : un « monde » simulé (membres, Coolify, sondes) piloté par le temps de `tokio::time` (mis en pause dans les
//! tests). Coolify et les sondes lisent le même monde : le test peut enregistrer, à chaque instant, quels membres étaient hors service.

use super::ports::{
    ClustersLus, Controles, CoolifyCluster, DepotClusters, Liaison, StatutRessource,
};
use crate::deploy::{CoolifyDeployment, CoolifyError};
use async_trait::async_trait;
use deployer_domain::cluster::{Cluster, Controle, EtatControle};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::time::Instant;

/// Ce que fait un membre simulé quand on le redémarre.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ComportementMonde {
    Normal,
    /// Coolify refuse l'appel (HTTP 403).
    RefusRestart,
    /// Le membre ne redevient jamais sain.
    NeJamaisSain,
    /// Les contrôles du membre alternent Ok / Ko (jamais stable).
    Oscille,
    /// Le groupe ne converge jamais pour ce membre.
    GroupeNeConverge,
    /// Les sondes HTTP n'atteignent pas le membre (Coolify le dit sain).
    SondeInjoignable,
    /// Le déploiement Coolify se termine en `failed`.
    DeploiementEchoue,
    /// Le membre redevient sain, puis retombe pendant la stabilisation.
    RetombeApres,
    /// Redevient sain seulement après le second redémarrage (une relance automatique suffit).
    SainApresRelance,
}

/// Action demandée à Coolify, enregistrée dans l'ordre.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandeMonde {
    pub quand: Instant,
    pub uuid: String,
    pub action: String,
}

struct Sim {
    hote: String,
    /// Groupe (cluster) auquel le membre appartient : la métrique de taille ne compte que les membres du même groupe.
    groupe: String,
    /// Les ressources annexes (base de données d'un membre) ne comptent pas dans le groupe.
    compte: bool,
    comportement: ComportementMonde,
    /// Intervalles hors service : (début, fin) ; fin absente = jamais revenu.
    hors: Vec<(Instant, Option<Instant>)>,
    arret: Duration,
    version: String,
    commit: String,
    commit_apres: Option<String>,
    deploiements: BTreeMap<String, (Instant, bool)>,
    deploiement_auto: Option<bool>,
    file: usize,
    sondes: u64,
    redemarrages: u32,
    groupe_apres: Duration,
    retombe_a: Option<Instant>,
}

struct Inner {
    membres: BTreeMap<String, Sim>,
    commandes: Vec<CommandeMonde>,
    seq: u64,
}

#[derive(Clone)]
pub struct Monde(Arc<Mutex<Inner>>);

impl Default for Monde {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(Inner {
            membres: BTreeMap::new(),
            commandes: vec![],
            seq: 0,
        })))
    }
}

impl Monde {
    /// Ajoute un membre sain : `uuid` (ressource Coolify) et `hote` (adresse sondée).
    pub fn membre(&self, uuid: &str, hote: &str) -> &Self {
        self.0.lock().unwrap().membres.insert(
            uuid.into(),
            Sim {
                hote: hote.into(),
                groupe: String::new(),
                compte: true,
                comportement: ComportementMonde::Normal,
                hors: vec![],
                arret: Duration::from_secs(40),
                version: "26.8.4".into(),
                commit: "aaaaaaa".into(),
                commit_apres: None,
                deploiements: BTreeMap::new(),
                deploiement_auto: Some(false),
                file: 0,
                sondes: 0,
                redemarrages: 0,
                groupe_apres: Duration::from_secs(10),
                retombe_a: None,
            },
        );
        self
    }
    fn avec<T>(&self, uuid: &str, f: impl FnOnce(&mut Sim) -> T) -> T {
        f(self
            .0
            .lock()
            .unwrap()
            .membres
            .get_mut(uuid)
            .expect("membre simulé"))
    }
    /// Rattache le membre à un groupe ; `compte = false` pour une ressource annexe qui ne fait pas partie de la taille du groupe.
    pub fn groupe(&self, uuid: &str, groupe: &str, compte: bool) -> &Self {
        self.avec(uuid, |m| {
            m.groupe = groupe.into();
            m.compte = compte;
        });
        self
    }
    pub fn comportement(&self, uuid: &str, c: ComportementMonde) -> &Self {
        self.avec(uuid, |m| m.comportement = c);
        self
    }
    pub fn arret(&self, uuid: &str, d: Duration) -> &Self {
        self.avec(uuid, |m| m.arret = d);
        self
    }
    pub fn commit_apres(&self, uuid: &str, c: &str) -> &Self {
        self.avec(uuid, |m| m.commit_apres = Some(c.into()));
        self
    }
    pub fn version(&self, uuid: &str, v: &str) -> &Self {
        self.avec(uuid, |m| m.version = v.into());
        self
    }
    pub fn deploiement_auto(&self, uuid: &str, a: Option<bool>) -> &Self {
        self.avec(uuid, |m| m.deploiement_auto = a);
        self
    }
    pub fn file(&self, uuid: &str, n: usize) -> &Self {
        self.avec(uuid, |m| m.file = n);
        self
    }
    /// Met un membre hors service dès maintenant, sans fin (panne initiale).
    pub fn panne(&self, uuid: &str) -> &Self {
        self.avec(uuid, |m| m.hors.push((Instant::now(), None)));
        self
    }
    /// Le membre est réparé : comportement normal, intervalle ouvert refermé (panne de départ ou échec d'une opération précédente).
    pub fn reparer(&self, uuid: &str) -> &Self {
        self.avec(uuid, |m| {
            m.comportement = ComportementMonde::Normal;
            m.redemarrages = 0;
            let now = Instant::now();
            for h in m.hors.iter_mut().filter(|h| h.1.is_none()) {
                h.1 = Some(now);
            }
        });
        self
    }
    /// Variante rapide : le groupe met `d` à converger après le retour d'un membre.
    pub fn groupe_apres(&self, uuid: &str, d: Duration) -> &Self {
        self.avec(uuid, |m| m.groupe_apres = d);
        self
    }

    fn sain_a(m: &Sim, t: Instant) -> bool {
        !m.hors
            .iter()
            .any(|(d, f)| *d <= t && f.is_none_or(|f| t < f))
    }
    fn revenu_a(m: &Sim, t: Instant) -> Option<Instant> {
        m.hors
            .iter()
            .filter_map(|(_, f)| *f)
            .filter(|f| *f <= t)
            .max()
    }

    pub fn commandes(&self) -> Vec<CommandeMonde> {
        self.0.lock().unwrap().commandes.clone()
    }
    pub fn appels(&self, uuid: &str) -> usize {
        self.0
            .lock()
            .unwrap()
            .commandes
            .iter()
            .filter(|c| c.uuid == uuid)
            .count()
    }
    /// Nombre maximal de membres hors service au même instant, sur toute l'histoire du monde (balayage des intervalles).
    pub fn max_hors_simultanes(&self) -> usize {
        let g = self.0.lock().unwrap();
        let fin = Instant::now() + Duration::from_secs(1);
        let mut ev: Vec<(Instant, i32)> = vec![];
        for m in g.membres.values() {
            for (d, f) in &m.hors {
                ev.push((*d, 1));
                ev.push((f.unwrap_or(fin), -1));
            }
        }
        // À instant égal, un retour (-1) précède une panne (+1) : un membre qui revient quand l'autre tombe ne chevauche pas.
        ev.sort_by_key(|(t, d)| (*t, *d));
        let (mut cur, mut max) = (0i32, 0i32);
        for (_, d) in ev {
            cur += d;
            max = max.max(cur);
        }
        max as usize
    }
    fn par_hote(&self, hote: &str) -> Option<String> {
        self.0
            .lock()
            .unwrap()
            .membres
            .iter()
            .find(|(_, m)| m.hote == hote)
            .map(|(u, _)| u.clone())
    }
}

fn hote_de(url: &str) -> String {
    url.split("://")
        .nth(1)
        .and_then(|r| r.split(['/', ':']).next())
        .unwrap_or_default()
        .to_string()
}

pub struct FakeCoolifyCluster(pub Monde);

impl FakeCoolifyCluster {
    fn lancer(&self, uuid: &str, action: &str) -> Result<(), CoolifyError> {
        let mut g = self.0 .0.lock().unwrap();
        g.seq += 1;
        let now = Instant::now();
        g.commandes.push(CommandeMonde {
            quand: now,
            uuid: uuid.into(),
            action: action.into(),
        });
        let m = g.membres.get_mut(uuid).expect("membre simulé");
        if m.comportement == ComportementMonde::RefusRestart {
            return Err(CoolifyError::Http {
                code: 403,
                op: action.into(),
                method: "POST".into(),
                path: format!("/api/v1/applications/{uuid}/restart"),
                message: "jeton sans droit deploy".into(),
            });
        }
        m.redemarrages += 1;
        // Un redémarrage répare d'abord un conteneur tombé (intervalle ouvert) avant de le remettre hors service le temps du redémarrage.
        for h in m.hors.iter_mut().filter(|h| h.1.is_none()) {
            h.1 = Some(now);
        }
        // Un redémarrage met le membre hors service : il revient après `arret`, sauf comportement contraire.
        match m.comportement {
            ComportementMonde::NeJamaisSain => m.hors.push((now, None)),
            ComportementMonde::SainApresRelance if m.redemarrages < 2 => m.hors.push((now, None)),
            ComportementMonde::SainApresRelance => {
                // La relance referme l'intervalle ouvert du premier appel.
                if let Some(last) = m.hors.last_mut() {
                    if last.1.is_none() {
                        last.1 = Some(now + m.arret);
                    }
                }
            }
            ComportementMonde::RetombeApres => {
                m.hors.push((now, Some(now + m.arret)));
                m.retombe_a = Some(now + m.arret + Duration::from_secs(15));
            }
            _ => m.hors.push((now, Some(now + m.arret))),
        }
        Ok(())
    }
}

#[async_trait]
impl CoolifyCluster for FakeCoolifyCluster {
    async fn redemarrer(&self, l: &Liaison) -> Result<Option<String>, CoolifyError> {
        self.lancer(&l.uuid, "redemarrer")?;
        Ok(None)
    }
    async fn deployer(&self, l: &Liaison) -> Result<String, CoolifyError> {
        self.lancer(&l.uuid, "deployer")?;
        let mut g = self.0 .0.lock().unwrap();
        let n = g.seq;
        let m = g.membres.get_mut(&l.uuid).unwrap();
        let id = format!("dep-{}-{n}", l.uuid);
        let echec = m.comportement == ComportementMonde::DeploiementEchoue;
        let fin = Instant::now() + m.arret;
        m.deploiements.insert(id.clone(), (fin, echec));
        if let Some(c) = m.commit_apres.clone() {
            m.commit = c;
        } else {
            m.commit = "bbbbbbb".into();
        }
        Ok(id)
    }
    async fn statut_deploiement(
        &self,
        l: &Liaison,
        dep: &str,
    ) -> Result<CoolifyDeployment, CoolifyError> {
        let g = self.0 .0.lock().unwrap();
        let m = &g.membres[&l.uuid];
        let (fin, echec) = m
            .deploiements
            .get(dep)
            .copied()
            .ok_or_else(|| CoolifyError::Other("déploiement inconnu".into()))?;
        let status = if Instant::now() < fin {
            "in_progress"
        } else if echec {
            "failed"
        } else {
            "finished"
        };
        Ok(CoolifyDeployment {
            status: status.into(),
            commit: m.commit.clone(),
        })
    }
    async fn statut_ressource(&self, l: &Liaison) -> Result<StatutRessource, CoolifyError> {
        let mut g = self.0 .0.lock().unwrap();
        let m = g.membres.get_mut(&l.uuid).expect("membre simulé");
        let now = Instant::now();
        if let Some(t) = m.retombe_a {
            if now >= t {
                m.retombe_a = None;
                m.hors.push((now, None));
            }
        }
        let sain = Monde::sain_a(m, now);
        Ok(StatutRessource {
            statut: if sain {
                "running:healthy"
            } else {
                "restarting:unhealthy"
            }
            .into(),
            commit: Some(m.commit.clone()),
            deploiement_auto: m.deploiement_auto,
            deploiement_auto_cause: m
                .deploiement_auto
                .is_none()
                .then(|| "champ is_auto_deploy_enabled absent de la réponse".to_string()),
        })
    }
    async fn deploiements_en_cours(&self, l: &Liaison) -> Result<usize, CoolifyError> {
        Ok(self.0 .0.lock().unwrap().membres[&l.uuid].file)
    }
}

pub struct FakeControles(pub Monde);

#[async_trait]
impl Controles for FakeControles {
    async fn evaluer(&self, c: &Controle, taille_groupe: usize) -> EtatControle {
        let now = Instant::now();
        let w = &self.0;
        match c {
            Controle::Http { url, .. } => {
                let Some(u) = w.par_hote(&hote_de(url)) else {
                    return EtatControle::Inconnu("hôte inconnu".into());
                };
                let mut g = w.0.lock().unwrap();
                let m = g.membres.get_mut(&u).unwrap();
                m.sondes += 1;
                match m.comportement {
                    ComportementMonde::SondeInjoignable => {
                        return EtatControle::Inconnu(
                            "connexion impossible depuis le deployer".into(),
                        )
                    }
                    ComportementMonde::Oscille if m.redemarrages > 0 && m.sondes % 2 == 0 => {
                        return EtatControle::Ko("réponse 503".into())
                    }
                    _ => {}
                }
                if Monde::sain_a(m, now) {
                    EtatControle::Ok
                } else {
                    EtatControle::Ko("connexion refusée".into())
                }
            }
            Controle::Metrique { url, .. } => {
                let Some(u) = w.par_hote(&hote_de(url)) else {
                    return EtatControle::Inconnu("hôte inconnu".into());
                };
                let g = w.0.lock().unwrap();
                let m = &g.membres[&u];
                if m.comportement == ComportementMonde::GroupeNeConverge && m.redemarrages > 0 {
                    return EtatControle::Ko(format!("taille 1 au lieu de {taille_groupe}"));
                }
                // Le groupe voit tous les membres une fois chacun revenu depuis `groupe_apres`.
                let vus = g
                    .membres
                    .values()
                    .filter(|x| x.compte && x.groupe == m.groupe)
                    .filter(|x| {
                        Monde::sain_a(x, now)
                            && Monde::revenu_a(x, now).is_none_or(|r| now >= r + x.groupe_apres)
                    })
                    .count();
                if vus >= taille_groupe {
                    EtatControle::Ok
                } else {
                    EtatControle::Ko(format!("taille {vus} : au moins {taille_groupe} attendu"))
                }
            }
            Controle::CoolifySante { .. } => EtatControle::Ok,
        }
    }
    async fn version_en_marche(&self, hote: &str, _source: &str) -> Option<String> {
        let u = self.0.par_hote(hote)?;
        let g = self.0 .0.lock().unwrap();
        Some(g.membres[&u].version.clone())
    }
}

/// Dépôt en mémoire : définitions fournies, liaisons `stack → u-<stack>` (sauf celles retirées).
pub struct FakeDepotClusters {
    pub lus: Mutex<ClustersLus>,
    pub sans_liaison: Mutex<Vec<String>>,
    pub version_cible: Mutex<Option<String>>,
    pub revision: Mutex<Option<String>>,
}

impl FakeDepotClusters {
    pub fn new(defs: Vec<Cluster>) -> Self {
        Self {
            lus: Mutex::new(ClustersLus {
                clusters: defs.into_iter().map(|c| (c.cluster.clone(), c)).collect(),
                problemes: vec![],
            }),
            sans_liaison: Mutex::new(vec![]),
            version_cible: Mutex::new(Some("26.8.5".into())),
            revision: Mutex::new(Some("bbbbbbb".into())),
        }
    }
}

#[async_trait]
impl DepotClusters for FakeDepotClusters {
    async fn lire(&self) -> ClustersLus {
        self.lus.lock().unwrap().clone()
    }
    async fn liaisons(&self, c: &Cluster) -> BTreeMap<String, Liaison> {
        let sans = self.sans_liaison.lock().unwrap().clone();
        c.membres
            .values()
            .flat_map(|m| m.ressources.iter())
            .filter(|r| !sans.contains(&r.stack))
            .map(|r| {
                (
                    r.stack.clone(),
                    Liaison {
                        equipe: "infra".into(),
                        uuid: format!("u-{}", r.stack),
                        kind: "application".into(),
                    },
                )
            })
            .collect()
    }
    async fn version_cible(&self, _c: &Cluster) -> Option<String> {
        self.version_cible.lock().unwrap().clone()
    }
    async fn revision(&self) -> Option<String> {
        self.revision.lock().unwrap().clone()
    }
}
