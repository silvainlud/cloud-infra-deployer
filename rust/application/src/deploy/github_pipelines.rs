//! Tâches soumises par les workflows GitHub (`POST /api/tasks` sur le port exposé à GitHub, jeton OIDC) : déployer une ressource
//! (la pipeline `deploiement` est aussi celle de la page Applications), revenir en arrière, synchroniser les sauvegardes, la configuration Traefik, le compose du proxy Traefik et les crons.
//!
//! Chaque action est une pipeline. L'admission (`Pipeline::admit`) refuse avant toute exécution ce que la liste blanche ne permet
//! pas (403, sans dire pourquoi) et ce qui dépasse la limite de débit (429) ; l'exécution lance l'opération du gestionnaire
//! correspondant puis la suit jusqu'à sa fin, avec traces et rapport. Le workflow relit `GET /api/tasks/{id}/result` : le résultat
//! est le document que rendaient les anciennes routes `GET /v1/…/{id}` (états, cibles, rapport).

use super::ports::{AuditEntry, RequestMeta};
use super::resume::follow_after_restart;
use super::service::{Created, Demand, DeployError, DeploymentService};
use crate::backups::{BackupManager, LaunchError, SyncRequest as BackupsRequest};
use crate::crons::{CronsLaunch, CronsManager, CronsRequest};
use crate::pipelines::{validate_inputs, Audience, Pipeline, RunContext, StepOutcome};
use crate::runs::TaskError;
use crate::task_pipelines::refusal;
use crate::traefik::{ProxyRequest, SyncRequest as TraefikSync, TraefikError, TraefikManager};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::deploy::{authorize_crons, Claims, DeployStatus};
use deployer_domain::{Finding, InputSpec, PipelineSpec, Report, Resume, Run, Severity};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

pub const DEPLOY: &str = "deploiement";
pub const ROLLBACK: &str = "deploiement-retour-arriere";
pub const BACKUPS_SYNC: &str = "sauvegardes-synchronisation";
pub const TRAEFIK_SYNC: &str = "traefik-synchronisation";
pub const TRAEFIK_RESTORE: &str = "traefik-restauration";
pub const TRAEFIK_PROXY: &str = "traefik-proxy";
pub const CRONS_SYNC: &str = "crons-synchronisation";

/// Taille maximale des entrées d'un déploiement (l'ancien corps de `POST /v1/deployments`).
const MAX_DEPLOY: usize = 8 << 10;
/// Un plan de sauvegardes ou un lot Traefik de 256 Kio encodé en base64.
const MAX_LARGE: usize = 512 << 10;
/// Un plan de crons (200 au plus).
const MAX_CRONS: usize = 64 << 10;
/// Échecs consécutifs de lecture de Coolify tolérés pendant le suivi avant d'abandonner.
const MAX_READ_FAILURES: u32 = 5;
const POLL: Duration = Duration::from_secs(2);

/// Journal d'audit et limitation de débit partagés avec le service de déploiement.
#[derive(Clone)]
pub struct Gate {
    service: Arc<DeploymentService>,
}

impl Gate {
    pub fn new(service: Arc<DeploymentService>) -> Self {
        Self { service }
    }

    pub fn meta() -> RequestMeta {
        RequestMeta {
            method: "POST",
            path: "/api/tasks".into(),
        }
    }

    fn audit(
        &self,
        cl: &Claims,
        scope: &str,
        decision: &'static str,
        code: u16,
        detail: &str,
        extra: Vec<(&'static str, String)>,
    ) {
        self.service.journal().audit(&AuditEntry {
            method: "POST",
            path: "/api/tasks".into(),
            alias: scope.into(),
            variable: String::new(),
            decision,
            code,
            detail: detail.into(),
            claims: Some(cl.clone()),
            extra,
        });
    }

    /// Refus de droits : la raison reste dans le journal, le demandeur ne reçoit que « non autorisé ».
    fn deny(&self, cl: &Claims, scope: &str, why: &str) -> TaskError {
        self.audit(cl, scope, "refus", 403, why, vec![]);
        TaskError::Forbidden("non autorisé".into())
    }

    fn limit(&self, cl: &Claims, scope: &str) -> Result<(), TaskError> {
        self.service
            .rate_limit(&cl.repository, scope)
            .map_err(|retry| {
                self.audit(cl, scope, "refus", 429, "limite de débit", vec![]);
                TaskError::RateLimited(retry)
            })
    }
}

fn claims_of(c: Option<&Claims>) -> Result<&Claims, TaskError> {
    c.ok_or_else(|| TaskError::Forbidden("jeton GitHub requis".into()))
}

fn too_large(params: &Value, max: usize) -> Result<(), TaskError> {
    let n = serde_json::to_vec(params).map_or(0, |b| b.len());
    if n > max {
        return Err(TaskError::Invalid(vec![format!(
            "entrées trop volumineuses ({n} octets, limite {max})"
        )]));
    }
    Ok(())
}

/// Échec d'un cas d'usage de déploiement avant l'exécution : le statut devient celui de la tâche.
fn admission_error(e: DeployError) -> TaskError {
    match e {
        DeployError::Forbidden | DeployError::InvalidToken => {
            TaskError::Forbidden("non autorisé".into())
        }
        DeployError::RateLimited(r) => TaskError::RateLimited(r),
        DeployError::BadRequest => TaskError::Invalid(vec![
            "entrées invalides : ressource, valeur et cle_idempotence (1 à 128 caractères parmi lettres, chiffres et . _ : -) sont requises"
                .into(),
        ]),
        DeployError::ValueRejected(m) => TaskError::Invalid(vec![m]),
        DeployError::Conflict(m) | DeployError::Locked { message: m, .. } => {
            TaskError::Forbidden(m)
        }
        DeployError::NotFound => TaskError::Forbidden("déploiement introuvable".into()),
        DeployError::KeysUnavailable | DeployError::CoolifyUnavailable(_) => {
            TaskError::Store("service indisponible".into())
        }
    }
}

/// Code, statut HTTP historique et message d'un refus rencontré pendant l'exécution.
fn deploy_refusal(e: DeployError) -> (&'static str, u16, String) {
    match e {
        DeployError::Locked { message, .. } => ("deja_en_cours", 409, message),
        DeployError::Conflict(m) => ("conflit", 409, m),
        DeployError::ValueRejected(m) => ("valeur_refusee", 422, m),
        DeployError::NotFound => ("introuvable", 404, "déploiement introuvable".into()),
        DeployError::CoolifyUnavailable(m) => ("coolify_indisponible", 502, m),
        DeployError::Forbidden => ("non_autorise", 403, "non autorisé".into()),
        DeployError::BadRequest => (
            "requete_invalide",
            400,
            "corps JSON invalide ou champ manquant".into(),
        ),
        DeployError::RateLimited(_) => ("trop_de_requetes", 429, "limite de débit atteinte".into()),
        DeployError::InvalidToken => ("jeton_invalide", 401, "jeton absent ou invalide".into()),
        DeployError::KeysUnavailable => (
            "service_indisponible",
            503,
            "vérification du jeton momentanément indisponible".into(),
        ),
    }
}

/// Suit un déploiement Coolify jusqu'à son état final et en rend l'enregistrement. Les échecs de lecture de Coolify sont tolérés
/// quelques fois de suite (Coolify peut redémarrer pendant un déploiement), puis le suivi est abandonné.
async fn follow_to_end(
    ctx: &RunContext,
    service: &DeploymentService,
    id: &str,
    poll: Duration,
) -> Result<(deployer_domain::deploy::Record, Option<String>), AppError> {
    let (mut seen, mut failures) = (0usize, 0u32);
    loop {
        match service.follow(id).await {
            Ok(rec) => {
                failures = 0;
                for ev in rec.events.iter().skip(seen) {
                    ctx.log(ev.level, &ev.step, ev.message.clone());
                }
                seen = rec.events.len();
                if rec.is_final() {
                    return Ok((rec, None));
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
                    let Some(rec) = service.record(id) else {
                        return Err(AppError::Other(
                            "enregistrement du déploiement disparu".into(),
                        ));
                    };
                    return Ok((rec, Some(e.summary())));
                }
            }
        }
        tokio::time::sleep(poll).await;
    }
}

/// Rapport d'un déploiement suivi jusqu'au bout : le résultat reprend la vue que lisait `GET /v1/deployments/{id}`.
fn deployment_report(
    ctx: &RunContext,
    service: &DeploymentService,
    rec: &deployer_domain::deploy::Record,
    lost: Option<String>,
    verb: &str,
) -> Report {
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
    let mut result = json!(service.view_of(rec));
    result["deploiement_id"] = json!(rec.id);
    result["valeur"] = json!(rec.value);
    result["ancienne_valeur"] = json!(rec.previous_known.then(|| rec.previous_value.clone()));
    result["deploiement_coolify"] = json!(rec.deploy_uuid);
    result["revision"] = json!(rec.commit);
    Report {
        summary: if succeeded {
            format!("{} : {verb} en {}", rec.alias, rec.value)
        } else {
            format!("{} : {verb} en {} : {detail}", rec.alias, rec.value)
        },
        steps: ctx.steps.lock().unwrap().clone(),
        findings: if succeeded {
            vec![]
        } else {
            vec![Finding::new(
                "deploiement-echec",
                Severity::Error,
                rec.alias.clone(),
                detail,
            )]
        },
        result,
    }
}

fn created_id(c: &Created) -> Option<String> {
    serde_json::from_str::<Value>(&c.json)
        .ok()?
        .get("id")?
        .as_str()
        .map(str::to_string)
}

// ---- déploiement ----

/// Déploie une ressource : écrit la variable déclarée, déclenche Coolify et suit le déploiement jusqu'à la santé.
pub struct DeployPipeline {
    pub gate: Gate,
    pub poll: Duration,
}

impl DeployPipeline {
    pub fn new(service: Arc<DeploymentService>) -> Self {
        Self {
            gate: Gate::new(service),
            poll: POLL,
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new("ressource", "string", true, "Alias de la ressource dans ressources.yaml."),
            InputSpec::new("valeur", "string", true, "Nouvelle valeur de la variable déclarée pour la ressource (le nom de la variable n'est pas une entrée)."),
            InputSpec::new("cle_idempotence", "string", false, "Workflows GitHub : obligatoire (1 à 128 caractères : lettres, chiffres, . _ : -) ; une même clé avec les mêmes entrées rejoue le déploiement déjà demandé. Interface : refusée."),
            InputSpec::new("rollback", "boolean", false, "Workflows GitHub : mémoriser l'ancienne valeur pour permettre un retour arrière (la variable doit l'autoriser). Interface : refusée."),
        ]
    }

    /// Déploiement demandé par un opérateur de l'interface (aucun jeton GitHub) : même verrou par ressource, même suivi, même rapport.
    async fn execute_manual(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let text = |k: &str| {
            ctx.params()
                .get(k)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string()
        };
        let (alias, value) = (text("ressource"), text("valeur"));
        let timer = ctx.begin_step("Déclenchement");
        let id = match self
            .gate
            .service
            .start_manual_with(&alias, &value, &ctx.actor(), Some(ctx))
            .await
        {
            Ok(id) => {
                ctx.end_step(
                    timer,
                    StepOutcome::ok(format!("variable écrite, déploiement lancé ({id})")),
                );
                id
            }
            Err(e) => {
                let (code, status, message) = match e {
                    DeployError::Conflict(m) | DeployError::Locked { message: m, .. } => {
                        ("deja_en_cours", 409, m)
                    }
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
        self.follow_and_report(ctx, &id).await
    }

    /// Suit le déploiement `id` jusqu'à son état final et en dresse le rapport.
    async fn follow_and_report(&self, ctx: &RunContext, id: &str) -> Result<Report, AppError> {
        let timer = ctx.begin_step("Suivi du déploiement");
        let (rec, lost) = follow_to_end(ctx, &self.gate.service, id, self.poll).await?;
        let ok = lost.is_none() && rec.status == DeployStatus::Done;
        ctx.end_step(
            timer,
            if ok {
                StepOutcome::ok(format!(
                    "terminé : état Coolify « {} », santé « {} »",
                    rec.coolify_state, rec.health
                ))
            } else {
                StepOutcome::failed(format!("{:?}", rec.status))
            },
        );
        Ok(deployment_report(
            ctx,
            &self.gate.service,
            &rec,
            lost,
            "déployée",
        ))
    }
}

#[async_trait]
impl Pipeline for DeployPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: DEPLOY.into(),
            title: "Déploiement d'une application".into(),
            description: "Met à jour la variable d'une ressource Coolify de ressources.yaml, déclenche le déploiement et le suit jusqu'à la santé. Lancée depuis la page Applications (rôle opérateur) ou par un workflow GitHub autorisé pour la ressource (dépôt, ref, environnement, workflow)."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn audience(&self) -> Audience {
        Audience::Both
    }

    /// Entrées d'un déploiement lancé depuis l'interface : alias connu, valeur conforme au motif, rien de propre aux workflows.
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let ok = validate_inputs(&Self::inputs(), params)?;
        let get = |k: &str| ok.get(k).and_then(Value::as_str).unwrap_or("").trim();
        let (alias, value) = (get("ressource"), get("valeur"));
        if ok.get("cle_idempotence").is_some() || ok.get("rollback").is_some() {
            return Err(vec![
                "cle_idempotence et rollback ne s'appliquent qu'aux workflows GitHub".into(),
            ]);
        }
        if value.is_empty() {
            return Err(vec!["valeur : ne peut pas être vide".into()]);
        }
        self.gate
            .service
            .check_manual(alias, value)
            .map_err(|m| vec![m])?;
        Ok(json!({"ressource": alias, "valeur": value}))
    }

    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let Some(_) = claims else {
            return self.validate(params).map_err(TaskError::Invalid);
        };
        let cl = claims_of(claims)?;
        let ok = validate_inputs(&Self::inputs(), params).map_err(TaskError::Invalid)?;
        too_large(&ok, MAX_DEPLOY)?;
        let bytes = serde_json::to_vec(&ok).unwrap_or_default();
        self.gate
            .service
            .admit_create(&Gate::meta(), cl, Some(&bytes))
            .map_err(admission_error)?;
        Ok(ok)
    }

    fn concurrency_key(&self, params: &Value) -> String {
        format!(
            "{DEPLOY}:{}",
            params
                .get("ressource")
                .and_then(Value::as_str)
                .unwrap_or("")
        )
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(cl) = ctx.claims().cloned() else {
            return self.execute_manual(ctx).await;
        };
        let d: Demand = serde_json::from_value(ctx.params().clone())
            .map_err(|e| AppError::Other(format!("entrées illisibles : {e}")))?;
        ctx.info(
            "Demande",
            format!(
                "déploiement de {} demandé par {} depuis {}@{} (environnement {})",
                d.ressource, cl.actor, cl.repository, cl.git_ref, cl.environment
            ),
        );
        let timer = ctx.begin_step("Déclenchement");
        let created = match self
            .gate
            .service
            .create_admitted(&Gate::meta(), &cl, &d, Some(ctx))
            .await
        {
            Ok(c) => c,
            Err(e) => {
                let (code, status, message) = deploy_refusal(e);
                ctx.end_step(timer, StepOutcome::failed(message.clone()));
                return Ok(refusal(ctx, code, status, message));
            }
        };
        let Some(id) = created_id(&created) else {
            ctx.end_step(timer, StepOutcome::failed("réponse sans identifiant"));
            return Err(AppError::Other("déploiement lancé sans identifiant".into()));
        };
        ctx.end_step(
            timer,
            StepOutcome::ok(if created.replay {
                format!("rejeu idempotent : déploiement {id} déjà demandé")
            } else {
                format!("variable écrite, déploiement lancé ({id})")
            }),
        );

        self.follow_and_report(ctx, &id).await
    }

    fn on_finished(&self, run: &Run) {
        self.gate.service.release_for_finished_run(run);
    }

    async fn resume(&self, ctx: &RunContext, point: &Resume) -> Result<Report, AppError> {
        ctx.ensure_step(
            "Déclenchement",
            "variable écrite, déploiement Coolify déclenché ; le service s'est arrêté pour être remplacé",
        );
        let timer = ctx.begin_step("Reprise après redéploiement");
        let (rec, lost) = follow_after_restart(&self.gate.service, ctx, point, self.poll).await?;
        let ok = lost.is_none() && rec.status == DeployStatus::Done;
        ctx.end_step(
            timer,
            if ok {
                StepOutcome::ok(format!(
                    "nouvelle version en ligne : état Coolify « {} », santé « {} »",
                    rec.coolify_state, rec.health
                ))
            } else {
                StepOutcome::failed(format!("{:?}", rec.status))
            },
        );
        Ok(deployment_report(
            ctx,
            &self.gate.service,
            &rec,
            lost,
            "déployée",
        ))
    }
}

/// Retour arrière : rétablit l'ancienne valeur mémorisée par un déploiement et suit le nouveau déploiement.
pub struct RollbackPipeline {
    pub gate: Gate,
    pub poll: Duration,
}

impl RollbackPipeline {
    pub fn new(service: Arc<DeploymentService>) -> Self {
        Self {
            gate: Gate::new(service),
            poll: POLL,
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![InputSpec::new(
            "id",
            "string",
            true,
            "Identifiant du déploiement à annuler (`deploiement_id` du résultat de la tâche `deploiement`).",
        )]
    }
}

#[async_trait]
impl Pipeline for RollbackPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: ROLLBACK.into(),
            title: "Retour arrière d'un déploiement (workflow GitHub)".into(),
            description: "Rétablit l'ancienne valeur de la variable d'un déploiement demandé par le même dépôt, redéploie et suit le résultat. Les migrations de données ne sont pas annulées."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn audience(&self) -> Audience {
        Audience::Github
    }

    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let cl = claims_of(claims)?;
        let ok = validate_inputs(&Self::inputs(), params).map_err(TaskError::Invalid)?;
        let id = ok.get("id").and_then(Value::as_str).unwrap_or("");
        self.gate
            .service
            .admit_rollback(&Gate::meta(), cl, id)
            .map_err(admission_error)?;
        Ok(ok)
    }

    fn concurrency_key(&self, params: &Value) -> String {
        format!(
            "{ROLLBACK}:{}",
            params.get("id").and_then(Value::as_str).unwrap_or("")
        )
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(cl) = ctx.claims().cloned() else {
            return Ok(refusal(ctx, "non_autorise", 403, "non autorisé".into()));
        };
        let id = ctx
            .params()
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let timer = ctx.begin_step("Déclenchement");
        let created = match self
            .gate
            .service
            .rollback_with(&Gate::meta(), &cl, &id, Some(ctx))
            .await
        {
            Ok(c) => c,
            Err(e) => {
                let (code, status, message) = deploy_refusal(e);
                ctx.end_step(timer, StepOutcome::failed(message.clone()));
                return Ok(refusal(ctx, code, status, message));
            }
        };
        let Some(child) = created_id(&created) else {
            ctx.end_step(timer, StepOutcome::failed("réponse sans identifiant"));
            return Err(AppError::Other("retour arrière sans identifiant".into()));
        };
        ctx.end_step(
            timer,
            StepOutcome::ok(format!("retour arrière lancé ({child})")),
        );
        let timer = ctx.begin_step("Suivi du déploiement");
        let (rec, lost) = follow_to_end(ctx, &self.gate.service, &child, self.poll).await?;
        let ok = lost.is_none() && rec.status == DeployStatus::Done;
        ctx.end_step(
            timer,
            if ok {
                StepOutcome::ok("ancienne valeur rétablie")
            } else {
                StepOutcome::failed(format!("{:?}", rec.status))
            },
        );
        Ok(deployment_report(
            ctx,
            &self.gate.service,
            &rec,
            lost,
            "rétablie",
        ))
    }

    fn on_finished(&self, run: &Run) {
        self.gate.service.release_for_finished_run(run);
    }

    async fn resume(&self, ctx: &RunContext, point: &Resume) -> Result<Report, AppError> {
        ctx.ensure_step(
            "Déclenchement",
            "variable écrite, déploiement Coolify déclenché ; le service s'est arrêté pour être remplacé",
        );
        let timer = ctx.begin_step("Reprise après redéploiement");
        let (rec, lost) = follow_after_restart(&self.gate.service, ctx, point, self.poll).await?;
        let ok = lost.is_none() && rec.status == DeployStatus::Done;
        ctx.end_step(
            timer,
            if ok {
                StepOutcome::ok(format!(
                    "ancienne valeur rétablie : état Coolify « {} », santé « {} »",
                    rec.coolify_state, rec.health
                ))
            } else {
                StepOutcome::failed(format!("{:?}", rec.status))
            },
        );
        Ok(deployment_report(
            ctx,
            &self.gate.service,
            &rec,
            lost,
            "rétablie",
        ))
    }
}

// ---- opérations des gestionnaires (sauvegardes, Traefik, crons) ----

/// Attend la fin d'une opération de gestionnaire (états `reussi` ou `echec`) en la relisant ; trace chaque changement d'état.
async fn await_operation(
    ctx: &RunContext,
    step: &str,
    poll: Duration,
    mut read: impl FnMut() -> Option<Value>,
) -> Result<Value, AppError> {
    let mut last = String::new();
    loop {
        let Some(op) = read() else {
            return Err(AppError::Other("opération disparue".into()));
        };
        let state = op["etat"].as_str().unwrap_or("").to_string();
        if state != last {
            ctx.info(step, format!("état : {state}"));
            last = state.clone();
        }
        if state != "en_cours" && !state.is_empty() {
            return Ok(op);
        }
        tokio::time::sleep(poll).await;
    }
}

/// Premier motif d'échec d'une opération : message global, sinon première cible en échec.
fn operation_error(op: &Value) -> String {
    if let Some(e) = op["erreur"].as_str().filter(|e| !e.is_empty()) {
        return e.to_string();
    }
    op["cibles"]
        .as_object()
        .and_then(|t| {
            t.iter().find_map(|(name, v)| {
                (v["etat"].as_str() == Some("echec"))
                    .then(|| format!("cible {name} : {}", v["erreur"].as_str().unwrap_or("échec")))
            })
        })
        .unwrap_or_else(|| "l'opération a échoué (voir le résultat)".into())
}

fn operation_report(ctx: &RunContext, what: &str, op: Value, result: Value) -> Report {
    let failed = op["etat"].as_str() == Some("echec");
    let steps = ctx.steps.lock().unwrap().clone();
    if failed {
        let why = operation_error(&op);
        return Report {
            summary: format!("{what} : échec : {why}"),
            steps,
            findings: vec![Finding::new("operation-echec", Severity::Error, "", why)],
            result,
        };
    }
    Report {
        summary: format!(
            "{what} : {}",
            if op["dry_run"].as_bool() == Some(true) {
                "simulation terminée"
            } else {
                "terminée"
            }
        ),
        steps,
        findings: vec![],
        result,
    }
}

fn str_of(params: &Value, key: &str) -> String {
    params
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string()
}

// ---- sauvegardes ----

/// Synchronise Databasus, Zerobyte et Healthchecks sur le plan résolu envoyé par l'action `sauvegardes`.
pub struct BackupsPlanPipeline {
    pub gate: Gate,
    pub manager: Arc<BackupManager>,
    pub poll: Duration,
}

impl BackupsPlanPipeline {
    pub fn new(service: Arc<DeploymentService>, manager: Arc<BackupManager>) -> Self {
        Self {
            gate: Gate::new(service),
            manager,
            poll: POLL,
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new(
                "commit",
                "string",
                false,
                "Révision du dépôt qui a produit le plan (traces et rapport).",
            ),
            InputSpec::new(
                "dry_run",
                "boolean",
                false,
                "Simulation (aucune écriture) ; absent = simulation.",
            ),
            InputSpec::new(
                "supprimer_orphelins",
                "boolean",
                false,
                "Supprimer les éléments gérés qui ne sont plus dans le plan.",
            ),
            InputSpec::new(
                "plan",
                "object",
                true,
                "Plan résolu de jobs.yaml (version, sha256, jobs…), revalidé champ par champ.",
            ),
        ]
    }
}

#[async_trait]
impl Pipeline for BackupsPlanPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: BACKUPS_SYNC.into(),
            title: "Synchronisation des sauvegardes (workflow GitHub)".into(),
            description: "Aligne Databasus, Zerobyte et Healthchecks sur le plan résolu de jobs.yaml envoyé par l'action. Simulation par défaut ; réservée aux workflows du bloc `sauvegardes` de ressources.yaml."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn audience(&self) -> Audience {
        Audience::Github
    }

    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let cl = claims_of(claims)?;
        if let Err(d) = self.manager.config().authorize(cl) {
            return Err(self.gate.deny(cl, "sauvegardes", &d.0));
        }
        self.gate.limit(cl, "sauvegardes")?;
        let ok = validate_inputs(&Self::inputs(), params).map_err(TaskError::Invalid)?;
        too_large(&ok, MAX_LARGE)?;
        if serde_json::from_value::<BackupsRequest>(ok.clone()).is_err() {
            return Err(TaskError::Invalid(vec!["plan : structure invalide".into()]));
        }
        Ok(ok)
    }

    fn stored_params(&self, params: &Value) -> Value {
        let plan = &params["plan"];
        json!({
            "commit": params["commit"],
            "dry_run": params["dry_run"],
            "supprimer_orphelins": params["supprimer_orphelins"],
            "plan": {
                "jobs": plan["jobs"].as_array().map_or(0, Vec::len),
                "sha256": plan["sha256"],
            },
        })
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(cl) = ctx.claims().cloned() else {
            return Ok(refusal(ctx, "non_autorise", 403, "non autorisé".into()));
        };
        let req: BackupsRequest = serde_json::from_value(ctx.params().clone())
            .map_err(|e| AppError::Other(format!("entrées illisibles : {e}")))?;
        let (commit, jobs, sha) = (
            req.commit.clone(),
            req.plan.as_ref().map_or(0, |p| p.jobs.len()),
            req.plan
                .as_ref()
                .map(|p| p.sha256.clone())
                .unwrap_or_default(),
        );
        let timer = ctx.begin_step("Lancement");
        let op = match self.manager.launch(req) {
            Ok(op) => op,
            Err(e) => {
                let (code, status, msg) = match e {
                    LaunchError::Busy(active) => (
                        "conflit",
                        409,
                        format!("une synchronisation est déjà en cours ({active})"),
                    ),
                    LaunchError::BadRequest(m) => ("requete_invalide", 400, m),
                };
                self.gate
                    .audit(&cl, "sauvegardes", "refus", status, &msg, vec![]);
                ctx.end_step(timer, StepOutcome::failed(msg.clone()));
                return Ok(refusal(ctx, code, status, msg));
            }
        };
        self.gate.audit(
            &cl,
            "sauvegardes",
            "accepte",
            202,
            "synchronisation",
            vec![
                ("id", op.id.clone()),
                ("commit", commit),
                ("dry_run", op.dry_run.to_string()),
                ("jobs", jobs.to_string()),
                ("jobs_sha256", sha),
            ],
        );
        ctx.end_step(
            timer,
            StepOutcome::ok(format!("opération {} lancée", op.id)),
        );
        let timer = ctx.begin_step("Synchronisation");
        let done = await_operation(ctx, "Synchronisation", self.poll, || {
            self.manager.get(&op.id).map(|o| json!(o))
        })
        .await?;
        let failed = done["etat"].as_str() == Some("echec");
        ctx.end_step(
            timer,
            if failed {
                StepOutcome::failed(operation_error(&done))
            } else {
                StepOutcome::ok("synchronisation terminée")
            },
        );
        Ok(operation_report(ctx, "sauvegardes", done.clone(), done))
    }
}

// ---- Traefik ----

fn traefik_refusal(e: &TraefikError) -> (&'static str, u16, String) {
    match e {
        TraefikError::Busy(a) => (
            "conflit",
            409,
            format!("une opération est déjà en cours ({a})"),
        ),
        TraefikError::BadRequest(m) => ("requete_invalide", 400, m.clone()),
        TraefikError::Internal(m) => {
            tracing::error!(erreur = %m, "❌ opération Traefik");
            ("erreur_interne", 500, "erreur interne".into())
        }
    }
}

fn traefik_gate(
    gate: &Gate,
    manager: &TraefikManager,
    cl: &Claims,
    proxy: bool,
) -> Result<(), TaskError> {
    let scope = if proxy { "traefik-proxy" } else { "traefik" };
    let verdict = if proxy {
        manager.config().authorize_proxy(cl)
    } else {
        manager.config().authorize(cl)
    };
    if let Err(d) = verdict {
        return Err(gate.deny(cl, scope, &d.0));
    }
    gate.limit(cl, scope)
}

/// Suit une opération Traefik jusqu'à sa fin et en fait le rapport ; le résultat est le document de l'opération.
async fn finish_traefik(
    ctx: &RunContext,
    manager: &Arc<TraefikManager>,
    poll: Duration,
    id: &str,
    what: &str,
) -> Result<Report, AppError> {
    let timer = ctx.begin_step("Exécution");
    let done = await_operation(ctx, "Exécution", poll, || {
        manager.get(id).map(|o| json!(o))
    })
    .await?;
    let failed = done["etat"].as_str() == Some("echec");
    ctx.end_step(
        timer,
        if failed {
            StepOutcome::failed(operation_error(&done))
        } else {
            StepOutcome::ok("opération terminée")
        },
    );
    Ok(operation_report(ctx, what, done.clone(), done))
}

/// Pose les fichiers dynamiques de Traefik sur les serveurs (service Coolify éphémère, sauvegarde préalable, historique).
pub struct TraefikSyncPipeline {
    pub gate: Gate,
    pub manager: Arc<TraefikManager>,
    pub poll: Duration,
}

impl TraefikSyncPipeline {
    pub fn new(service: Arc<DeploymentService>, manager: Arc<TraefikManager>) -> Self {
        Self {
            gate: Gate::new(service),
            manager,
            poll: POLL,
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new("commit", "string", false, "Révision du dépôt qui a produit les fichiers."),
            InputSpec::new("cibles", "object", true, "Un lot par serveur : {\"<cible>\": {\"fichiers\": {\"<nom>.yml\": \"<contenu en base64>\"}}} (32 fichiers, 64 Kio chacun, 256 Kio au total ; clés privées refusées)."),
        ]
    }
}

#[async_trait]
impl Pipeline for TraefikSyncPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: TRAEFIK_SYNC.into(),
            title: "Synchronisation Traefik (workflow GitHub)".into(),
            description: "Pose les fichiers de configuration dynamique de Traefik sur les serveurs Coolify, avec sauvegarde préalable et historique. Une seule opération Traefik à la fois ; réservée aux workflows de traefik.yaml."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn audience(&self) -> Audience {
        Audience::Github
    }

    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let cl = claims_of(claims)?;
        traefik_gate(&self.gate, &self.manager, cl, false)?;
        let ok = validate_inputs(&Self::inputs(), params).map_err(TaskError::Invalid)?;
        too_large(&ok, MAX_LARGE)?;
        if let Err(e) = serde_json::from_value::<TraefikSync>(ok.clone()) {
            return Err(TaskError::Invalid(vec![format!("cibles : {e}")]));
        }
        Ok(ok)
    }

    fn concurrency_key(&self, _params: &Value) -> String {
        // Verrou global de Traefik : synchronisation, restauration et proxy s'excluent.
        "traefik".into()
    }

    fn stored_params(&self, params: &Value) -> Value {
        let cibles: Vec<Value> = params["cibles"]
            .as_object()
            .map(|c| {
                c.iter()
                    .map(|(n, v)| {
                        json!({"cible": n, "fichiers": v["fichiers"].as_object().map_or(0, |f| f.len())})
                    })
                    .collect()
            })
            .unwrap_or_default();
        json!({"commit": params["commit"], "cibles": cibles})
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(cl) = ctx.claims().cloned() else {
            return Ok(refusal(ctx, "non_autorise", 403, "non autorisé".into()));
        };
        let req: TraefikSync = serde_json::from_value(ctx.params().clone())
            .map_err(|e| AppError::Other(format!("entrées illisibles : {e}")))?;
        let commit = req.commit.clone();
        let timer = ctx.begin_step("Lancement");
        let (op, replay) = match self.manager.synchronize(req) {
            Ok(r) => r,
            Err(e) => {
                let (code, status, msg) = traefik_refusal(&e);
                self.gate
                    .audit(&cl, "traefik", "refus", status, &msg, vec![]);
                ctx.end_step(timer, StepOutcome::failed(msg.clone()));
                return Ok(refusal(ctx, code, status, msg));
            }
        };
        self.gate.audit(
            &cl,
            "traefik",
            "accepte",
            if replay { 200 } else { 202 },
            "synchronisation",
            vec![("id", op.id.clone()), ("commit", commit)],
        );
        ctx.end_step(
            timer,
            StepOutcome::ok(if replay {
                format!("rejeu : opération {} déjà connue", op.id)
            } else {
                format!("opération {} lancée", op.id)
            }),
        );
        finish_traefik(
            ctx,
            &self.manager,
            self.poll,
            &op.id,
            "synchronisation Traefik",
        )
        .await
    }
}

/// Restaure une entrée de l'historique Traefik d'une cible.
pub struct TraefikRestorePipeline {
    pub gate: Gate,
    pub manager: Arc<TraefikManager>,
    pub poll: Duration,
}

impl TraefikRestorePipeline {
    pub fn new(service: Arc<DeploymentService>, manager: Arc<TraefikManager>) -> Self {
        Self {
            gate: Gate::new(service),
            manager,
            poll: POLL,
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new("cible", "string", true, "Cible (serveur) déclarée dans traefik.yaml."),
            InputSpec::new("entree", "string", true, "Entrée de l'historique à restaurer (nom relevé dans le résultat d'une synchronisation)."),
        ]
    }
}

#[async_trait]
impl Pipeline for TraefikRestorePipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: TRAEFIK_RESTORE.into(),
            title: "Restauration Traefik (workflow GitHub)".into(),
            description: "Restaure une entrée de l'historique de la configuration dynamique d'une cible Traefik. Partage le verrou des opérations Traefik."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn audience(&self) -> Audience {
        Audience::Github
    }

    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let cl = claims_of(claims)?;
        traefik_gate(&self.gate, &self.manager, cl, false)?;
        let ok = validate_inputs(&Self::inputs(), params).map_err(TaskError::Invalid)?;
        let (t, e) = (str_of(&ok, "cible"), str_of(&ok, "entree"));
        if t.is_empty() || e.is_empty() {
            return Err(TaskError::Invalid(vec![
                "cible et entree ne peuvent pas être vides".into(),
            ]));
        }
        Ok(ok)
    }

    fn concurrency_key(&self, _params: &Value) -> String {
        "traefik".into()
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(cl) = ctx.claims().cloned() else {
            return Ok(refusal(ctx, "non_autorise", 403, "non autorisé".into()));
        };
        let (target, entry) = (
            str_of(ctx.params(), "cible"),
            str_of(ctx.params(), "entree"),
        );
        let timer = ctx.begin_step("Lancement");
        let op = match self.manager.restore(&target, &entry) {
            Ok(op) => op,
            Err(e) => {
                let (code, status, msg) = traefik_refusal(&e);
                self.gate
                    .audit(&cl, "traefik", "refus", status, &msg, vec![]);
                ctx.end_step(timer, StepOutcome::failed(msg.clone()));
                return Ok(refusal(ctx, code, status, msg));
            }
        };
        self.gate.audit(
            &cl,
            "traefik",
            "accepte",
            202,
            "restauration",
            vec![("id", op.id.clone()), ("cible", target), ("entree", entry)],
        );
        ctx.end_step(
            timer,
            StepOutcome::ok(format!("opération {} lancée", op.id)),
        );
        finish_traefik(
            ctx,
            &self.manager,
            self.poll,
            &op.id,
            "restauration Traefik",
        )
        .await
    }
}

/// Remplace le compose du conteneur Traefik lui-même (le « proxy » Traefik, pas un proxy HTTP) avec contrôle de santé et retour
/// arrière automatique.
pub struct TraefikProxyPipeline {
    pub gate: Gate,
    pub manager: Arc<TraefikManager>,
    pub poll: Duration,
}

impl TraefikProxyPipeline {
    pub fn new(service: Arc<DeploymentService>, manager: Arc<TraefikManager>) -> Self {
        Self {
            gate: Gate::new(service),
            manager,
            poll: POLL,
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new(
                "commit",
                "string",
                false,
                "Révision du dépôt qui a produit les compose.",
            ),
            InputSpec::new(
                "configurations",
                "object",
                true,
                "Un compose complet par cible : {\"<cible>\": \"<contenu du compose>\"}.",
            ),
        ]
    }
}

#[async_trait]
impl Pipeline for TraefikProxyPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: TRAEFIK_PROXY.into(),
            title: "Mise à jour du conteneur Traefik (workflow GitHub)".into(),
            description: "Remplace le compose du conteneur Traefik (le reverse proxy) sur chaque cible, vérifie sa santé et revient en arrière si elle échoue. Ce n'est pas un proxy HTTP : c'est une exécution. Réservée au volet proxy de traefik.yaml."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn audience(&self) -> Audience {
        Audience::Github
    }

    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let cl = claims_of(claims)?;
        traefik_gate(&self.gate, &self.manager, cl, true)?;
        let ok = validate_inputs(&Self::inputs(), params).map_err(TaskError::Invalid)?;
        too_large(&ok, MAX_LARGE)?;
        if let Err(e) = serde_json::from_value::<ProxyRequest>(ok.clone()) {
            return Err(TaskError::Invalid(vec![format!("configurations : {e}")]));
        }
        Ok(ok)
    }

    fn concurrency_key(&self, _params: &Value) -> String {
        "traefik".into()
    }

    fn stored_params(&self, params: &Value) -> Value {
        let cibles: Vec<&String> = params["configurations"]
            .as_object()
            .map(|c| c.keys().collect())
            .unwrap_or_default();
        json!({"commit": params["commit"], "cibles": cibles})
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(cl) = ctx.claims().cloned() else {
            return Ok(refusal(ctx, "non_autorise", 403, "non autorisé".into()));
        };
        let req: ProxyRequest = serde_json::from_value(ctx.params().clone())
            .map_err(|e| AppError::Other(format!("entrées illisibles : {e}")))?;
        let commit = req.commit.clone();
        let timer = ctx.begin_step("Lancement");
        let op = match self.manager.update_proxy(req) {
            Ok(op) => op,
            Err(e) => {
                let (code, status, msg) = traefik_refusal(&e);
                self.gate
                    .audit(&cl, "traefik-proxy", "refus", status, &msg, vec![]);
                ctx.end_step(timer, StepOutcome::failed(msg.clone()));
                return Ok(refusal(ctx, code, status, msg));
            }
        };
        self.gate.audit(
            &cl,
            "traefik-proxy",
            "accepte",
            202,
            "mise à jour du proxy",
            vec![("id", op.id.clone()), ("commit", commit)],
        );
        ctx.end_step(
            timer,
            StepOutcome::ok(format!("opération {} lancée", op.id)),
        );
        finish_traefik(
            ctx,
            &self.manager,
            self.poll,
            &op.id,
            "mise à jour du conteneur Traefik",
        )
        .await
    }
}

// ---- crons ----

/// Synchronise les crons d'une ressource (`crons.yaml`) avec les checks Healthchecks de son projet.
pub struct CronsPipeline {
    pub gate: Gate,
    pub manager: Arc<CronsManager>,
    pub poll: Duration,
}

impl CronsPipeline {
    pub fn new(service: Arc<DeploymentService>, manager: Arc<CronsManager>) -> Self {
        Self {
            gate: Gate::new(service),
            manager,
            poll: POLL,
        }
    }

    fn inputs() -> Vec<InputSpec> {
        vec![
            InputSpec::new("commit", "string", false, "Révision du dépôt qui a produit le plan."),
            InputSpec::new("dry_run", "boolean", false, "Simulation (aucune écriture) ; absent = simulation."),
            InputSpec::new("supprimer_orphelins", "boolean", false, "Supprimer les checks gérés absents du plan ; absent = vrai (le fichier poussé fait foi)."),
            InputSpec::new("plan", "object", true, "Plan de crons (version, ressource, crons[], sha256), revalidé champ par champ."),
        ]
    }
}

#[async_trait]
impl Pipeline for CronsPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: CRONS_SYNC.into(),
            title: "Synchronisation des crons (workflow GitHub)".into(),
            description: "Crée, met à jour et purge les checks Healthchecks d'une ressource d'après son plan de crons, et rend les URL de ping au seul dépôt appelant. Simulation par défaut ; une synchronisation à la fois par ressource."
                .into(),
            launchable: true,
            read_only: false,
            inputs: Self::inputs(),
        }
    }

    fn audience(&self) -> Audience {
        Audience::Github
    }

    fn admit(&self, claims: Option<&Claims>, params: &Value) -> Result<Value, TaskError> {
        let cl = claims_of(claims)?;
        let ok = validate_inputs(&Self::inputs(), params).map_err(TaskError::Invalid)?;
        too_large(&ok, MAX_CRONS)?;
        let alias = ok["plan"]["ressource"].as_str().unwrap_or("").to_string();
        if alias.is_empty() {
            return Err(TaskError::Invalid(vec![
                "plan.ressource : alias de la ressource requis".into(),
            ]));
        }
        if let Err(d) = authorize_crons(self.manager.resources(), cl, &alias) {
            return Err(self.gate.deny(cl, &alias, &d.0));
        }
        self.gate.limit(cl, &format!("crons:{alias}"))?;
        if serde_json::from_value::<CronsRequest>(ok.clone()).is_err() {
            return Err(TaskError::Invalid(vec!["plan : structure invalide".into()]));
        }
        Ok(ok)
    }

    fn concurrency_key(&self, params: &Value) -> String {
        format!(
            "{CRONS_SYNC}:{}",
            params["plan"]["ressource"].as_str().unwrap_or("")
        )
    }

    fn stored_params(&self, params: &Value) -> Value {
        let plan = &params["plan"];
        json!({
            "commit": params["commit"],
            "dry_run": params["dry_run"],
            "supprimer_orphelins": params["supprimer_orphelins"],
            "plan": {
                "ressource": plan["ressource"],
                "crons": plan["crons"].as_array().map_or(0, Vec::len),
                "sha256": plan["sha256"],
            },
        })
    }

    fn result_for_caller(&self, run: &Run, claims: &Claims) -> Option<Value> {
        // Les URL de ping ne sont jamais enregistrées avec la tâche : le dépôt qui l'a lancée les relit dans le gestionnaire.
        let id = run.report.as_ref()?.result["operation"]
            .as_str()?
            .to_string();
        self.manager
            .get(&id, &claims.repository)
            .map(|op| json!(op))
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let Some(cl) = ctx.claims().cloned() else {
            return Ok(refusal(ctx, "non_autorise", 403, "non autorisé".into()));
        };
        let req: CronsRequest = serde_json::from_value(ctx.params().clone())
            .map_err(|e| AppError::Other(format!("entrées illisibles : {e}")))?;
        let (alias, commit, count, sha) = match &req.plan {
            Some(p) => (
                p.resource.clone(),
                req.commit.clone(),
                p.crons.len(),
                p.sha256.clone(),
            ),
            None => (String::new(), String::new(), 0, String::new()),
        };
        let timer = ctx.begin_step("Lancement");
        let op = match self.manager.launch(&cl.repository, req) {
            Ok(op) => op,
            Err(e) => {
                let (code, status, msg) = match e {
                    CronsLaunch::Busy(a) => (
                        "conflit",
                        409,
                        format!("une synchronisation est déjà en cours pour cette ressource ({a})"),
                    ),
                    CronsLaunch::BadRequest(m) => ("requete_invalide", 400, m),
                };
                self.gate.audit(&cl, &alias, "refus", status, &msg, vec![]);
                ctx.end_step(timer, StepOutcome::failed(msg.clone()));
                return Ok(refusal(ctx, code, status, msg));
            }
        };
        // L'audit ne porte ni URL de ping ni contenu du plan : alias, nombre de crons, empreinte.
        self.gate.audit(
            &cl,
            &alias,
            "accepte",
            202,
            "synchronisation des crons",
            vec![
                ("id", op.id.clone()),
                ("commit", commit),
                ("dry_run", op.dry_run.to_string()),
                ("crons", count.to_string()),
                ("plan_sha256", sha),
            ],
        );
        ctx.end_step(
            timer,
            StepOutcome::ok(format!("opération {} lancée", op.id)),
        );
        let timer = ctx.begin_step("Synchronisation");
        let done = await_operation(ctx, "Synchronisation", self.poll, || {
            self.manager.get(&op.id, &cl.repository).map(|o| json!(o))
        })
        .await?;
        let failed = done["etat"].as_str() == Some("echec");
        ctx.end_step(
            timer,
            if failed {
                StepOutcome::failed(operation_error(&done))
            } else {
                StepOutcome::ok("synchronisation terminée")
            },
        );
        // Résultat enregistré : sans les URL de ping (propres au dépôt appelant, relues par `result_for_caller`).
        let mut report = done["rapport"].clone();
        if let Some(els) = report["elements"].as_array_mut() {
            for e in els {
                if let Some(o) = e.as_object_mut() {
                    o.remove("url_ping");
                }
            }
        }
        // Le rapport (éléments, avertissements, échecs) sert à la page Crons, qui lit l'historique dans les tâches.
        let safe = json!({
            "operation": op.id,
            "etat": done["etat"],
            "dry_run": done["dry_run"],
            "ressource": done["ressource"],
            "commit": done["commit"],
            "erreur": done["erreur"],
            "rapport": report,
        });
        Ok(operation_report(ctx, "crons", done, safe))
    }
}
