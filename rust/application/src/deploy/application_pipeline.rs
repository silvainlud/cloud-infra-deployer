//! Pipeline `deploiement-application` : changer la version (la valeur de la variable) d'une application enregistrée dans
//! `ressources.yaml`, depuis l'interface. Passe par `POST /api/tasks` comme toute exécution : entrées contrôlées avant la création
//! de la ligne, traces de chaque changement d'état Coolify, résultat structuré (valeur précédente, santé, révision).

use super::service::{DeployError, DeploymentService};
use crate::pipelines::{validate_inputs, Pipeline, RunContext, StepOutcome};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::deploy::DeployStatus;
use deployer_domain::{Finding, InputSpec, PipelineSpec, Report, Severity};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub const DEPLOY_APPLICATION: &str = "deploiement-application";
pub const READ_APPLICATIONS: &str = "applications-lecture";

/// Échecs consécutifs de lecture de Coolify tolérés pendant le suivi avant d'abandonner.
const MAX_READ_FAILURES: u32 = 5;

pub struct DeployApplicationPipeline {
    pub service: Arc<DeploymentService>,
    /// Pause entre deux lectures de l'état Coolify.
    pub poll: Duration,
}

impl DeployApplicationPipeline {
    pub fn new(service: Arc<DeploymentService>) -> Self {
        Self {
            service,
            poll: Duration::from_secs(5),
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new(
                "ressource",
                "string",
                true,
                "Alias de l'application dans ressources.yaml.",
            ),
            InputSpec::new(
                "valeur",
                "string",
                true,
                "Nouvelle valeur de la variable (tag de l'image), conforme au motif de la ressource.",
            ),
        ]
    }
}

fn refusal(ctx: &RunContext, code: &str, status: u16, message: String) -> Report {
    Report {
        summary: format!("refusé : {message}"),
        steps: ctx.steps.lock().unwrap().clone(),
        findings: vec![Finding::new(
            &code.replace('_', "-"),
            Severity::Error,
            "",
            message.clone(),
        )],
        result: json!({"erreur": {"code": code, "statut": status, "message": message}}),
    }
}

#[async_trait]
impl Pipeline for DeployApplicationPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: DEPLOY_APPLICATION.into(),
            title: "Déploiement d'une application".into(),
            description: "Change la version d'une application enregistrée (variable de tag dans Coolify), déclenche le déploiement et suit sa santé. Lancé depuis la page Applications."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let ok = validate_inputs(&Self::inputs(), params)?;
        let get = |k: &str| ok.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let (alias, value) = (get("ressource"), get("valeur"));
        if value.is_empty() {
            return Err(vec!["valeur : ne peut pas être vide".into()]);
        }
        self.service
            .check_manual(alias, value)
            .map_err(|m| vec![m])?;
        Ok(json!({"ressource": alias, "valeur": value}))
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let text = |k: &str| {
            ctx.params()
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let (alias, value) = (text("ressource"), text("valeur"));
        let actor = ctx.actor();

        let timer = ctx.begin_step("Déclenchement");
        let id = match self.service.start_manual(&alias, &value, &actor).await {
            Ok(id) => {
                ctx.end_step(
                    timer,
                    StepOutcome::ok(format!("variable écrite, déploiement lancé ({id})")),
                );
                id
            }
            Err(e) => {
                let (code, status, message) = match e {
                    DeployError::Conflict(m) => ("deja_en_cours", 409, m),
                    DeployError::ValueRejected(m) => ("valeur_refusee", 422, m),
                    DeployError::NotFound => {
                        ("ressource_inconnue", 404, "ressource inconnue".into())
                    }
                    DeployError::CoolifyUnavailable(m) => ("coolify_indisponible", 502, m),
                    other => ("deploiement_impossible", 500, format!("{other:?}")),
                };
                ctx.end_step(timer, StepOutcome::failed(message.clone()));
                return Ok(refusal(ctx, code, status, message));
            }
        };

        let timer = ctx.begin_step("Suivi du déploiement");
        let (mut seen, mut failures) = (0usize, 0u32);
        let (rec, lost) = loop {
            match self.service.follow(&id).await {
                Ok(rec) => {
                    failures = 0;
                    for ev in rec.events.iter().skip(seen) {
                        ctx.log(ev.level, &ev.step, ev.message.clone());
                    }
                    seen = rec.events.len();
                    if rec.is_final() {
                        break (rec, None);
                    }
                }
                Err(e) => {
                    failures += 1;
                    ctx.warn(
                        "Suivi du déploiement",
                        format!(
                            "lecture de Coolify impossible ({failures}/{MAX_READ_FAILURES}) : {}",
                            e.summary()
                        ),
                    );
                    if failures >= MAX_READ_FAILURES {
                        let Some(rec) = self.service.record(&id) else {
                            return Err(AppError::Other(
                                "enregistrement du déploiement disparu".into(),
                            ));
                        };
                        break (rec, Some(e.summary()));
                    }
                }
            }
            tokio::time::sleep(self.poll).await;
        };

        let succeeded = lost.is_none() && rec.status == DeployStatus::Done;
        let detail = match (&lost, rec.status) {
            (Some(why), _) => format!("suivi abandonné : {why}"),
            (None, DeployStatus::Done) => format!(
                "terminé : état Coolify « {} », santé « {} »",
                rec.coolify_state, rec.health
            ),
            (None, s) => format!(
                "{s:?} : {}",
                if rec.error.is_empty() {
                    &rec.coolify_state
                } else {
                    &rec.error
                }
            ),
        };
        ctx.end_step(
            timer,
            if succeeded {
                StepOutcome::ok(detail.clone())
            } else {
                StepOutcome::failed(detail.clone())
            },
        );

        let result = json!({
            "ressource": alias,
            "valeur": value,
            "ancienne_valeur": rec.previous_known.then(|| rec.previous_value.clone()),
            "statut": format!("{:?}", rec.status).to_lowercase(),
            "sante": rec.health,
            "etat_coolify": rec.coolify_state,
            "revision": rec.commit,
            "deploiement_coolify": rec.deploy_uuid,
        });
        let steps = ctx.steps.lock().unwrap().clone();
        Ok(Report {
            summary: if succeeded {
                format!("{alias} déployée en {value}")
            } else {
                format!("déploiement de {alias} en {value} : {detail}")
            },
            steps,
            findings: if succeeded {
                vec![]
            } else {
                vec![Finding::new(
                    "deploiement-echec",
                    Severity::Error,
                    alias.clone(),
                    detail,
                )]
            },
            result,
        })
    }
}

/// Pipeline de lecture `applications-lecture` : applications déployables (ressources de `ressources.yaml`) avec la valeur courante lue
/// dans Coolify, les liens Coolify et GitHub. Remplace l'ancienne route `GET /api/applications` ; l'historique des changements de
/// version se lit dans la recherche de tâches (`GET /api/tasks?pipeline=deploiement-application`).
pub struct ReadApplicationsPipeline {
    /// Absent quand `ressources.yaml` manque ou est invalide : la lecture réussit alors avec `actif: false` et la raison.
    pub service: Option<Arc<DeploymentService>>,
    /// Pourquoi le service de déploiement est absent (affiché sur la page Applications).
    pub problem: Option<String>,
    /// Paire Coolify (majuscules) → adresse de l'interface, pour le lien vers la ressource.
    pub coolify_urls: std::collections::BTreeMap<String, String>,
}

#[async_trait]
impl Pipeline for ReadApplicationsPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: READ_APPLICATIONS.into(),
            title: "Lecture des applications".into(),
            description: "Lit les applications déployables et la version courante de chacune dans Coolify. Lecture seule, ouverte au rôle lecteur."
                .into(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }

    fn open_to_viewers(&self) -> bool {
        true
    }

    fn concurrency_key(&self, _params: &Value) -> String {
        crate::pipelines::parallel_key(READ_APPLICATIONS)
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(service) = &self.service else {
            let reason = self.problem.clone().unwrap_or_else(|| {
                "ressources.yaml est absent du dépôt cloud-infra lu par ce service".into()
            });
            return Ok(Report {
                summary: "aucune application : volet inactif".into(),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"actif": false, "raison": reason, "applications": []}),
            });
        };
        let timer = ctx.begin_step("Lecture de Coolify");
        let apps = service.applications().await;
        let unreadable = apps.iter().filter(|a| a.erreur.is_some()).count();
        let list: Vec<Value> = apps
            .iter()
            .map(|a| {
                let depots: Vec<Value> = a
                    .depots
                    .iter()
                    .map(|d| json!({"nom": d, "url": format!("https://github.com/{d}")}))
                    .collect();
                let mut v = json!(a);
                v["depots"] = json!(depots);
                v["coolify_url"] = json!(self.coolify_urls.get(&a.coolify));
                v
            })
            .collect();
        ctx.end_step(
            timer,
            StepOutcome::ok(format!(
                "{} application(s), {unreadable} illisible(s)",
                list.len()
            )),
        );
        Ok(Report {
            summary: format!("{} application(s) lue(s)", list.len()),
            steps: ctx.steps.lock().unwrap().clone(),
            findings: vec![],
            result: json!({"actif": true, "applications": list}),
        })
    }
}
