//! Pipelines `cluster-lecture` (état, lecture seule, ouverte au rôle lecteur) et `cluster-redemarrage` (écriture, administrateur).
//! Toutes deux **interface seulement** : le routeur exposé à GitHub ne les connaît pas.

use super::service::{ClusterService, Demande};
use crate::pipelines::{parallel_key, validate_inputs, Pipeline, RunContext, StepOutcome};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::cluster::{
    cle_exclusion, conflits_du_cluster, mot_de_confirmation, nom_valide, EtatGlobal, Mode,
    PIPELINE_CLUSTER_LECTURE, PIPELINE_CLUSTER_REDEMARRAGE,
};
use deployer_domain::{Finding, InputSpec, PipelineSpec, Report, Severity};
use serde_json::{json, Value};
use std::sync::Arc;

pub struct ClusterReadPipeline {
    pub service: Arc<ClusterService>,
}

#[async_trait]
impl Pipeline for ClusterReadPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_CLUSTER_LECTURE.into(),
            title: "État d'un cluster".into(),
            description: "Lit l'état d'un cluster (ressources Coolify, contrôles de chaque membre, convergence du groupe). Lecture seule, depuis l'interface uniquement.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![InputSpec::new("cluster", "string", true, "Nom de la définition du cluster.")],
        }
    }
    fn open_to_viewers(&self) -> bool {
        true
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        parallel_key(PIPELINE_CLUSTER_LECTURE)
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = validate_inputs(&self.spec().inputs, params)?;
        let n = v.get("cluster").and_then(Value::as_str).unwrap_or("");
        if !nom_valide(n) {
            return Err(vec!["cluster : nom non admis".into()]);
        }
        Ok(v)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let nom = ctx
            .params()
            .get("cluster")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let vue = ctx
            .step_with("Lecture du cluster", async {
                let v = self.service.lire(&nom).await?;
                let n_ko = v.membres.iter().filter(|m| !m.sain).count();
                let o = StepOutcome::ok(format!(
                    "{} membre(s), {n_ko} non sain(s), état {:?}",
                    v.membres.len(),
                    v.etat
                ));
                Ok((v, o))
            })
            .await?;
        let steps = ctx.steps.lock().unwrap().clone();
        let mut findings: Vec<Finding> = vec![];
        for m in &vue.membres {
            for c in m.etat.causes() {
                findings.push(Finding::new(
                    if m.injoignable {
                        "cluster-sonde-injoignable"
                    } else {
                        "cluster-membre-malade"
                    },
                    Severity::Warning,
                    format!("{}/{}", nom, m.id),
                    c,
                ));
            }
        }
        if let Some(a) = &vue.alerte {
            findings.push(Finding::new(
                "cluster-etat-intermediaire",
                Severity::Warning,
                nom.clone(),
                a.clone(),
            ));
        }
        Ok(Report {
            summary: format!(
                "cluster {nom} : {}",
                match vue.etat {
                    EtatGlobal::Complet => "complet",
                    EtatGlobal::Degrade => "dégradé",
                    EtatGlobal::EnOperation => "en opération",
                    EtatGlobal::Inconnu => "illisible",
                }
            ),
            steps,
            findings,
            result: json!({"cluster": nom, "etat": vue.etat, "complet": vue.complet}),
        })
    }
}

pub struct ClusterRestartPipeline {
    pub service: Arc<ClusterService>,
}

impl ClusterRestartPipeline {
    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new(
                "cluster",
                "string",
                true,
                "Nom de la définition du cluster.",
            ),
            InputSpec::new(
                "mode",
                "string",
                false,
                "redemarrer (défaut) ou redeployer.",
            ),
            InputSpec::new(
                "membres",
                "array",
                false,
                "Restreint à certains membres (réparation) ; tous par défaut.",
            ),
            InputSpec::new(
                "avec_optionnelles",
                "boolean",
                false,
                "Inclut les ressources optionnelles (peut couper une fonction du cluster).",
            ),
            InputSpec::new(
                "reprise_de",
                "string",
                false,
                "Tâche interrompue ou en échec dont on saute les membres terminés.",
            ),
            InputSpec::new(
                "confirmation",
                "string",
                false,
                "Mot à retaper (redemarrer ou redeployer) ; requis sauf aperçu.",
            ),
            InputSpec::new(
                "confirmation_forte",
                "boolean",
                false,
                "Exigée au-delà du seuil journalier ou si une ressource à impact est incluse.",
            ),
            InputSpec::new(
                "apercu",
                "boolean",
                false,
                "Calcule le plan et les contrôles préalables sans rien écrire dans Coolify.",
            ),
        ]
    }
}

#[async_trait]
impl Pipeline for ClusterRestartPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_CLUSTER_REDEMARRAGE.into(),
            title: "Redémarrage d'un cluster".into(),
            description: "Redémarre ou redéploie les membres d'un cluster un par un, en attendant que chacun soit sain et que le groupe ait convergé ; s'arrête au premier échec. Administrateur, ré-authentification récente, depuis l'interface uniquement.".into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }
    /// Une écriture à la fois par cluster ; deux clusters différents peuvent tourner ensemble.
    fn concurrency_key(&self, p: &Value) -> String {
        match p.get("apercu").and_then(Value::as_bool) {
            Some(true) => parallel_key(PIPELINE_CLUSTER_REDEMARRAGE),
            _ => cle_exclusion(p.get("cluster").and_then(Value::as_str).unwrap_or("?")),
        }
    }
    fn conflicts_with(&self, p: &Value) -> Vec<String> {
        // Un aperçu n'écrit rien : aucun conflit.
        if p.get("apercu").and_then(Value::as_bool) == Some(true) {
            return vec![];
        }
        let nom = p.get("cluster").and_then(Value::as_str).unwrap_or_default();
        match self.service.definition(nom) {
            Some(def) => {
                let impact = p.get("avec_optionnelles").and_then(Value::as_bool) == Some(true)
                    && def
                        .membres
                        .values()
                        .flat_map(|m| &m.ressources)
                        .any(|r| r.optionnelle && r.impact.is_some());
                conflits_du_cluster(&def, impact)
            }
            // Définition inconnue (la validation la refuse avant) : conflits les plus larges.
            None => vec!["traefik-*".into(), "sauvegardes-sync".into()],
        }
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = validate_inputs_cluster(params)?;
        let d = Demande::depuis(&v).map_err(|e| vec![e])?;
        let mut pb = vec![];
        if !nom_valide(&d.cluster) {
            pb.push("cluster : nom non admis".into());
        }
        match self.service.definition(&d.cluster) {
            None => pb.push(format!(
                "cluster : {} inconnu (aucune définition valide)",
                d.cluster
            )),
            Some(def) => {
                if !def.modes.contains(&d.mode) {
                    pb.push(format!(
                        "mode : {} non autorisé pour ce cluster",
                        d.mode.nom()
                    ));
                }
                for m in &d.membres {
                    if !def.membres.contains_key(m) {
                        pb.push(format!("membres : {m} inconnu"));
                    }
                }
                if d.avec_optionnelles
                    && !def
                        .membres
                        .values()
                        .any(|m| m.ressources.iter().any(|r| r.optionnelle))
                {
                    pb.push(
                        "avec_optionnelles : ce cluster n'a aucune ressource optionnelle".into(),
                    );
                }
            }
        }
        if let Some(r) = &d.reprise_de {
            if r.is_empty()
                || r.len() > 64
                || r.chars().any(|c| !(c.is_ascii_alphanumeric() || c == '-'))
            {
                pb.push("reprise_de : identifiant de tâche non admis".into());
            }
        }
        let conf = v.get("confirmation").and_then(Value::as_str).unwrap_or("");
        if !d.apercu && conf != mot_de_confirmation(d.mode) {
            pb.push(format!(
                "confirmation : retapez « {} »",
                mot_de_confirmation(d.mode)
            ));
        }
        if pb.is_empty() {
            Ok(v)
        } else {
            Err(pb)
        }
    }
    fn stored_params(&self, p: &Value) -> Value {
        // La confirmation tapée n'est pas gardée : seul le résultat compte.
        let mut v = p.clone();
        if let Some(o) = v.as_object_mut() {
            o.remove("confirmation");
        }
        v
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let r = self.service.executer(ctx).await?;
        // Surveillance (lecture seule) d'une opération réussie ; un aperçu n'écrit rien et n'en déclenche pas.
        if let Ok(d) = Demande::depuis(ctx.params()) {
            if !d.apercu
                && r.steps
                    .iter()
                    .all(|s| s.status != deployer_domain::StepStatus::Failed)
            {
                self.service.surveiller(&d.cluster, &ctx.run_id());
            }
        }
        Ok(r)
    }
}

fn validate_inputs_cluster(p: &Value) -> Result<Value, Vec<String>> {
    // `membres` est un tableau : le contrôle générique ne connaît que les scalaires, on le valide à part.
    let mut copie = p.clone();
    let mut membres: Option<Value> = None;
    if let Some(o) = copie.as_object_mut() {
        if let Some(m) = o.remove("membres") {
            if !m.is_null() {
                membres = Some(m);
            }
        }
    }
    let mut spec = ClusterRestartPipeline::inputs();
    spec.retain(|i| i.name != "membres");
    let mut v = validate_inputs(&spec, &copie)?;
    if let Some(m) = membres {
        let ok = m
            .as_array()
            .is_some_and(|a| a.len() <= 20 && a.iter().all(|x| x.as_str().is_some_and(nom_valide)));
        if !ok {
            return Err(vec!["membres : liste de noms de membres attendue".into()]);
        }
        if v.is_null() {
            v = json!({});
        }
        v["membres"] = m;
    }
    let _ = Mode::Redemarrer;
    Ok(v)
}
