use super::ChangeSource;
use crate::confirmations::{
    Proposal, ProposeError, ProposedPullRequest, PublishError, PublisherStatus,
    PullRequestPublisher,
};
use crate::{AppError, Clock};
use deployer_domain::confirmations::unified_diff;
use serde::Serialize;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize)]
pub struct SourceTracking {
    pub id: &'static str,
    pub libelle: &'static str,
    pub nombre: usize,
    pub erreur: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileDiffView {
    pub fichier: String,
    pub source: &'static str,
    pub diff: String,
}

/// Suivi d'un brouillon (celui d'une seule page : liaisons `.coolify.yaml` ou confirmations).
#[derive(Debug, Clone, Serialize)]
pub struct Tracking {
    pub sources: Vec<SourceTracking>,
    pub total: usize,
    /// Diff global de la pull request qui serait créée.
    pub apercu: Vec<FileDiffView>,
    pub publication: PublisherStatus,
    /// Dernière pull request proposée par une des sources.
    pub derniere_pr: Option<String>,
    /// Pourquoi « Proposer » est impossible maintenant (aucun changement, source obsolète, conflit, jeton absent), s'il l'est.
    pub blocage: Option<String>,
}

/// Identité d'un brouillon : préfixe de branche, nom dans les titres, message quand il est vide.
#[derive(Debug, Clone, Copy)]
pub struct Portee {
    pub branche: &'static str,
    pub titre: &'static str,
    pub vide: &'static str,
}

pub struct ComplianceService {
    portee: Portee,
    sources: Vec<Arc<dyn ChangeSource>>,
    publisher: Arc<dyn PullRequestPublisher>,
    clock: Arc<dyn Clock>,
}

struct Gathered {
    tracking: Tracking,
    proposal_parts: Vec<(usize, &'static str, super::Pending)>,
}

impl ComplianceService {
    pub fn new(
        portee: Portee,
        sources: Vec<Arc<dyn ChangeSource>>,
        publisher: Arc<dyn PullRequestPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            portee,
            sources,
            publisher,
            clock,
        }
    }

    async fn gather(&self) -> Result<Gathered, AppError> {
        let mut tracking = Tracking {
            sources: vec![],
            total: 0,
            apercu: vec![],
            publication: self.publisher.status(),
            derniere_pr: None,
            blocage: None,
        };
        let mut parts = vec![];
        let mut last: Option<(chrono::DateTime<chrono::Utc>, String)> = None;
        let mut seen: std::collections::BTreeMap<String, &'static str> = Default::default();
        let mut conflict = None;
        for (i, s) in self.sources.iter().enumerate() {
            let p = s.pending().await?;
            if let Some(l) = s.last_pr().await? {
                if last.as_ref().is_none_or(|x| l.0 > x.0) {
                    last = Some(l);
                }
            }
            let usable = p.erreur.is_none();
            tracking.sources.push(SourceTracking {
                id: s.id(),
                libelle: s.libelle(),
                nombre: p.nombre,
                erreur: p.erreur.clone(),
            });
            if usable {
                tracking.total += p.nombre;
                for c in &p.changes {
                    if let Some(other) = seen.insert(c.path.clone(), s.id()) {
                        conflict = Some(format!("{} est modifié par « {other} » et par « {} » : traitez l'une des deux sources d'abord", c.path, s.id()));
                    }
                    tracking.apercu.push(FileDiffView {
                        fichier: c.path.clone(),
                        source: s.id(),
                        diff: unified_diff(&c.path, &c.before, &c.after),
                    });
                }
            }
            parts.push((i, s.libelle(), p));
        }
        tracking.derniere_pr = last.map(|l| l.1);
        tracking.blocage = if !tracking.publication.disponible {
            tracking.publication.raison.clone()
        } else if let Some(c) = conflict {
            Some(c)
        } else if let Some(e) = tracking.sources.iter().find_map(|s| s.erreur.clone()) {
            Some(e)
        } else if tracking.total == 0 {
            Some(self.portee.vide.into())
        } else {
            None
        };
        Ok(Gathered {
            tracking,
            proposal_parts: parts,
        })
    }

    pub async fn tracking(&self) -> Result<Tracking, AppError> {
        Ok(self.gather().await?.tracking)
    }

    /// Une pull request pour les sources de ce brouillon seulement (branche `<portée>/…`, un commit).
    pub async fn propose(&self, by: &str) -> Result<ProposedPullRequest, ProposeError> {
        let g = self.gather().await?;
        if let Some(b) = g.tracking.blocage {
            return Err(ProposeError::Refused(b));
        }
        let now = self.clock.now();
        let mut changes = vec![];
        let mut body = format!(
            "Pull request « {} » proposée depuis le deployer par {by}.\n",
            self.portee.titre
        );
        let mut resume = vec![];
        for (_, libelle, p) in &g.proposal_parts {
            if p.nombre == 0 {
                continue;
            }
            body.push_str(&format!("\n## {libelle}\n\n{}\n", p.notes.trim_end()));
            resume.push(format!("{libelle} {}", p.nombre));
            changes.extend(p.changes.clone());
        }
        let proposal = Proposal {
            branch: format!("{}/{}", self.portee.branche, now.format("%Y%m%d-%H%M%S")),
            title: format!(
                "{} : {} changement{} ({})",
                self.portee.titre,
                g.tracking.total,
                if g.tracking.total > 1 { "s" } else { "" },
                resume.join(", ")
            ),
            body,
            commit_message: format!(
                "chore: {} cloud-infra ({})",
                self.portee.titre.to_lowercase(),
                resume.join(", ")
            ),
            changes,
        };
        let pr = self
            .publisher
            .propose(&proposal)
            .await
            .map_err(|e| match e {
                PublishError::Unavailable(m) | PublishError::Diverged(m) => {
                    ProposeError::Refused(m)
                }
                PublishError::Remote(m) => ProposeError::Remote(m),
            })?;
        for (i, _, p) in &g.proposal_parts {
            if p.nombre > 0 {
                self.sources[*i].mark_proposed(&p.ids, &pr.url).await?;
            }
        }
        Ok(pr)
    }
}
