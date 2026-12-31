//! Pipelines de l'analyse des images : une pipeline parent (reader → processor → writer) et une pipeline enfant par image et plateforme.
//!
//! Le parent construit la liste des analyses, plafonne le nombre d'enfants actifs, puis agrège leur bilan. Chaque enfant analyse **une
//! seule image pour une plateforme** (SBOM d'abord, image en repli) et écrit son résultat dans le cache dès qu'il termine : l'interface
//! le voit apparaître progressivement. L'échec d'un enfant n'interrompt pas les autres.

use super::service::{ImagesService, NoteLevel, PlannedScan};
use crate::pipelines::{validate_inputs, Pipeline, RunContext, StepOutcome};
use crate::runs::{RunService, TaskError};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::docker_images::scan::{validate_target, ScanTarget};
use deployer_domain::{
    Finding, InputSpec, PipelineSpec, Report, RunStatus, Severity, StepElement, StepStatus, Trigger,
};
use serde_json::{json, Value};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub const PIPELINE_ANALYSE: &str = "images-docker-analyse";
pub const PIPELINE_SCAN: &str = "images-docker-scan";

/// Concurrence par défaut des pipelines enfants.
pub const DEFAULT_SCAN_CONCURRENCY: usize = 2;
/// Plafond de la valeur configurable : au-delà, la charge du worker et des registres n'est plus maîtrisée.
pub const MAX_SCAN_CONCURRENCY: usize = 32;

/// Valeur de `DEPLOYER_DOCKER_IMAGES_SCAN_CONCURRENCY` : entier strictement positif ; absente, elle vaut 2. Une valeur invalide est
/// une erreur de configuration et ne se remplace jamais silencieusement par la valeur par défaut.
pub fn parse_scan_concurrency(raw: Option<&str>) -> Result<usize, String> {
    match raw {
        None => Ok(DEFAULT_SCAN_CONCURRENCY),
        Some(value) => value
            .parse::<usize>()
            .ok()
            .filter(|n| (1..=MAX_SCAN_CONCURRENCY).contains(n) && value.bytes().all(|b| b.is_ascii_digit()))
            .ok_or_else(|| {
                format!(
                    "DEPLOYER_DOCKER_IMAGES_SCAN_CONCURRENCY invalide : entier de 1 à {MAX_SCAN_CONCURRENCY} attendu, reçu {value:?}"
                )
            }),
    }
}

/// Lancement et suivi des pipelines enfants (le répartiteur réel, ou une doublure de test).
#[async_trait]
pub trait ChildRuns: Send + Sync {
    async fn submit(
        &self,
        parent: &str,
        pipeline: &str,
        params: Value,
    ) -> Result<String, TaskError>;
    /// Attend la fin de la tâche et renvoie son statut et son résumé.
    async fn wait(&self, id: &str) -> Result<(RunStatus, String), AppError>;
}

pub struct RunServiceChildren(pub Arc<RunService>);

#[async_trait]
impl ChildRuns for RunServiceChildren {
    async fn submit(
        &self,
        parent: &str,
        pipeline: &str,
        params: Value,
    ) -> Result<String, TaskError> {
        self.0
            .submit_child(
                parent,
                pipeline,
                Trigger {
                    kind: "schedule".into(),
                    actor: "images-docker".into(),
                },
                params,
            )
            .await
    }

    async fn wait(&self, id: &str) -> Result<(RunStatus, String), AppError> {
        loop {
            let run = self.0.get(id).await?;
            if run.status != RunStatus::Running {
                let summary = run.report.map(|r| r.summary).unwrap_or_default();
                return Ok((run.status, summary));
            }
            tokio::time::sleep(Duration::from_millis(300)).await;
        }
    }
}

/// Accès différé au répartiteur : les pipelines sont construites avant lui.
#[derive(Default, Clone)]
pub struct ChildRunsHandle(Arc<OnceLock<Arc<dyn ChildRuns>>>);

impl ChildRunsHandle {
    pub fn set(&self, runs: Arc<dyn ChildRuns>) {
        let _ = self.0.set(runs);
    }
    fn get(&self) -> Option<Arc<dyn ChildRuns>> {
        self.0.get().cloned()
    }
}

pub struct ImagesAnalysePipeline {
    pub service: Arc<ImagesService>,
    pub children: ChildRunsHandle,
    pub concurrency: usize,
}

#[derive(Debug, Clone)]
struct ChildOutcome {
    scan: PlannedScan,
    run_id: Option<String>,
    status: ChildStatus,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum ChildStatus {
    Succeeded,
    Failed(String),
    /// Une autre exécution analyse déjà cette image : son résultat arrivera dans le cache.
    AlreadyRunning,
}

#[async_trait]
impl Pipeline for ImagesAnalysePipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_ANALYSE.into(),
            title: "Analyse des images Docker".into(),
            description: "Recherche les versions et analyse les vulnérabilités (Trivy) des images déclarées dans les Compose. Informatif : ne modifie ni fichier, ni image, ni ressource Coolify, et ne crée aucune pull request.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![InputSpec::new(
                "entree",
                "string",
                false,
                "Identifiant `stack/service` d'une entrée : relance ciblée de cette seule utilisation.",
            )],
        }
    }

    fn concurrency_key(&self, params: &Value) -> String {
        let scope = params.get("entree").and_then(Value::as_str).unwrap_or("*");
        format!("{PIPELINE_ANALYSE}:{scope}")
    }

    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        // `chemins_autorises` : posé par le serveur (droits par périmètre), liste de dossiers de stack ; ne peut que restreindre.
        let mut rest = params.clone();
        let allowed = rest
            .as_object_mut()
            .and_then(|o| o.remove("chemins_autorises"));
        let mut value = validate_inputs(&self.spec().inputs, &rest)?;
        if let Some(list) = allowed {
            if !list
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string))
            {
                return Err(vec!["chemins_autorises : liste de chaînes attendue".into()]);
            }
            if value.is_null() {
                value = json!({});
            }
            value["chemins_autorises"] = list;
        }
        if let Some(entry) = value.get("entree").and_then(Value::as_str) {
            let ok = entry.len() <= 200
                && entry.matches('/').count() >= 1
                && entry
                    .split('/')
                    .all(|part| !part.is_empty() && part != "." && part != "..")
                && entry
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'/' | b'_' | b'-' | b'.'));
            if !ok {
                return Err(vec!["entree : identifiant `stack/service` invalide".into()]);
            }
        }
        Ok(value)
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let only = ctx
            .params()
            .get("entree")
            .and_then(Value::as_str)
            .map(str::to_string);
        // Reader : références, versions, identification des digests.
        let preparation = ctx
            .step_with("Lecture : références, versions et digests", async {
                let allowed: Option<std::collections::BTreeSet<String>> = ctx
                    .params()
                    .get("chemins_autorises")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect()
                    });
                let preparation = self
                    .service
                    .prepare_scoped(only.as_deref(), allowed.as_ref())
                    .await?;
                let mut elements = Vec::new();
                for note in &preparation.notes {
                    elements.push(StepElement {
                        kind: "image".into(),
                        key: note
                            .message
                            .split(" : ")
                            .next()
                            .unwrap_or_default()
                            .to_string(),
                        action: if note.level == NoteLevel::Warn {
                            "à vérifier"
                        } else {
                            "traitée"
                        }
                        .into(),
                        status: if note.level == NoteLevel::Warn {
                            StepStatus::Warning
                        } else {
                            StepStatus::Ok
                        },
                        detail: note.message.clone(),
                        ..Default::default()
                    });
                }
                let mut outcome = StepOutcome::ok(format!(
                    "{} entrée(s), {} analyse(s) à effectuer, {} échec(s)",
                    preparation.entries,
                    preparation.scans.len(),
                    preparation.failures
                ))
                .with_elements(elements);
                if preparation.failures > 0 {
                    outcome.status = StepStatus::Warning;
                }
                Ok((preparation, outcome))
            })
            .await?;
        // Processor : une pipeline enfant par image et plateforme, nombre d'enfants actifs plafonné.
        let outcomes = if preparation.scans.is_empty() {
            ctx.step(
                "Analyses",
                async {
                    let detail = if self.service.scanner_configured() {
                        "aucune analyse à effectuer (scan désactivé, références non résolues ou non identifiées)"
                    } else {
                        "worker Trivy non configuré : aucune analyse de vulnérabilités"
                    };
                    Ok(((), detail.to_string()))
                },
            )
            .await?;
            Vec::new()
        } else {
            let children = self.children.get().ok_or_else(|| {
                AppError::Other("répartiteur indisponible pour les analyses".into())
            })?;
            let parent = ctx.run_id();
            let scans = preparation.scans.clone();
            let concurrency = self.concurrency;
            ctx.step_with("Analyses : une pipeline enfant par image", async {
                let outcomes = run_children(children, &parent, scans, concurrency).await;
                let failed = outcomes.iter().filter(|o| matches!(o.status, ChildStatus::Failed(_))).count();
                let elements: Vec<StepElement> = outcomes
                    .iter()
                    .map(|o| StepElement {
                        kind: "image".into(),
                        key: format!("{}@{} ({})", o.scan.target.repository, short(&o.scan.target.digest), o.scan.target.platform),
                        action: match &o.status {
                            ChildStatus::Succeeded => "analysée",
                            ChildStatus::Failed(_) => "en échec",
                            ChildStatus::AlreadyRunning => "déjà en cours",
                        }
                        .into(),
                        status: match &o.status {
                            ChildStatus::Succeeded => StepStatus::Ok,
                            ChildStatus::Failed(_) => StepStatus::Failed,
                            ChildStatus::AlreadyRunning => StepStatus::Warning,
                        },
                        detail: match &o.status {
                            ChildStatus::Failed(why) => why.clone(),
                            _ => o.run_id.clone().map(|id| format!("tâche {id}")).unwrap_or_default(),
                        },
                        ..Default::default()
                    })
                    .collect();
                let mut outcome = StepOutcome::ok(format!(
                    "{} analyse(s), {} réussie(s), {failed} en échec (maximum {concurrency} en parallèle)",
                    outcomes.len(),
                    outcomes.iter().filter(|o| o.status == ChildStatus::Succeeded).count(),
                ))
                .with_elements(elements);
                if failed > 0 {
                    outcome.status = StepStatus::Warning;
                }
                Ok((outcomes, outcome))
            })
            .await?
        };
        // Writer : chaque enfant a déjà écrit son résultat dans le cache ; le parent agrège le bilan sans présenter une exécution
        // partielle comme entièrement réussie.
        let steps = ctx.steps.lock().unwrap().clone();
        let failed: Vec<_> = outcomes
            .iter()
            .filter(|o| matches!(o.status, ChildStatus::Failed(_)))
            .collect();
        let findings: Vec<Finding> = failed
            .iter()
            .map(|o| {
                Finding::new(
                    "images-analyse-echec",
                    Severity::Warning,
                    format!(
                        "{}@{}",
                        o.scan.target.repository,
                        short(&o.scan.target.digest)
                    ),
                    match &o.status {
                        ChildStatus::Failed(why) => why.clone(),
                        _ => String::new(),
                    },
                )
            })
            .collect();
        let done = outcomes
            .iter()
            .filter(|o| o.status == ChildStatus::Succeeded)
            .count();
        let summary = if outcomes.is_empty() && preparation.failures == 0 {
            format!(
                "{} entrée(s) actualisée(s), aucune analyse de vulnérabilités",
                preparation.entries
            )
        } else if failed.is_empty() && preparation.failures == 0 {
            format!(
                "{} entrée(s) actualisée(s), {done}/{} analyse(s) réussie(s)",
                preparation.entries,
                outcomes.len()
            )
        } else {
            format!(
                "exécution partielle : {} échec(s) de lecture, {done}/{} analyse(s) réussie(s)",
                preparation.failures,
                outcomes.len()
            )
        };
        Ok(Report {
            summary,
            steps,
            findings,
            result: json!({
                "entree": only,
                "entrees": preparation.entries,
                "echecs_lecture": preparation.failures,
                "enfants": outcomes.iter().map(|o| json!({
                    "tache": o.run_id,
                    "depot": o.scan.target.repository,
                    "digest": o.scan.target.digest,
                    "plateforme": o.scan.target.platform,
                    "entrees": o.scan.entries,
                    "statut": match &o.status {
                        ChildStatus::Succeeded => "reussie",
                        ChildStatus::Failed(_) => "echec",
                        ChildStatus::AlreadyRunning => "deja_en_cours",
                    },
                })).collect::<Vec<_>>(),
            }),
        })
    }
}

fn short(digest: &str) -> String {
    digest.chars().take(19).collect()
}

/// Soumet un enfant par analyse sans jamais en avoir plus de `limit` actifs.
async fn run_children(
    children: Arc<dyn ChildRuns>,
    parent: &str,
    scans: Vec<PlannedScan>,
    limit: usize,
) -> Vec<ChildOutcome> {
    let permits = Arc::new(tokio::sync::Semaphore::new(limit.max(1)));
    let mut tasks = tokio::task::JoinSet::new();
    for (index, scan) in scans.into_iter().enumerate() {
        let children = children.clone();
        let permits = permits.clone();
        let parent = parent.to_string();
        tasks.spawn(async move {
            let _permit = permits.acquire_owned().await.expect("sémaphore ouvert");
            let params = json!({
                "depot": scan.target.repository,
                "digest": scan.target.digest,
                "plateforme": scan.target.platform,
                "parent": parent,
            });
            let outcome = match children.submit(&parent, PIPELINE_SCAN, params).await {
                Ok(id) => match children.wait(&id).await {
                    Ok((RunStatus::Succeeded, _)) => ChildOutcome {
                        scan,
                        run_id: Some(id),
                        status: ChildStatus::Succeeded,
                    },
                    Ok((status, summary)) => ChildOutcome {
                        scan,
                        run_id: Some(id),
                        status: ChildStatus::Failed(if summary.is_empty() {
                            format!("tâche enfant {status:?}")
                        } else {
                            summary
                        }),
                    },
                    Err(error) => ChildOutcome {
                        scan,
                        run_id: Some(id),
                        status: ChildStatus::Failed(error.to_string()),
                    },
                },
                Err(TaskError::Busy(_) | TaskError::Conflict(_)) => ChildOutcome {
                    scan,
                    run_id: None,
                    status: ChildStatus::AlreadyRunning,
                },
                Err(error) => ChildOutcome {
                    scan,
                    run_id: None,
                    status: ChildStatus::Failed(error.to_string()),
                },
            };
            (index, outcome)
        });
    }
    let mut collected = Vec::new();
    while let Some(joined) = tasks.join_next().await {
        match joined {
            Ok(item) => collected.push(item),
            Err(error) => tracing::error!(erreur = %error, "pipeline enfant d'analyse interrompue"),
        }
    }
    collected.sort_by_key(|(index, _)| *index);
    collected.into_iter().map(|(_, outcome)| outcome).collect()
}

pub struct ImagesScanPipeline {
    pub service: Arc<ImagesService>,
}

impl ImagesScanPipeline {
    fn target(params: &Value) -> Result<ScanTarget, Vec<String>> {
        let get = |key: &str| {
            params
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let target = ScanTarget {
            repository: get("depot"),
            digest: get("digest"),
            platform: get("plateforme"),
        };
        validate_target(&target).map_err(|e| vec![e])?;
        Ok(target)
    }
}

#[async_trait]
impl Pipeline for ImagesScanPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_SCAN.into(),
            title: "Analyse d'une image Docker".into(),
            description: "Analyse une image pour une plateforme : SBOM d'abord, puis analyse de l'image en repli (Trivy). Lancée par l'analyse des images Docker.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![
                InputSpec::new("depot", "string", true, "Dépôt normalisé (docker.io/library/postgres)."),
                InputSpec::new("digest", "string", true, "Digest sha256 du manifeste de la plateforme."),
                InputSpec::new("plateforme", "string", true, "os/architecture (linux/amd64)."),
                InputSpec::new("parent", "string", false, "Tâche d'analyse parente."),
            ],
        }
    }

    fn concurrency_key(&self, params: &Value) -> String {
        match Self::target(params) {
            Ok(target) => format!("{PIPELINE_SCAN}:{}", target.cache_key()),
            Err(_) => PIPELINE_SCAN.to_string(),
        }
    }

    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let value = validate_inputs(&self.spec().inputs, params)?;
        Self::target(&value)?;
        Ok(value)
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let target = Self::target(ctx.params()).map_err(|e| AppError::Other(e.join(" ; ")))?;
        let report = ctx
            .step("SBOM puis analyse de l'image", async {
                let report = self
                    .service
                    .scan_target(&target)
                    .await
                    .map_err(AppError::Other)?;
                let detail = format!(
                    "{} vulnérabilité(s) par {} (digest {}, plateforme {})",
                    report.vulnerabilities.len(),
                    match report.method {
                        deployer_domain::docker_images::scan::ScanMethod::Sbom => "SBOM",
                        deployer_domain::docker_images::scan::ScanMethod::Image =>
                            "analyse de l'image",
                    },
                    short(&report.target.digest),
                    report.target.platform
                );
                Ok((report, detail))
            })
            .await?;
        let steps = ctx.steps.lock().unwrap().clone();
        Ok(Report {
            summary: format!("{} vulnérabilité(s)", report.vulnerabilities.len()),
            steps,
            findings: vec![],
            result: json!({
                "methode": report.method,
                "digest": report.target.digest,
                "plateforme": report.target.platform,
                "nombre": report.vulnerabilities.len(),
                "repli": report.fallback_reason,
            }),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;

    #[derive(Default)]
    struct FakeChildren {
        active: AtomicUsize,
        max_active: AtomicUsize,
        submitted: Mutex<Vec<Value>>,
        fail_digest: Mutex<Option<String>>,
        busy_digest: Mutex<Option<String>>,
    }

    #[async_trait]
    impl ChildRuns for FakeChildren {
        async fn submit(
            &self,
            _parent: &str,
            pipeline: &str,
            params: Value,
        ) -> Result<String, TaskError> {
            assert_eq!(pipeline, PIPELINE_SCAN);
            let digest = params["digest"].as_str().unwrap().to_string();
            if self.busy_digest.lock().unwrap().as_deref() == Some(digest.as_str()) {
                return Err(TaskError::Busy("déjà en cours".into()));
            }
            let now = self.active.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_active.fetch_max(now, Ordering::SeqCst);
            self.submitted.lock().unwrap().push(params);
            Ok(digest)
        }
        async fn wait(&self, id: &str) -> Result<(RunStatus, String), AppError> {
            tokio::time::sleep(Duration::from_millis(50)).await;
            self.active.fetch_sub(1, Ordering::SeqCst);
            if self.fail_digest.lock().unwrap().as_deref() == Some(id) {
                Ok((RunStatus::Failed, "Trivy a échoué".into()))
            } else {
                Ok((RunStatus::Succeeded, "0 vulnérabilité".into()))
            }
        }
    }

    fn planned(n: u8) -> PlannedScan {
        PlannedScan {
            target: ScanTarget {
                repository: format!("docker.io/library/img{n}"),
                digest: format!("sha256:{}", format!("{n:02x}").repeat(32)),
                platform: "linux/amd64".into(),
            },
            entries: vec![format!("s/{n}")],
            references: vec![],
        }
    }

    #[tokio::test(start_paused = true)]
    async fn cinq_images_deux_enfants_au_plus_et_un_echec_ne_bloque_pas_les_autres() {
        let fake = Arc::new(FakeChildren::default());
        *fake.fail_digest.lock().unwrap() = Some(planned(2).target.digest);
        let outcomes = run_children(
            fake.clone(),
            "run-parent",
            (1..=5).map(planned).collect(),
            2,
        )
        .await;
        assert_eq!(outcomes.len(), 5);
        assert_eq!(
            fake.max_active.load(Ordering::SeqCst),
            2,
            "jamais plus de deux enfants simultanés"
        );
        assert_eq!(
            fake.submitted.lock().unwrap().len(),
            5,
            "un enfant par image"
        );
        assert!(fake
            .submitted
            .lock()
            .unwrap()
            .iter()
            .all(|p| p["parent"] == "run-parent"));
        let failed: Vec<_> = outcomes
            .iter()
            .filter(|o| matches!(o.status, ChildStatus::Failed(_)))
            .collect();
        assert_eq!(failed.len(), 1);
        assert_eq!(
            outcomes
                .iter()
                .filter(|o| o.status == ChildStatus::Succeeded)
                .count(),
            4
        );
        // L'ordre de la liste est conservé dans le bilan.
        assert_eq!(outcomes[0].scan.target.repository, "docker.io/library/img1");
    }

    #[tokio::test(start_paused = true)]
    async fn une_analyse_deja_en_cours_ailleurs_n_est_pas_un_echec() {
        let fake = Arc::new(FakeChildren::default());
        *fake.busy_digest.lock().unwrap() = Some(planned(1).target.digest);
        let outcomes = run_children(fake, "p", vec![planned(1), planned(2)], 2).await;
        assert_eq!(outcomes[0].status, ChildStatus::AlreadyRunning);
        assert_eq!(outcomes[1].status, ChildStatus::Succeeded);
    }

    #[test]
    fn la_concurrence_par_defaut_est_deux_et_toute_valeur_invalide_est_une_erreur() {
        assert_eq!(parse_scan_concurrency(None), Ok(2));
        assert_eq!(parse_scan_concurrency(Some("5")), Ok(5));
        for bad in ["0", "-1", "abc", "", "1.5", "99", "+3"] {
            assert!(parse_scan_concurrency(Some(bad)).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn la_pipeline_enfant_refuse_les_parametres_invalides_et_s_exclut_par_image() {
        let pipeline = ImagesScanPipeline {
            service: Arc::new(crate::images::tests::bare_service()),
        };
        let ok = json!({"depot": "docker.io/library/redis", "digest": format!("sha256:{}", "a".repeat(64)), "plateforme": "linux/amd64"});
        assert!(pipeline.validate(&ok).is_ok());
        let mut other = ok.clone();
        other["digest"] = json!(format!("sha256:{}", "b".repeat(64)));
        assert_ne!(
            pipeline.concurrency_key(&ok),
            pipeline.concurrency_key(&other)
        );
        let mut bad = ok.clone();
        bad["plateforme"] = json!("linux/amd64; id");
        assert!(pipeline.validate(&bad).is_err());
        assert!(pipeline.validate(&json!({"depot": "x"})).is_err());
    }

    #[test]
    fn l_entree_ciblee_est_validee() {
        let pipeline = ImagesAnalysePipeline {
            service: Arc::new(crate::images::tests::bare_service()),
            children: ChildRunsHandle::default(),
            concurrency: 2,
        };
        assert!(pipeline
            .validate(&json!({"entree": "data2/immich/server"}))
            .is_ok());
        assert!(pipeline.validate(&json!(null)).is_ok());
        assert!(pipeline.validate(&json!({"entree": "../etc"})).is_err());
        assert!(pipeline
            .validate(&json!({"entree": "pas-de-barre"}))
            .is_err());
        assert_ne!(
            pipeline.concurrency_key(&json!({"entree": "a/b"})),
            pipeline.concurrency_key(&json!(null))
        );
    }
}
