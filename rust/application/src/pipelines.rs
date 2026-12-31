use crate::ports::{Clock, CoolifyReader, InfraRepo};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::{
    check_consistency, ConsistencyInput, Level, PipelineSpec, Report, Run, Severity, StepElement,
    StepReport, StepStatus,
};
use std::collections::BTreeSet;
use std::future::Future;
use std::sync::{Arc, Mutex};

/// Contexte d'exécution : trace dans le run partagé (visible en direct) et enregistre les étapes.
#[derive(Clone)]
pub struct RunContext {
    pub(crate) run: Arc<Mutex<Run>>,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) steps: Arc<Mutex<Vec<StepReport>>>,
    pub(crate) params: serde_json::Value,
    /// Instantané fiable transmis par l'admission serveur, jamais issu des paramètres HTTP.
    pub(crate) cluster_snapshot: Option<crate::cluster::SnapshotRedemarrage>,
    /// Revendications du jeton GitHub quand la tâche vient d'un workflow ; `None` pour l'interface et le minuteur.
    pub(crate) claims: Option<deployer_domain::deploy::Claims>,
    /// Base des exécutions : l'instantané d'un point de reprise y est écrit tout de suite.
    pub(crate) store: Arc<dyn crate::ports::RunStore>,
    /// Pilotage des autres tâches (débloquer une ressource : interrompre la tâche qui la détient).
    pub(crate) control: Arc<dyn RunControl>,
}

/// Ce qu'une tâche peut demander au répartiteur à propos d'une autre tâche.
#[async_trait]
pub trait RunControl: Send + Sync {
    /// Interrompt la tâche `id` (arrêt de son exécution, état « interrompue », cause tracée). Renvoie `false` si elle n'est plus en cours.
    async fn interrupt_run(&self, id: &str, cause: &str) -> bool;
}

impl RunContext {
    /// Interrompt une autre tâche (voir [`RunControl`]).
    pub async fn interrupt_run(&self, id: &str, cause: &str) -> bool {
        self.control.interrupt_run(id, cause).await
    }
}

impl RunContext {
    /// Enregistre le point de reprise de la tâche avec un instantané complet (traces et étapes déjà écrites) : si le service s'arrête
    /// ensuite, la tâche est reprise au démarrage suivant au lieu d'être déclarée interrompue.
    pub async fn checkpoint(&self, point: deployer_domain::Resume) -> Result<(), AppError> {
        let snapshot = {
            let mut r = self.run.lock().unwrap();
            r.log(
                self.clock.now(),
                Level::Info,
                "Point de reprise",
                format!(
                    "{} : le service va s'arrêter pour être remplacé ; la tâche sera reprise à son redémarrage (version attendue « {} »)",
                    point.step, point.expected_version
                ),
            );
            r.resume = Some(point);
            self.snapshot(&r)
        };
        self.store.save(&snapshot).await
    }

    /// Copie à enregistrer d'une exécution en cours : le rapport porte les étapes déjà terminées.
    pub(crate) fn snapshot(&self, run: &Run) -> Run {
        let mut snap = run.clone();
        snap.report = Some(deployer_domain::Report {
            summary: "en cours".into(),
            steps: self.steps.lock().unwrap().clone(),
            findings: vec![],
            result: serde_json::Value::Null,
        });
        snap
    }

    /// Revendications du workflow GitHub appelant (`None` si la tâche vient de l'interface).
    pub fn claims(&self) -> Option<&deployer_domain::deploy::Claims> {
        self.claims.as_ref()
    }
    /// Paramètres du lancement (`null` si aucun) : la pipeline les relit, ils ne contiennent jamais de secret.
    pub fn params(&self) -> &serde_json::Value {
        &self.params
    }
    /// Qui a lancé le run (identité de la session, ou `schedule`).
    pub fn actor(&self) -> String {
        self.run.lock().unwrap().trigger.actor.clone()
    }
    pub fn run_id(&self) -> String {
        self.run.lock().unwrap().id.clone()
    }
    pub fn log(&self, level: Level, step: &str, message: impl Into<String>) {
        self.run
            .lock()
            .unwrap()
            .log(self.clock.now(), level, step, message);
    }
    /// Étape qu'une coupure a laissée ouverte (la tâche s'est arrêtée avant de la refermer) : la reprise la consigne comme terminée.
    pub fn ensure_step(&self, name: &str, detail: &str) {
        if self.steps.lock().unwrap().iter().any(|s| s.name == name) {
            return;
        }
        self.steps.lock().unwrap().push(StepReport {
            name: name.into(),
            status: StepStatus::Ok,
            duration_ms: 0,
            detail: detail.into(),
            started_at: None,
            items: 0,
            elements: vec![],
        });
        self.info(name, format!("terminé : {detail}"));
    }

    /// Une trace identique (étape et message) est déjà dans le run : évite de répéter, à la reprise, ce qui a été tracé avant la coupure.
    pub fn has_trace(&self, step: &str, message: &str) -> bool {
        self.run
            .lock()
            .unwrap()
            .events
            .iter()
            .any(|e| e.step == step && e.message == message)
    }
    pub fn info(&self, step: &str, message: impl Into<String>) {
        self.log(Level::Info, step, message)
    }
    pub fn warn(&self, step: &str, message: impl Into<String>) {
        self.log(Level::Warn, step, message)
    }

    /// Exécute une étape chronométrée ; son échec est tracé et rapporté puis propagé.
    pub async fn step<T, Fut>(&self, name: &str, fut: Fut) -> Result<T, AppError>
    where
        Fut: Future<Output = Result<(T, String), AppError>>,
    {
        let timer = self.begin_step(name);
        let res = fut.await;
        let outcome = match &res {
            Ok((_, d)) => StepOutcome::ok(d.clone()),
            Err(e) => StepOutcome::failed(e.to_string()),
        };
        self.end_step(timer, outcome);
        res.map(|(v, _)| v)
    }

    /// Comme [`Self::step`], avec les éléments traités (type, clé, action, résultat, cause) : ils sont tracés un par un et rapportés.
    /// Le statut de l'étape vient du résultat ; un élément en échec la fait passer en avertissement.
    pub async fn step_with<T, Fut>(&self, name: &str, fut: Fut) -> Result<T, AppError>
    where
        Fut: Future<Output = Result<(T, StepOutcome), AppError>>,
    {
        let timer = self.begin_step(name);
        let res = fut.await;
        let (outcome, value) = match res {
            Ok((v, o)) => (o, Ok(v)),
            Err(e) => (StepOutcome::failed(e.to_string()), Err(e)),
        };
        self.end_step(timer, outcome);
        value
    }

    /// Ouvre une étape (trace « début ») ; à refermer par [`Self::end_step`]. Pour les phases qui ne s'écrivent pas en une seule fonction.
    pub fn begin_step(&self, name: &str) -> StepTimer {
        let t = StepTimer {
            name: name.into(),
            started: self.clock.now(),
        };
        self.info(name, "début");
        t
    }

    pub fn end_step(&self, timer: StepTimer, mut o: StepOutcome) {
        let ms = (self.clock.now() - timer.started).num_milliseconds();
        let name = timer.name.as_str();
        for e in &o.elements {
            let level = match e.status {
                StepStatus::Failed => Level::Error,
                StepStatus::Warning => Level::Warn,
                StepStatus::Ok => Level::Info,
            };
            let ns = if e.namespace.is_empty() {
                String::new()
            } else {
                format!(" [{}]", e.namespace)
            };
            let d = if e.detail.is_empty() {
                String::new()
            } else {
                format!(" : {}", e.detail)
            };
            self.log(
                level,
                name,
                format!("{} {}{ns} → {}{d}", e.kind, e.key, e.action),
            );
        }
        if o.status == StepStatus::Ok && o.elements.iter().any(|e| e.status == StepStatus::Failed) {
            o.status = StepStatus::Warning;
        }
        let items = o.elements.len() as u32;
        match o.status {
            StepStatus::Failed => self.log(
                Level::Error,
                name,
                format!("échec en {ms} ms : {}", o.detail),
            ),
            StepStatus::Warning => self.warn(
                name,
                format!("terminé avec avertissement en {ms} ms : {}", o.detail),
            ),
            StepStatus::Ok => self.info(name, format!("terminé en {ms} ms : {}", o.detail)),
        }
        self.steps.lock().unwrap().push(StepReport {
            name: timer.name.clone(),
            status: o.status,
            duration_ms: ms,
            detail: o.detail,
            started_at: Some(timer.started),
            items,
            elements: o.elements,
        });
    }
}

#[async_trait]
impl crate::deploy::Checkpoint for RunContext {
    fn run_id(&self) -> String {
        RunContext::run_id(self)
    }
    async fn save(&self, point: deployer_domain::Resume) -> Result<(), String> {
        self.checkpoint(point).await.map_err(|e| e.to_string())
    }
}

/// Étape ouverte (voir [`RunContext::begin_step`]).
#[derive(Debug, Clone)]
pub struct StepTimer {
    name: String,
    started: chrono::DateTime<chrono::Utc>,
}

/// Résultat d'une étape : statut, détail lisible et éléments traités.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct StepOutcome {
    pub status: StepStatus,
    pub detail: String,
    pub elements: Vec<StepElement>,
}

impl StepOutcome {
    pub fn ok(detail: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Ok,
            detail: detail.into(),
            elements: vec![],
        }
    }
    pub fn failed(detail: impl Into<String>) -> Self {
        Self {
            status: StepStatus::Failed,
            detail: detail.into(),
            elements: vec![],
        }
    }
    pub fn with_elements(mut self, e: Vec<StepElement>) -> Self {
        self.elements = e;
        self
    }
}

/// Clé d'exclusion unique pour une pipeline de lecture : plusieurs lectures peuvent tourner ensemble (aucune n'écrit).
pub fn parallel_key(id: &str) -> String {
    static SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "{id}#{}",
        SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

/// Qui peut soumettre une tâche : la session de l'interface, ou un workflow GitHub (jeton OIDC, revendications épinglées), ou les deux
/// (le déploiement : même pipeline, admission différente selon l'appelant).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Audience {
    Interface,
    Github,
    Both,
}

impl Audience {
    /// La pipeline de ce public peut être lancée par `caller` (`Interface` ou `Github`).
    pub fn serves(self, caller: Audience) -> bool {
        self == Audience::Both || self == caller
    }
}

#[async_trait]
pub trait Pipeline: Send + Sync {
    fn spec(&self) -> PipelineSpec;
    /// Public de la pipeline : une tâche d'interface n'est pas lançable par un workflow, et inversement.
    fn audience(&self) -> Audience {
        Audience::Interface
    }
    /// Admission avant la création de l'exécution : droits (revendications GitHub, liste blanche), limitation de débit, puis
    /// contrôle des entrées. Renvoie les entrées normalisées. Par défaut, seul le contrôle des entrées (`validate`).
    fn admit(
        &self,
        _claims: Option<&deployer_domain::deploy::Claims>,
        params: &serde_json::Value,
    ) -> Result<serde_json::Value, crate::runs::TaskError> {
        self.validate(params)
            .map_err(crate::runs::TaskError::Invalid)
    }
    /// Ouverte au rôle lecteur : réservé aux pipelines qui ne font que lire l'état courant (aucune écriture, aucun effet de bord).
    fn open_to_viewers(&self) -> bool {
        false
    }
    /// Clé d'exclusion : deux tâches de même clé ne tournent pas ensemble (409). Par défaut, une seule exécution par pipeline.
    fn concurrency_key(&self, _params: &serde_json::Value) -> String {
        self.spec().id
    }
    /// Tâches avec lesquelles celle-ci ne tourne jamais en même temps : identifiants de pipelines, `prefixe-*` ou `famille:<nom>`.
    /// Lu **dans les deux sens** par le répartiteur (une tâche en cours qui déclare la nouvelle compte aussi). Par défaut : aucun.
    fn conflicts_with(&self, _params: &serde_json::Value) -> Vec<String> {
        vec![]
    }
    /// Familles d'exclusion de la pipeline (les écritures de clients Keycloak : `keycloak`). Par défaut, déduites de son identifiant.
    fn families(&self) -> Vec<String> {
        deployer_domain::cluster::familles_de(&self.spec().id)
    }
    /// Entrées telles qu'elles sont enregistrées avec l'exécution (résumé des gros lots, jamais de secret).
    fn stored_params(&self, params: &serde_json::Value) -> serde_json::Value {
        params.clone()
    }
    /// Résultat rendu au workflow qui a soumis la tâche, quand il diffère de celui de l'historique (ex. URL de ping des crons,
    /// réservées au dépôt appelant).
    fn result_for_caller(
        &self,
        _run: &Run,
        _claims: &deployer_domain::deploy::Claims,
    ) -> Option<serde_json::Value> {
        None
    }
    /// Le statut du run est « échec » si le rapport contient une erreur ou si l'exécution échoue.
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError>;
    /// La tâche vient de se terminer (réussie, échouée ou interrompue, y compris interrompue à la main) : la pipeline libère ce qu'elle
    /// détenait (le verrou de la ressource d'un déploiement). Par défaut : rien.
    fn on_finished(&self, _run: &Run) {}
    /// Reprend au démarrage une tâche qui a posé un point de reprise (`RunContext::checkpoint`) avant l'arrêt du service. Le contexte porte
    /// les entrées, les traces et les étapes d'avant la coupure ; le rapport rendu termine la tâche. Par défaut : une tâche ne se reprend pas.
    async fn resume(
        &self,
        _ctx: &RunContext,
        _point: &deployer_domain::Resume,
    ) -> Result<Report, AppError> {
        Err(AppError::Other(
            "cette tâche ne peut pas être reprise après un redémarrage".into(),
        ))
    }
    /// Contrôle des entrées avant la création de l'exécution : une phrase par problème. Renvoie les entrées normalisées
    /// (`null` si aucune). Par défaut : seules les entrées déclarées par `spec().inputs` sont acceptées, avec leur type.
    fn validate(&self, params: &serde_json::Value) -> Result<serde_json::Value, Vec<String>> {
        validate_inputs(&self.spec().inputs, params)
    }
}

/// Contrôle générique d'un objet JSON contre les entrées déclarées (inconnues, manquantes, mauvais type).
pub fn validate_inputs(
    inputs: &[deployer_domain::InputSpec],
    params: &serde_json::Value,
) -> Result<serde_json::Value, Vec<String>> {
    use serde_json::Value;
    let empty = serde_json::Map::new();
    let obj = match params {
        Value::Null => &empty,
        Value::Object(o) => o,
        _ => return Err(vec!["les entrées doivent être un objet JSON".into()]),
    };
    let mut problems = vec![];
    for k in obj.keys() {
        if !inputs.iter().any(|i| &i.name == k) {
            problems.push(format!("entrée inconnue : {k}"));
        }
    }
    for i in inputs {
        match obj.get(&i.name) {
            None | Some(Value::Null) if i.required => {
                problems.push(format!("entrée requise : {}", i.name))
            }
            Some(v) if !v.is_null() => {
                let ok = match i.kind.as_str() {
                    "boolean" => v.is_boolean(),
                    "string" => v.is_string(),
                    "integer" => v.is_i64() || v.is_u64(),
                    _ => true,
                };
                if !ok {
                    problems.push(format!("{} : type {} attendu", i.name, i.kind));
                }
            }
            _ => {}
        }
    }
    if !problems.is_empty() {
        return Err(problems);
    }
    Ok(if obj.is_empty() {
        Value::Null
    } else {
        Value::Object(obj.clone())
    })
}

#[derive(Default, Clone)]
pub struct PipelineRegistry {
    items: Vec<Arc<dyn Pipeline>>,
}

impl PipelineRegistry {
    pub fn with(mut self, p: Arc<dyn Pipeline>) -> Self {
        self.items.push(p);
        self
    }
    pub fn get(&self, id: &str) -> Option<Arc<dyn Pipeline>> {
        self.items.iter().find(|p| p.spec().id == id).cloned()
    }
    pub fn specs(&self) -> Vec<PipelineSpec> {
        self.items.iter().map(|p| p.spec()).collect()
    }
    /// Pipelines de l'un des deux publics, avec leurs entrées.
    pub fn specs_for(&self, audience: Audience) -> Vec<PipelineSpec> {
        self.items
            .iter()
            .filter(|p| p.audience().serves(audience))
            .map(|p| p.spec())
            .collect()
    }
}

/// Vérifie la cohérence dépôt cloud-infra ↔ diagramme ↔ Coolify (lecture seule).
pub struct ConsistencyPipeline {
    pub repo: Arc<dyn InfraRepo>,
    pub coolify: Arc<dyn CoolifyReader>,
}

#[async_trait]
impl Pipeline for ConsistencyPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: "verification-coherence".into(),
            title: "Vérification de cohérence".into(),
            description: "Compare les stacks du dépôt cloud-infra, le diagramme réseau et les ressources Coolify (lecture seule).".into(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let (catalog, diagram) = ctx
            .step("Lecture du dépôt", async {
                let c = self.repo.catalog().await?;
                let d = self.repo.diagram().await?;
                let detail = format!(
                    "{} dossiers, {} flux, révision {}",
                    c.nodes.len(),
                    d.flux.len(),
                    c.revision.as_deref().unwrap_or("inconnue")
                );
                Ok(((c, d), detail))
            })
            .await?;
        let teams: Vec<String> = catalog
            .nodes
            .values()
            .filter_map(|n| n.link.as_ref())
            .map(|l| l.coolify.clone())
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let inventory = ctx
            .step_with("Lecture de Coolify", async {
                let inv = self.coolify.inventory(&teams).await;
                let n: usize = inv.teams.values().map(Vec::len).sum();
                let mut els: Vec<StepElement> = vec![];
                for t in &teams {
                    let (status, action, detail) = match inv.unreachable.get(t) {
                        Some(why) => (StepStatus::Warning, "illisible", why.to_string()),
                        None => (
                            StepStatus::Ok,
                            "lue",
                            format!("{} ressource(s)", inv.teams.get(t).map_or(0, Vec::len)),
                        ),
                    };
                    els.push(StepElement {
                        kind: "équipe Coolify".into(),
                        key: t.clone(),
                        action: action.into(),
                        status,
                        detail,
                        ..Default::default()
                    });
                }
                let o = StepOutcome::ok(format!(
                    "{n} ressources, {} équipe(s) illisible(s)",
                    inv.unreachable.len()
                ))
                .with_elements(els);
                Ok((inv.clone(), o))
            })
            .await?;
        // Domaines Coolify, accès par route (labels des compose déclarés) et DNS Headscale : lecture seule, jamais de correction.
        let vpn_dns = ctx
            .step_with("Domaines Coolify et DNS Headscale", async {
                let composes = self.repo.routage_compose().await?;
                let inv = self.coolify.domaines(&teams).await;
                let vue = deployer_domain::domaines::construire_vue(&catalog, &inv, &composes);
                let hs = self.repo.headscale().await;
                let n_vpn = vue.routes.iter().filter(|r| r.acces.est_restreint_vpn()).count();
                let o = StepOutcome::ok(format!(
                    "{} domaine(s) lu(s) dans Coolify, {n_vpn} restreint(s) au VPN, {} équipe(s) illisible(s)",
                    vue.routes.len(),
                    vue.equipes_indisponibles.len()
                ));
                Ok((deployer_domain::domaines::verifier_vpn_dns(&vue, &hs), o))
            })
            .await?;
        // Les règles sont évaluées ensemble (elles se recoupent), puis publiées une étape par groupe de règles.
        let mut findings = check_consistency(&ConsistencyInput {
            catalog: &catalog,
            diagram: &diagram,
            coolify: &inventory,
        });
        findings.extend(vpn_dns);
        findings.sort_by(|a, b| {
            b.severity
                .cmp(&a.severity)
                .then_with(|| a.code.cmp(&b.code))
                .then_with(|| a.subject.cmp(&b.subject))
        });
        let groups: [(&str, &str, fn(&str) -> bool); 5] = [
            (
                "Vérification : diagramme réseau",
                "extrémités et flux du diagramme",
                |c| c.starts_with("diagramme") || c.starts_with("flux"),
            ),
            (
                "Vérification : liaisons Coolify des stacks",
                "une liaison par dossier déployable",
                |c| c.starts_with("stack-") || c.starts_with("liaison"),
            ),
            (
                "Vérification : ressources Coolify",
                "présence, nom et santé des ressources",
                |c| c.starts_with("coolify"),
            ),
            (
                "Vérification : VPN et DNS Headscale",
                "domaines restreints au VPN déclarés dans le DNS Headscale",
                |c| c.starts_with("vpn-dns"),
            ),
            ("Vérification : autres règles", "règles restantes", |_| true),
        ];
        let mut taken = vec![false; findings.len()];
        for (name, what, is_group) in groups {
            let mine: Vec<(usize, &deployer_domain::Finding)> = findings
                .iter()
                .enumerate()
                .filter(|(i, f)| !taken[*i] && is_group(&f.code))
                .collect();
            for (i, _) in &mine {
                taken[*i] = true;
            }
            if name.ends_with("autres règles") && mine.is_empty() {
                continue;
            }
            let els: Vec<StepElement> = mine
                .iter()
                .map(|(_, f)| StepElement {
                    kind: f.code.clone(),
                    key: f.subject.clone(),
                    action: match f.severity {
                        Severity::Error => "erreur",
                        Severity::Warning => "avertissement",
                        Severity::Info => "information",
                    }
                    .into(),
                    status: match f.severity {
                        Severity::Error => StepStatus::Failed,
                        Severity::Warning => StepStatus::Warning,
                        Severity::Info => StepStatus::Ok,
                    },
                    detail: f.message.clone(),
                    ..Default::default()
                })
                .collect();
            let detail = if els.is_empty() {
                format!("{what} : aucun constat")
            } else {
                format!("{what} : {} constat(s)", els.len())
            };
            let mut o = StepOutcome::ok(detail).with_elements(els);
            // Un constat d'erreur n'échoue pas l'étape (l'exécution a réussi) : avertissement visible.
            if o.elements.iter().any(|e| e.status != StepStatus::Ok) {
                o.status = StepStatus::Warning;
            }
            ctx.step_with(name, async { Ok(((), o)) }).await?;
        }
        let count = |s: Severity| findings.iter().filter(|f| f.severity == s).count();
        let summary = format!(
            "{} erreur(s), {} avertissement(s), {} information(s)",
            count(Severity::Error),
            count(Severity::Warning),
            count(Severity::Info)
        );
        let steps = ctx.steps.lock().unwrap().clone();
        Ok(Report {
            summary,
            steps,
            findings,
            result: serde_json::Value::Null,
        })
    }
}
