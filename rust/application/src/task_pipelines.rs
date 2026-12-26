//! Pipelines des actions d'exécution de l'interface autres que les vérifications et les sauvegardes : synchroniser le clone lu,
//! proposer la pull request des confirmations, proposer la pull request des liens Coolify. Elles passent toutes par `POST /api/tasks`
//! (traces, rapport, résultat) ; seules les actions d'édition de l'interface (décision, brouillon) restent directes.
//!
//! Un refus attendu (rien à proposer, jeton absent, GitHub injoignable) n'est pas une panne du service : le run échoue avec un constat
//! d'erreur et `report.result.erreur = {code, statut, message}`, que les routes historiques traduisent en réponse HTTP.

use crate::compliance::ComplianceService;
use crate::confirmations::{ConfirmationService, ProposeError};
use crate::depot::DepotService;
use crate::pipelines::{Pipeline, RunContext, StepOutcome};
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::{Finding, PipelineSpec, Report, Severity};
use serde_json::{json, Value};
use std::sync::Arc;

pub const DEPOT_SYNC: &str = "depot-synchronisation";
pub const CONFIRMATIONS_PR: &str = "confirmations-pull-request";
pub const COMPLIANCE_PR: &str = "liens-coolify-pull-request";

/// Rapport d'un refus attendu : le run échoue (constat d'erreur) et le résultat porte le code HTTP historique.
pub(crate) fn refusal(ctx: &RunContext, code: &str, status: u16, message: String) -> Report {
    let steps = ctx.steps.lock().unwrap().clone();
    Report {
        summary: format!("refusé : {message}"),
        steps,
        findings: vec![Finding::new(
            &code.replace('_', "-"),
            Severity::Error,
            "",
            message.clone(),
        )],
        result: json!({"erreur": {"code": code, "statut": status, "message": message}}),
    }
}

fn proposed(ctx: &RunContext, pr: &crate::confirmations::ProposedPullRequest) -> Report {
    let steps = ctx.steps.lock().unwrap().clone();
    Report {
        summary: format!("pull request #{} créée : {}", pr.number, pr.url),
        steps,
        findings: vec![],
        result: json!({"url": pr.url, "numero": pr.number, "branche": pr.branch}),
    }
}

/// Mappe l'échec d'une proposition vers le rapport (ou propage une vraie panne).
fn propose_outcome(
    ctx: &RunContext,
    r: Result<crate::confirmations::ProposedPullRequest, ProposeError>,
) -> Result<Report, AppError> {
    match r {
        Ok(pr) => Ok(proposed(ctx, &pr)),
        Err(ProposeError::Refused(m)) => Ok(refusal(ctx, "proposition_impossible", 409, m)),
        Err(ProposeError::Remote(m)) => Ok(refusal(ctx, "github_indisponible", 502, m)),
        Err(ProposeError::App(e)) => Err(e),
    }
}

/// Synchronise le clone cloud-infra lu par le service (voir `DepotService::sync_now`).
pub struct DepotSyncPipeline {
    pub depot: Arc<DepotService>,
}

#[async_trait]
impl Pipeline for DepotSyncPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: DEPOT_SYNC.into(),
            title: "Synchronisation du dépôt cloud-infra".into(),
            description:
                "Met à jour le clone de cloud-infra lu par le service (lecture seule côté dépôt)."
                    .into(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let res = ctx
            .step_with("Synchronisation du clone", async {
                match self.depot.sync_now().await {
                    Ok(o) => {
                        let detail = match (&o.sha, o.changed) {
                            (Some(sha), Some(true)) => format!("clone mis à jour (révision {sha})"),
                            (Some(sha), Some(false)) => format!("déjà à jour (révision {sha})"),
                            (Some(sha), None) => format!("synchronisé (révision {sha})"),
                            (None, _) => "synchronisation déclenchée".into(),
                        };
                        Ok((Ok(o), StepOutcome::ok(detail)))
                    }
                    Err(m) => Ok((Err(m.clone()), StepOutcome::failed(m))),
                }
            })
            .await?;
        let steps = ctx.steps.lock().unwrap().clone();
        Ok(match res {
            Ok(o) => Report {
                summary: "clone cloud-infra synchronisé".into(),
                steps,
                findings: vec![],
                result: json!({"sha": o.sha, "modifie": o.changed}),
            },
            Err(m) => refusal(ctx, "synchronisation_impossible", 409, m),
        })
    }
}

/// Propose les décisions « à confirmer » du brouillon dans une pull request.
pub struct ConfirmationsPrPipeline {
    pub service: Arc<ConfirmationService>,
}

#[async_trait]
impl Pipeline for ConfirmationsPrPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: CONFIRMATIONS_PR.into(),
            title: "Pull request des confirmations".into(),
            description:
                "Propose dans une pull request les décisions du brouillon des confirmations.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![],
        }
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let by = ctx.actor();
        let r = self.service.propose(&by).await;
        ctx.step_with("Pull request des confirmations", async {
            let o = match &r {
                Ok(pr) => StepOutcome::ok(format!("pull request #{} : {}", pr.number, pr.url)),
                Err(ProposeError::Refused(m)) | Err(ProposeError::Remote(m)) => {
                    StepOutcome::failed(m.clone())
                }
                Err(ProposeError::App(e)) => StepOutcome::failed(e.to_string()),
            };
            Ok(((), o))
        })
        .await?;
        propose_outcome(ctx, r)
    }
}

/// Propose la pull request des seules liaisons `.coolify.yaml` du brouillon (celle des confirmations a sa propre pipeline).
pub struct CompliancePrPipeline {
    pub service: Arc<ComplianceService>,
}

#[async_trait]
impl Pipeline for CompliancePrPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: COMPLIANCE_PR.into(),
            title: "Pull request des liens Coolify".into(),
            description: "Propose en une pull request (branche liens-coolify/…) les liaisons .coolify.yaml du brouillon ; les confirmations ont leur propre pull request.".into(),
            launchable: true,
            read_only: false,
            inputs: vec![],
        }
    }

    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let by = ctx.actor();
        let r = self.service.propose(&by).await;
        ctx.step_with("Pull request des liens Coolify", async {
            let o = match &r {
                Ok(pr) => StepOutcome::ok(format!("pull request #{} : {}", pr.number, pr.url)),
                Err(ProposeError::Refused(m)) | Err(ProposeError::Remote(m)) => {
                    StepOutcome::failed(m.clone())
                }
                Err(ProposeError::App(e)) => StepOutcome::failed(e.to_string()),
            };
            Ok(((), o))
        })
        .await?;
        propose_outcome(ctx, r)
    }
}

/// Résultat structuré d'un run terminé, tel que lu par les routes historiques.
pub fn result_of(run: &deployer_domain::Run) -> &Value {
    static NULL: Value = Value::Null;
    run.report.as_ref().map_or(&NULL, |r| &r.result)
}
