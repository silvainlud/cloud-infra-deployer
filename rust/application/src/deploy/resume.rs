//! Reprise d'un redéploiement du deployer par lui-même.
//!
//! Déployer la ressource Coolify qui porte ce service arrête ce processus avant que la tâche ne conclue. La tâche a posé un point de
//! reprise dans la base avant de déclencher Coolify (`DeploymentService::launch`) : au démarrage de la nouvelle version, la tâche est
//! remise en exécution (`RunService::resume_pending`) et suit ce qui reste à suivre ici : la version annoncée par `/healthz` est-elle
//! celle qu'on attendait, et que dit Coolify du déploiement ? La tâche se termine alors en succès ou en échec, avec ses traces.

use super::service::DeploymentService;
use crate::pipelines::RunContext;
use crate::AppError;
use deployer_domain::deploy::{DeployStatus, Record};
use deployer_domain::{Level, Resume};
use std::time::Duration;

/// Échecs consécutifs de lecture de Coolify tolérés pendant la reprise avant d'abandonner le suivi.
const MAX_READ_FAILURES: u32 = 5;
/// Attente maximale d'un déploiement dont l'identifiant Coolify n'a jamais été enregistré (arrêt entre le déclenchement et l'écriture).
const UNTRACKED_WAIT_S: i64 = 180;

/// `v1.2.3` et `1.2.3` désignent la même version.
fn normalize(v: &str) -> &str {
    let v = v.trim();
    v.strip_prefix(['v', 'V']).unwrap_or(v)
}

/// Suit jusqu'à sa fin le déploiement dont le service a été interrompu par son propre redéploiement. Renvoie l'enregistrement final et,
/// si le suivi de Coolify est abandonné (illisible), la raison. Le déploiement est réussi seulement si Coolify le dit terminé **et** si
/// ce processus est bien la version attendue (`/healthz`).
pub async fn follow_after_restart(
    service: &DeploymentService,
    ctx: &RunContext,
    point: &Resume,
    poll: Duration,
) -> Result<(Record, Option<String>), AppError> {
    let Some(identity) = service.identity() else {
        return Err(AppError::Other(
            "reprise impossible : ce service ne connaît pas sa propre ressource".into(),
        ));
    };
    let id = point.deployment_id.as_str();
    let Some(first) = service.record(id) else {
        return Err(AppError::Other(format!(
            "reprise impossible : le déploiement {id} n'est plus dans l'état conservé"
        )));
    };
    let expected = normalize(&point.expected_version).to_string();
    let running = normalize(&identity.version).to_string();
    ctx.info(
        "Reprise",
        format!(
            "service redémarré en version « {running} » ; version attendue « {expected} » ; déploiement Coolify {}",
            if first.deploy_uuid.is_empty() {
                "inconnu (arrêt avant son enregistrement)".to_string()
            } else {
                first.deploy_uuid.clone()
            }
        ),
    );
    let (mut failures, mut last_probe) = (0u32, String::new());
    loop {
        let now = ctx.clock.now();
        // 1. ce processus : la version du binaire et la réponse de son propre /healthz.
        let ready = match identity.probe.healthz_version().await {
            Ok(v) if normalize(&v) == expected && running == expected => {
                note(
                    ctx,
                    &mut last_probe,
                    format!("/healthz annonce « {v} » : version attendue"),
                );
                true
            }
            Ok(v) => {
                note(
                    ctx,
                    &mut last_probe,
                    format!("/healthz annonce « {v} », version attendue « {expected} »"),
                );
                false
            }
            Err(e) => {
                note(
                    ctx,
                    &mut last_probe,
                    format!("/healthz ne répond pas encore : {e}"),
                );
                false
            }
        };
        // 2. Coolify : état du déploiement (sans identifiant, l'enregistrement tel qu'il est).
        let tracked = service
            .record(id)
            .is_some_and(|r| !r.deploy_uuid.is_empty());
        let observed = if tracked {
            service.follow(id).await.map_err(|e| e.summary())
        } else {
            service
                .record(id)
                .ok_or_else(|| "enregistrement disparu".into())
        };
        match observed {
            Ok(rec) => {
                failures = 0;
                for ev in &rec.events {
                    if !ctx.has_trace(&ev.step, &ev.message) {
                        ctx.log(ev.level, &ev.step, ev.message.clone());
                    }
                }
                if rec.is_final() {
                    if rec.status == DeployStatus::Done && !ready {
                        let why = format!(
                            "déploiement Coolify terminé, mais le service tourne en version « {running} » au lieu de « {expected} »"
                        );
                        return Ok((
                            service.conclude_record(id, DeployStatus::Failed, &why),
                            None,
                        ));
                    }
                    return Ok((rec, None));
                }
                if !tracked && ready {
                    // Aucun déploiement Coolify à suivre, mais la version attendue répond : c'est fait.
                    ctx.warn(
                        "Reprise",
                        "déploiement Coolify non suivi (identifiant perdu), la version attendue répond",
                    );
                    return Ok((service.conclude_record(id, DeployStatus::Done, ""), None));
                }
                if !tracked && (now - rec.started_at).num_seconds() > UNTRACKED_WAIT_S {
                    let why = format!(
                        "aucun déploiement Coolify enregistré et la version attendue « {expected} » ne répond pas (version en cours « {running} »)"
                    );
                    return Ok((
                        service.conclude_record(id, DeployStatus::Failed, &why),
                        None,
                    ));
                }
            }
            Err(summary) => {
                failures += 1;
                ctx.warn(
                    "Reprise",
                    format!("lecture de Coolify impossible ({failures}/{MAX_READ_FAILURES}) : {summary}"),
                );
                if failures >= MAX_READ_FAILURES {
                    let Some(rec) = service.record(id) else {
                        return Err(AppError::Other(
                            "enregistrement du déploiement disparu".into(),
                        ));
                    };
                    return Ok((rec, Some(summary)));
                }
            }
        }
        if now >= point.deadline {
            let why = format!(
                "délai de reprise dépassé : service en version « {running} », version attendue « {expected} »"
            );
            ctx.log(Level::Error, "Reprise", why.clone());
            return Ok((
                service.conclude_record(id, DeployStatus::TimedOut, &why),
                None,
            ));
        }
        tokio::time::sleep(poll).await;
    }
}

/// Trace un changement de la réponse de la sonde (pas une ligne par tour de boucle).
fn note(ctx: &RunContext, last: &mut String, message: String) {
    if *last != message {
        ctx.info("Reprise", message.clone());
        *last = message;
    }
}
