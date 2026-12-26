use super::service::{KeycloakService, LienError};
use crate::pipelines::{parallel_key, Pipeline, RunContext, StepOutcome};
use crate::task_pipelines::refusal;
use crate::AppError;
use async_trait::async_trait;
use deployer_domain::keycloak::{realm_valide, PIPELINE_LECTURE, PIPELINE_LIEN};
use deployer_domain::{Finding, InputSpec, PipelineSpec, Report, Severity};
use serde_json::{json, Value};
use std::sync::Arc;

/// Inventaire en lecture seule : clients de chaque realm couvert, classés. Ouverte au rôle lecteur. **Interface uniquement** (audience
/// par défaut) : le routeur exposé à GitHub ne la lance jamais.
pub struct KeycloakReadPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakReadPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_LECTURE.into(),
            title: "Lecture des clients Keycloak".into(),
            description: "Lit les clients de chaque realm couvert et les classe (système, géré, non lié, à examiner). Lecture seule, depuis l'interface uniquement.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![],
        }
    }
    fn open_to_viewers(&self) -> bool {
        true
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        parallel_key(PIPELINE_LECTURE)
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let r = ctx
            .step_with("Lecture de Keycloak", async {
                match self.service.inventaire().await {
                    Ok(inv) => {
                        let n: usize = inv.realms.iter().map(|r| r.clients.len()).sum();
                        let ko = inv.realms.iter().filter(|r| r.erreur.is_some()).count();
                        let detail = format!(
                            "{} realm(s), {n} client(s), {ko} realm(s) illisible(s)",
                            inv.realms.len()
                        );
                        let o = if ko > 0 && n == 0 {
                            StepOutcome::failed(detail)
                        } else {
                            StepOutcome::ok(detail)
                        };
                        Ok((Ok(inv), o))
                    }
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        let steps = ctx.steps.lock().unwrap().clone();
        Ok(match r {
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
            Ok(inv) => {
                let mut findings: Vec<Finding> = inv
                    .problemes
                    .iter()
                    .map(|p| {
                        Finding::new("keycloak-configuration", Severity::Warning, "", p.clone())
                    })
                    .collect();
                for r in &inv.realms {
                    if let Some(e) = &r.erreur {
                        findings.push(Finding::new(
                            "keycloak-realm-illisible",
                            Severity::Error,
                            r.realm.clone(),
                            e.clone(),
                        ));
                    }
                }
                let n: usize = inv.realms.iter().map(|r| r.clients.len()).sum();
                Report {
                    summary: format!("{n} client(s) lu(s) dans {} realm(s)", inv.realms.len()),
                    steps,
                    findings,
                    result: json!({"mode": self.service.mode, "inventaire": inv}),
                }
            }
        })
    }
}

/// Prépare le changement du dépôt qui lie un client non lié à une ressource : **aucune écriture** (ni base, ni Keycloak, ni dépôt).
/// Le résultat (fichier cible, entrée, contenu, diff) est à proposer en pull request. Réservée à l'opérateur Keycloak (contrôlé à
/// l'admission web).
pub struct KeycloakLinkPipeline {
    pub service: Arc<KeycloakService>,
}

#[async_trait]
impl Pipeline for KeycloakLinkPipeline {
    fn spec(&self) -> PipelineSpec {
        PipelineSpec {
            id: PIPELINE_LIEN.into(),
            title: "Préparer le lien d'un client Keycloak à une ressource".into(),
            description: "Prépare l'ajout du client (mode observe) au keycloak.yaml de la stack : fichier cible, contenu et diff. Rien n'est écrit : ni Keycloak, ni la base, ni le dépôt ; un client système, géré ou à examiner est refusé.".into(),
            launchable: true,
            read_only: true,
            inputs: vec![
                InputSpec::new("realm", "string", true, "Realm du client."),
                InputSpec::new("client_id", "string", true, "clientId Keycloak."),
                InputSpec::new("ressource", "string", true, "Ressource du catalogue (ex. project/bield)."),
            ],
        }
    }
    fn concurrency_key(&self, _p: &Value) -> String {
        "keycloak".into()
    }
    fn validate(&self, params: &Value) -> Result<Value, Vec<String>> {
        let v = crate::pipelines::validate_inputs(&self.spec().inputs, params)?;
        let mut pb = vec![];
        let champ = |n: &str| v.get(n).and_then(Value::as_str).unwrap_or("");
        if !realm_valide(champ("realm")) {
            pb.push("realm : nom non admis".into());
        }
        for n in ["client_id", "ressource"] {
            let s = champ(n);
            if s.is_empty() || s.len() > 200 || s.chars().any(|c| c.is_control()) {
                pb.push(format!("{n} : valeur non admise"));
            }
        }
        if pb.is_empty() {
            Ok(v)
        } else {
            Err(pb)
        }
    }
    async fn execute(&self, ctx: &RunContext) -> Result<Report, AppError> {
        let p = ctx.params().clone();
        let champ = |n: &str| p.get(n).and_then(Value::as_str).unwrap_or("").to_string();
        let (realm, client_id, ressource) =
            (champ("realm"), champ("client_id"), champ("ressource"));
        let r: Result<_, LienError> = ctx
            .step_with("Préparation du lien", async {
                match self
                    .service
                    .preparer_lien(&realm, &client_id, &ressource)
                    .await
                {
                    Ok(l) => {
                        let d = format!("{realm}/{client_id} → {}", l.fichier);
                        Ok((Ok(l), StepOutcome::ok(d)))
                    }
                    Err(e) => Ok((Err(e.clone()), StepOutcome::failed(e.to_string()))),
                }
            })
            .await?;
        Ok(match r {
            Ok(l) => Report {
                summary: format!(
                    "{}/{} : changement prêt dans {}",
                    l.realm, l.client_id, l.fichier
                ),
                steps: ctx.steps.lock().unwrap().clone(),
                findings: vec![],
                result: json!({"lien": l}),
            },
            Err(e) => refusal(ctx, e.code(), e.status(), e.to_string()),
        })
    }
}
