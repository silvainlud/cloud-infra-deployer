//! Pipelines de la page Applications : lecture (`applications-lecture`) et déblocage d'une ressource (`deblocage-ressource`). Le changement
//! de version d'une application est la pipeline `deploiement` (voir `github_pipelines`), la même que celle des workflows GitHub.

use super::service::DeploymentService;
use crate::pipelines::{validate_inputs, Pipeline, RunContext, StepOutcome};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::deploy::DeployStatus;
use deployer_domain::{InputSpec, PipelineSpec, Report};
use serde_json::{json, Value};
use std::sync::Arc;

pub const READ_APPLICATIONS: &str = "applications-lecture";

/// Pipeline de lecture `applications-lecture` : applications déployables (ressources de `ressources.yaml`) avec la valeur courante lue
/// dans Coolify, les liens Coolify et GitHub. Remplace l'ancienne route `GET /api/applications` ; l'historique des changements de
/// version se lit dans la recherche de tâches (`GET /api/tasks?pipeline=deploiement`).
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

    /// Seule entrée admise : `alias_autorises` (liste de chaînes), posée par le serveur selon les droits de l'appelant ; elle ne peut
    /// que restreindre la lecture.
    fn admit(
        &self,
        _claims: Option<&deployer_domain::deploy::Claims>,
        params: &Value,
    ) -> Result<Value, crate::TaskError> {
        let mut rest = params.clone();
        let allowed = rest
            .as_object_mut()
            .and_then(|o| o.remove("alias_autorises"));
        let mut ok = validate_inputs(&[], &rest).map_err(crate::TaskError::Invalid)?;
        if let Some(list) = allowed {
            if !list
                .as_array()
                .is_some_and(|a| a.iter().all(Value::is_string))
            {
                return Err(crate::TaskError::Invalid(vec![
                    "alias_autorises : liste de chaînes attendue".into(),
                ]));
            }
            if ok.is_null() {
                ok = json!({});
            }
            ok["alias_autorises"] = list;
        }
        Ok(ok)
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
        let mut apps = service.applications().await;
        // Droits par périmètre : l'admission fixe la liste des alias que l'utilisateur peut lire ; le résultat enregistré ne contient
        // que ceux-là (jamais une application hors de sa portée, même dans l'historique des exécutions).
        if let Some(allowed) = ctx
            .params()
            .get("alias_autorises")
            .and_then(Value::as_array)
        {
            let allowed: std::collections::BTreeSet<&str> =
                allowed.iter().filter_map(Value::as_str).collect();
            apps.retain(|a| allowed.contains(a.alias.as_str()));
        }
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

pub const UNLOCK: &str = "deblocage-ressource";

/// Débloque une ressource : libère le verrou « un déploiement est déjà en cours » et marque la tâche qui le détient comme interrompue
/// manuellement. Tracée comme toute tâche (qui, quand, ce qui a été libéré).
pub struct UnlockPipeline {
    pub service: Arc<DeploymentService>,
}

#[async_trait]
impl Pipeline for UnlockPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: UNLOCK.into(),
            title: "Débloquer une ressource".into(),
            description: "Libère le verrou de déploiement d'une ressource restée bloquée (« un déploiement est déjà en cours ») : la tâche qui le détient est marquée interrompue manuellement. Réservée aux opérateurs."
                .into(),
            launchable: true,
            read_only: false,
            inputs: vec![InputSpec::new(
                "ressource",
                "string",
                true,
                "Alias de la ressource dans ressources.yaml.",
            )],
        }
    }

    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let ok = validate_inputs(&self.spec().inputs, params)?;
        let alias = ok
            .get("ressource")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if !self.service.knows(&alias) {
            return Err(vec![format!("ressource inconnue : {alias}")]);
        }
        Ok(json!({ "ressource": alias }))
    }

    fn concurrency_key(&self, params: &Value) -> String {
        format!(
            "{UNLOCK}:{}",
            params
                .get("ressource")
                .and_then(Value::as_str)
                .unwrap_or("")
        )
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let alias = ctx
            .params()
            .get("ressource")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let actor = ctx.actor();
        let timer = ctx.begin_step("Verrou");
        let Some(holder) = self.service.lock_holder(&alias) else {
            ctx.end_step(
                timer,
                StepOutcome::ok("aucun verrou posé : rien à débloquer"),
            );
            return Ok(Report {
                summary: format!("{alias} : aucun verrou à libérer"),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"ressource": alias, "debloque": false}),
            });
        };
        let held_by = if holder.run_id.is_empty() {
            format!("déploiement {}", holder.id)
        } else {
            format!("tâche {} (déploiement {})", holder.run_id, holder.id)
        };
        ctx.info(
            "Verrou",
            format!(
                "verrou de {alias} tenu par {held_by}, lancé par {} à {}",
                holder.actor,
                holder.started_at.format("%Y-%m-%d %H:%M:%S UTC")
            ),
        );
        let cause = format!("interrompue manuellement par {actor} (déblocage de {alias})");
        let task_interrupted = if holder.run_id.is_empty() || holder.run_id == ctx.run_id() {
            false
        } else {
            ctx.interrupt_run(&holder.run_id, &cause).await
        };
        if task_interrupted {
            ctx.info(
                "Verrou",
                format!("tâche {} interrompue manuellement", holder.run_id),
            );
        }
        let released = self.service.release_resource(
            &alias,
            DeployStatus::Cancelled,
            &format!("débloqué manuellement par {actor}"),
        );
        ctx.end_step(
            timer,
            StepOutcome::ok(format!(
                "verrou libéré ({held_by}){}",
                if task_interrupted {
                    ", tâche interrompue"
                } else {
                    ""
                }
            )),
        );
        Ok(Report {
            summary: format!("{alias} débloquée : {held_by}"),
            steps: ctx.steps.lock().unwrap().clone(),
            findings: vec![],
            result: json!({
                "ressource": alias,
                "debloque": true,
                "deploiement": holder.id,
                "tache": holder.run_id,
                "tache_interrompue": task_interrupted,
                "depuis": holder.started_at,
                "liberes": released.len(),
            }),
        })
    }
}
