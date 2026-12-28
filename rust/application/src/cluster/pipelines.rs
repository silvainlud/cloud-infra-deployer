//! Pipelines `cluster-lecture` (état, lecture seule, ouverte au rôle lecteur) et `cluster-redemarrage` (écriture, administrateur).
//! Toutes deux **interface seulement** : le routeur exposé à GitHub ne les connaît pas.

use super::service::{ClusterService, Demande};
use crate::pipelines::{
    parallel_key, validate_inputs, Audience, Pipeline, RunContext, StepOutcome,
};
use crate::runs::TaskError;
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::cluster::{
    cle_exclusion, conflits_du_cluster, mot_de_confirmation, nom_valide, EtatGlobal, ModeEcriture,
    PIPELINE_CLUSTER_LECTURE, PIPELINE_CLUSTER_REDEMARRAGE, PIPELINE_CLUSTER_REDEMARRAGE_GITHUB,
};
use deployer_domain::deploy::Claims;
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
                "membres",
                "array",
                false,
                "Restreint à certains membres (réparation) ; tous par défaut.",
            ),
            InputSpec::new(
                "groupes_optionnels",
                "array",
                false,
                "Groupes de ressources optionnels à inclure (clés de `groupes_optionnels` de la définition) ; aucun par défaut.",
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
                "Mot à retaper (redemarrer) ; requis sauf aperçu.",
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
                let groupes = Demande::depuis(p)
                    .map(|d| d.groupes_optionnels)
                    .unwrap_or_default();
                conflits_du_cluster(&def, def.groupes_a_impact(&groupes))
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
                for m in &d.membres {
                    if !def.membres.contains_key(m) {
                        pb.push(format!("membres : {m} inconnu"));
                    }
                }
                for g in &d.groupes_optionnels {
                    if !def.groupes_optionnels.contains_key(g) {
                        pb.push(format!("groupes_optionnels : groupe {g} inconnu"));
                    }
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
        if !d.apercu && conf != mot_de_confirmation() {
            pb.push(format!(
                "confirmation : retapez « {} »",
                mot_de_confirmation()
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
        let r = match &ctx.cluster_snapshot {
            Some(snapshot) => self.service.executer_avec_snapshot(ctx, snapshot).await?,
            None => self.service.executer(ctx).await?,
        };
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

/// Entrées de type liste de noms, validées à part (le contrôle générique ne connaît que les scalaires).
const LISTES: [(&str, &str); 2] = [
    ("membres", "liste de noms de membres attendue"),
    (
        "groupes_optionnels",
        "liste de noms de groupes optionnels attendue",
    ),
];

fn validate_inputs_cluster(p: &Value) -> Result<Value, Vec<String>> {
    let mut copie = p.clone();
    let mut listes: Vec<(&str, &str, Value)> = vec![];
    if let Some(o) = copie.as_object_mut() {
        for (nom, msg) in LISTES {
            if let Some(m) = o.remove(nom) {
                if !m.is_null() {
                    listes.push((nom, msg, m));
                }
            }
        }
        // Compatibilité : l'ancien champ `mode` (redemarrer ou redeployer) est ignoré, il n'y a plus qu'une action.
        if matches!(
            o.get("mode").and_then(Value::as_str),
            Some("redemarrer" | "redeployer")
        ) {
            o.remove("mode");
        }
    }
    let mut spec = ClusterRestartPipeline::inputs();
    spec.retain(|i| !LISTES.iter().any(|(n, _)| *n == i.name));
    let mut v = validate_inputs(&spec, &copie)?;
    for (nom, msg, m) in listes {
        let ok = m
            .as_array()
            .is_some_and(|a| a.len() <= 20 && a.iter().all(|x| x.as_str().is_some_and(nom_valide)));
        if !ok {
            return Err(vec![format!("{nom} : {msg}")]);
        }
        if v.is_null() {
            v = json!({});
        }
        v[nom] = m;
    }
    Ok(v)
}

/// Redémarrage d'un cluster complet lancé par l'Action GitHub `actions/cluster`. Même opération que `cluster-redemarrage` (même service, même
/// ordre, mêmes contrôles), mais d'audience GitHub : le jeton OIDC doit correspondre à la liste blanche `github` de la définition du cluster.
/// L'appelant choisit les groupes optionnels. Pas de réparation d'un membre ni de reprise (interface seulement) ; mode d'écriture `ecriture`
/// et `confirmation_forte: true` toujours exigés (hors aperçu) : un workflow ne peut pas lancer l'opération par mégarde.
pub struct ClusterGithubPipeline {
    pub service: Arc<ClusterService>,
    pub interne: ClusterRestartPipeline,
}

impl ClusterGithubPipeline {
    pub fn new(service: Arc<ClusterService>) -> Self {
        Self {
            interne: ClusterRestartPipeline {
                service: service.clone(),
            },
            service,
        }
    }
    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new("cluster", "string", true, "Nom de la définition du cluster."),
            InputSpec::new(
                "groupes_optionnels",
                "array",
                false,
                "Groupes optionnels à inclure (clés de la définition) ; aucun par défaut, à l'appelant de décider.",
            ),
            InputSpec::new(
                "confirmation_forte",
                "boolean",
                false,
                "Doit valoir true : le redémarrage d'un cluster complet est volontaire (sauf aperçu).",
            ),
            InputSpec::new("apercu", "boolean", false, "Plan et contrôles préalables, sans rien écrire."),
        ]
    }
}

#[async_trait]
impl Pipeline for ClusterGithubPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_CLUSTER_REDEMARRAGE_GITHUB.into(),
            title: "Redémarrage d'un cluster (workflow GitHub)".into(),
            description: "Redémarre un cluster complet, membre par membre, depuis un workflow GitHub autorisé par la définition du cluster (bloc `github`). Les groupes optionnels sont choisis par l'appelant.".into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }
    fn audience(&self) -> Audience {
        Audience::Github
    }
    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let cl = claims.ok_or_else(|| TaskError::Forbidden("jeton GitHub requis".into()))?;
        let mut ok = validate_inputs_liste(params)?;
        let nom = ok["cluster"].as_str().unwrap_or("").to_string();
        let Some(def) = self.service.definition(&nom).filter(|_| nom_valide(&nom)) else {
            return Err(TaskError::Invalid(vec![format!(
                "cluster : {nom} inconnu (aucune définition valide)"
            )]));
        };
        // Liste blanche de la définition : la raison reste dans les journaux, l'appelant ne reçoit que « non autorisé ».
        if let Some(Err(raison)) = def
            .github
            .as_ref()
            .map(|g| g.autoriser(cl))
            .or(Some(Err("aucun accès GitHub déclaré".to_string())))
        {
            tracing::warn!(cluster = %nom, depot = %cl.repository, raison = %raison, "cluster : lancement GitHub refusé");
            return Err(TaskError::Forbidden("non autorisé".into()));
        }
        let groupes: Vec<String> = ok["groupes_optionnels"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|x| x.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let mut pb = vec![];
        for g in &groupes {
            if !def.groupes_optionnels.contains_key(g) {
                pb.push(format!("groupes_optionnels : groupe {g} inconnu"));
            }
        }
        if !pb.is_empty() {
            return Err(TaskError::Invalid(pb));
        }
        let apercu = ok.get("apercu").and_then(Value::as_bool) == Some(true);
        if !apercu {
            match self.service.config().mode_de(&nom) {
                ModeEcriture::Ecriture => {}
                m => {
                    return Err(TaskError::Forbidden(format!(
                        "mode {m:?} : le redémarrage est refusé (DEPLOYER_CLUSTER_MODE=ecriture requis)"
                    )))
                }
            }
            if ok.get("confirmation_forte").and_then(Value::as_bool) != Some(true) {
                return Err(TaskError::Invalid(vec![
                    "confirmation_forte : true requis pour redémarrer un cluster complet".into(),
                ]));
            }
        }
        // Entrées normalisées de l'opération (la confirmation par mot est celle de l'appelant autorisé, jamais d'un tiers).
        ok["confirmation"] = json!(mot_de_confirmation());
        Ok(ok)
    }
    fn concurrency_key(&self, p: &Value) -> String {
        self.interne.concurrency_key(p)
    }
    fn conflicts_with(&self, p: &Value) -> Vec<String> {
        self.interne.conflicts_with(p)
    }
    fn stored_params(&self, p: &Value) -> Value {
        self.interne.stored_params(p)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        self.interne.execute(ctx).await
    }
}

fn validate_inputs_liste(p: &Value) -> Result<Value, TaskError> {
    let mut copie = p.clone();
    let liste = copie
        .as_object_mut()
        .and_then(|o| o.remove("groupes_optionnels"))
        .filter(|v| !v.is_null());
    let mut spec = ClusterGithubPipeline::inputs();
    spec.retain(|i| i.name != "groupes_optionnels");
    let mut v = validate_inputs(&spec, &copie).map_err(TaskError::Invalid)?;
    if let Some(m) = liste {
        let ok = m
            .as_array()
            .is_some_and(|a| a.len() <= 20 && a.iter().all(|x| x.as_str().is_some_and(nom_valide)));
        if !ok {
            return Err(TaskError::Invalid(vec![
                "groupes_optionnels : liste de noms de groupes optionnels attendue".into(),
            ]));
        }
        v["groupes_optionnels"] = m;
    }
    Ok(v)
}
