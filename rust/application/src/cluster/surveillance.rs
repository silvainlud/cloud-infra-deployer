//! Surveillance après un redémarrage ou un redéploiement réussi (spec `docs/rust/CLUSTERS-REDEMARRAGE.md` §9 bis) : relecture seule de
//! l'état du cluster à intervalle fixe pendant une durée bornée. Aucune écriture, aucun redémarrage automatique ; l'état est gardé en
//! mémoire (perdu au redémarrage du service). Toute attente passe par `tokio::time` (testable avec `start_paused`).

use super::service::ClusterService;
use deployer_domain::cluster::EtatGlobal;
use deployer_domain::keycloak::{NouvelleEntree, DOMAINE_CLUSTER};
use serde::Serialize;
use std::sync::Arc;
use std::time::Duration;
use tokio::time::Instant;

/// Nombre maximal de vérifications gardées par cluster.
const HISTORIQUE_MAX: usize = 200;

#[derive(Debug, Clone, Serialize)]
pub struct Verification {
    pub at: chrono::DateTime<chrono::Utc>,
    pub ok: bool,
    pub etat: EtatGlobal,
    pub resume: String,
    /// Causes lisibles (membre : contrôle : cause), vides si tout va bien.
    pub causes: Vec<String>,
    /// Relecture sautée : une opération d'écriture est en cours sur ce cluster.
    pub ignoree: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct VueSurveillance {
    pub active: bool,
    /// Tâche de redémarrage qui a déclenché la surveillance.
    pub run_id: String,
    pub debut: chrono::DateTime<chrono::Utc>,
    pub intervalle_min: u64,
    pub duree_min: u64,
    pub prochaine: Option<chrono::DateTime<chrono::Utc>>,
    /// La dernière vérification (non ignorée) a échoué.
    pub alerte: bool,
    /// Pourquoi la surveillance s'est arrêtée (durée écoulée, nouvelle opération, définition retirée).
    pub arret: Option<String>,
    /// Plus récente en premier.
    pub historique: Vec<Verification>,
}

impl ClusterService {
    /// État de surveillance d'un cluster (`None` : aucune depuis le démarrage du service).
    pub fn surveillance(&self, cluster: &str) -> Option<VueSurveillance> {
        self.surveillances
            .lock()
            .unwrap()
            .get(cluster)
            .map(|(_, v)| v.clone())
    }

    /// Arrête la surveillance en cours (une opération d'écriture démarre : le répartiteur la sert seule).
    pub(super) fn arreter_surveillance(&self, cluster: &str, raison: &str) {
        if let Some((generation, v)) = self.surveillances.lock().unwrap().get_mut(cluster) {
            if v.active {
                *generation += 1;
                v.active = false;
                v.prochaine = None;
                v.arret = Some(raison.into());
            }
        }
    }

    /// Lance la surveillance d'un cluster après une opération réussie (sans effet si `surveillance.duree_min` vaut 0). Remplace une
    /// surveillance déjà en cours. Première relecture tout de suite, puis une par intervalle jusqu'à la fin de la durée.
    pub fn surveiller(self: &Arc<Self>, cluster: &str, run_id: &str) {
        let Some(def) = self.definition(cluster) else {
            return;
        };
        let s = def.surveillance;
        if s.duree_min == 0 {
            return;
        }
        let generation = {
            let mut g = self.surveillances.lock().unwrap();
            let generation = g.get(cluster).map_or(1, |(n, _)| n + 1);
            g.insert(
                cluster.to_string(),
                (
                    generation,
                    VueSurveillance {
                        active: true,
                        run_id: run_id.into(),
                        debut: self.clock.now(),
                        intervalle_min: s.intervalle_min,
                        duree_min: s.duree_min,
                        prochaine: Some(self.clock.now()),
                        alerte: false,
                        arret: None,
                        historique: vec![],
                    },
                ),
            );
            generation
        };
        self.noter_surveillance(
            cluster,
            run_id,
            format!(
                "surveillance : relecture toutes les {} min pendant {} min",
                s.intervalle_min, s.duree_min
            ),
            "ok",
        );
        let me = self.clone();
        let nom = cluster.to_string();
        let run = run_id.to_string();
        tokio::spawn(async move {
            let pas = Duration::from_secs(s.intervalle_min * 60);
            let fin = Instant::now() + Duration::from_secs(s.duree_min * 60);
            loop {
                if !me.courante(&nom, generation) {
                    return;
                }
                me.verifier(&nom, &run, generation).await;
                if Instant::now() + pas > fin {
                    break;
                }
                me.programmer(&nom, generation, pas);
                tokio::time::sleep(pas).await;
            }
            me.terminer(&nom, &run, generation);
        });
    }

    fn courante(&self, cluster: &str, generation: u64) -> bool {
        self.surveillances
            .lock()
            .unwrap()
            .get(cluster)
            .is_some_and(|(n, v)| *n == generation && v.active)
    }

    fn programmer(&self, cluster: &str, generation: u64, pas: Duration) {
        if let Some((n, v)) = self.surveillances.lock().unwrap().get_mut(cluster) {
            if *n == generation {
                v.prochaine =
                    Some(self.clock.now() + chrono::Duration::seconds(pas.as_secs() as i64));
            }
        }
    }

    fn terminer(&self, cluster: &str, run_id: &str, generation: u64) {
        let fini = {
            let mut g = self.surveillances.lock().unwrap();
            match g.get_mut(cluster) {
                Some((n, v)) if *n == generation && v.active => {
                    v.active = false;
                    v.prochaine = None;
                    v.arret = Some("durée de surveillance écoulée".into());
                    Some(v.alerte)
                }
                _ => None,
            }
        };
        if let Some(alerte) = fini {
            self.noter_surveillance(
                cluster,
                run_id,
                "surveillance terminée".into(),
                if alerte { "alerte" } else { "ok" },
            );
        }
    }

    /// Une relecture (lecture seule) ; sautée si une opération d'écriture est en cours.
    async fn verifier(&self, cluster: &str, run_id: &str, generation: u64) {
        let v = if self.en_operation(cluster).is_some() {
            Verification {
                at: self.clock.now(),
                ok: true,
                etat: EtatGlobal::EnOperation,
                resume: "relecture sautée : opération en cours".into(),
                causes: vec![],
                ignoree: true,
            }
        } else {
            match self.lire(cluster).await {
                Ok(l) => {
                    let ok = l.etat == EtatGlobal::Complet;
                    let causes: Vec<String> = l
                        .membres
                        .iter()
                        .flat_map(|m| {
                            m.etat
                                .causes()
                                .into_iter()
                                .map(|c| format!("{} : {c}", m.id))
                                .collect::<Vec<_>>()
                        })
                        .collect();
                    Verification {
                        at: self.clock.now(),
                        ok,
                        etat: l.etat,
                        resume: if ok {
                            "cluster complet".into()
                        } else {
                            format!("{} contrôle(s) en échec", causes.len())
                        },
                        causes,
                        ignoree: false,
                    }
                }
                Err(e) => Verification {
                    at: self.clock.now(),
                    ok: false,
                    etat: EtatGlobal::Inconnu,
                    resume: format!("lecture impossible : {e}"),
                    causes: vec![],
                    ignoree: false,
                },
            }
        };
        let nouvelle_alerte = {
            let mut g = self.surveillances.lock().unwrap();
            let Some((n, vue)) = g.get_mut(cluster) else {
                return;
            };
            if *n != generation || !vue.active {
                return;
            }
            let avant = vue.alerte;
            if !v.ignoree {
                vue.alerte = !v.ok;
            }
            vue.historique.insert(0, v.clone());
            vue.historique.truncate(HISTORIQUE_MAX);
            vue.alerte && !avant
        };
        if nouvelle_alerte {
            self.noter_surveillance(
                cluster,
                run_id,
                format!("surveillance : {}", v.resume),
                "alerte",
            );
        }
    }

    fn noter_surveillance(&self, cluster: &str, run_id: &str, diff: String, resultat: &str) {
        let _ = self.audit.ajouter(&NouvelleEntree {
            at: self.clock.now(),
            acteur: "surveillance".into(),
            role: "système".into(),
            action: "cluster.surveillance".into(),
            realm: cluster.into(),
            client_id: String::new(),
            diff_redige: diff,
            resultat: resultat.into(),
            plan: run_id.into(),
            domaine: DOMAINE_CLUSTER.into(),
            ip: None,
            run_id: Some(run_id.into()),
        });
    }
}
