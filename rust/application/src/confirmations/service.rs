use super::*;
use crate::{AppError, Clock};
use deployer_domain::confirmations::{
    apply_decisions, scan_file, unified_diff, Decision, Item, ItemKind,
};
use serde::Serialize;
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemState {
    EnAttente,
    Confirme,
    Infirme,
}

#[derive(Debug, Clone, Serialize)]
pub struct ItemView {
    #[serde(flatten)]
    pub item: Item,
    pub etat: ItemState,
    pub decide_par: Option<String>,
    pub decide_le: Option<chrono::DateTime<chrono::Utc>>,
    /// Pull request qui porte déjà la décision.
    pub proposee: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct DraftSummary {
    pub total: usize,
    pub confirmes: usize,
    pub infirmes: usize,
    pub en_attente: usize,
    /// Décisions du brouillon pas encore proposées.
    pub a_proposer: usize,
    /// Décisions dont l'élément a disparu du dépôt (pull request fusionnée, texte modifié) : ignorées.
    pub obsoletes: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct FileDiff {
    pub fichier: String,
    pub decisions: usize,
    pub diff: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Overview {
    pub elements: Vec<ItemView>,
    pub brouillon: DraftSummary,
    /// Aperçu de ce que la pull request changerait (décisions non encore proposées).
    pub apercu: Vec<FileDiff>,
    /// Erreur d'application du brouillon sur les fichiers lus (l'aperçu est alors vide).
    pub apercu_erreur: Option<String>,
    pub publication: PublisherStatus,
}

#[derive(Debug)]
pub enum ProposeError {
    /// Rien à proposer, ou publication impossible (jeton absent, dépôt distant divergent).
    Refused(String),
    App(AppError),
    Remote(String),
}

impl From<AppError> for ProposeError {
    fn from(e: AppError) -> Self {
        ProposeError::App(e)
    }
}

pub struct ConfirmationService {
    source: Arc<dyn ConfigSource>,
    draft: Arc<dyn DraftStore>,
    publisher: Arc<dyn PullRequestPublisher>,
    clock: Arc<dyn Clock>,
}

impl ConfirmationService {
    pub fn new(
        source: Arc<dyn ConfigSource>,
        draft: Arc<dyn DraftStore>,
        publisher: Arc<dyn PullRequestPublisher>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            source,
            draft,
            publisher,
            clock,
        }
    }

    pub fn publisher_status(&self) -> PublisherStatus {
        self.publisher.status()
    }

    async fn scan(&self) -> Result<(Vec<SourceFile>, Vec<Item>), AppError> {
        let files = self.source.files().await?;
        let items = files
            .iter()
            .flat_map(|f| scan_file(&f.path, &f.content))
            .collect();
        Ok((files, items))
    }

    pub async fn overview(&self) -> Result<Overview, AppError> {
        let (files, items) = self.scan().await?;
        let stored: BTreeMap<String, StoredDecision> = self
            .draft
            .list()?
            .into_iter()
            .map(|d| (d.item_id.clone(), d))
            .collect();
        let mut summary = DraftSummary {
            total: items.len(),
            ..Default::default()
        };
        summary.obsoletes = stored
            .keys()
            .filter(|k| !items.iter().any(|i| &i.id == *k))
            .count();
        let views: Vec<ItemView> = items
            .iter()
            .map(|item| {
                let d = stored.get(&item.id);
                match d.map(|d| d.decision) {
                    Some(Decision::Confirme) => summary.confirmes += 1,
                    Some(Decision::Infirme) => summary.infirmes += 1,
                    None => summary.en_attente += 1,
                }
                if d.is_some_and(|d| d.pr_url.is_none()) {
                    summary.a_proposer += 1;
                }
                ItemView {
                    item: item.clone(),
                    etat: match d.map(|d| d.decision) {
                        Some(Decision::Confirme) => ItemState::Confirme,
                        Some(Decision::Infirme) => ItemState::Infirme,
                        None => ItemState::EnAttente,
                    },
                    decide_par: d.map(|d| d.decided_by.clone()),
                    decide_le: d.map(|d| d.decided_at),
                    proposee: d.and_then(|d| d.pr_url.clone()),
                }
            })
            .collect();
        let (apercu, apercu_erreur) = match self.changes(&files, &items, &stored) {
            Ok(c) => (
                c.iter()
                    .map(|(ch, n)| FileDiff {
                        fichier: ch.path.clone(),
                        decisions: *n,
                        diff: unified_diff(&ch.path, &ch.before, &ch.after),
                    })
                    .collect(),
                None,
            ),
            Err(e) => (vec![], Some(e)),
        };
        Ok(Overview {
            elements: views,
            brouillon: summary,
            apercu,
            apercu_erreur,
            publication: self.publisher.status(),
        })
    }

    /// Modifications correspondant aux décisions pas encore proposées, avec le nombre de décisions par fichier.
    fn changes(
        &self,
        files: &[SourceFile],
        items: &[Item],
        stored: &BTreeMap<String, StoredDecision>,
    ) -> Result<Vec<(FileChange, usize)>, String> {
        let mut out = vec![];
        for f in files {
            let decisions: Vec<(String, Decision)> = items
                .iter()
                .filter(|i| i.file == f.path)
                .filter_map(|i| {
                    stored
                        .get(&i.id)
                        .filter(|d| d.pr_url.is_none())
                        .map(|d| (i.id.clone(), d.decision))
                })
                .collect();
            if decisions.is_empty() {
                continue;
            }
            let after =
                apply_decisions(&f.path, &f.content, &decisions).map_err(|e| e.to_string())?;
            if after != f.content {
                out.push((
                    FileChange {
                        path: f.path.clone(),
                        before: f.content.clone(),
                        after,
                    },
                    decisions.len(),
                ));
            }
        }
        Ok(out)
    }

    /// Enregistre (ou, avec `None`, retire) la décision d'un élément. Un élément absent du dépôt est refusé.
    pub async fn decide(
        &self,
        item_id: &str,
        decision: Option<Decision>,
        by: &str,
    ) -> Result<(), AppError> {
        let (_, items) = self.scan().await?;
        let item = items
            .iter()
            .find(|i| i.id == item_id)
            .ok_or_else(|| AppError::NotFound(format!("élément {item_id}")))?;
        self.draft
            .set(item_id, &item.file, decision, by, self.clock.now())
    }

    /// Modifications en attente (décisions non encore proposées), pour une pull request commune à plusieurs sources.
    pub async fn pending(&self) -> Result<crate::compliance::Pending, AppError> {
        let (files, items) = self.scan().await?;
        let stored: BTreeMap<String, StoredDecision> = self
            .draft
            .list()?
            .into_iter()
            .map(|d| (d.item_id.clone(), d))
            .collect();
        let pending: Vec<(&Item, &StoredDecision)> = items
            .iter()
            .filter_map(|i| {
                stored
                    .get(&i.id)
                    .filter(|d| d.pr_url.is_none())
                    .map(|d| (i, d))
            })
            .collect();
        let changes = match self.changes(&files, &items, &stored) {
            Ok(c) => c.into_iter().map(|(c, _)| c).collect::<Vec<_>>(),
            Err(e) => {
                return Ok(crate::compliance::Pending {
                    erreur: Some(format!("le brouillon ne s'applique plus au dépôt : {e}")),
                    ..Default::default()
                })
            }
        };
        Ok(crate::compliance::Pending {
            nombre: pending.len(),
            ids: pending.iter().map(|(i, _)| i.id.clone()).collect(),
            notes: if pending.is_empty() {
                String::new()
            } else {
                list_section(&pending)
            },
            changes,
            erreur: None,
        })
    }

    /// Dernière pull request qui porte des décisions de ce brouillon.
    pub fn last_pr(&self) -> Result<Option<(chrono::DateTime<chrono::Utc>, String)>, AppError> {
        Ok(self
            .draft
            .list()?
            .into_iter()
            .filter_map(|d| d.pr_url.map(|u| (d.decided_at, u)))
            .max_by_key(|(at, _)| *at))
    }

    /// Rattache les décisions à la pull request commune qui les propose.
    pub fn mark_proposed(&self, ids: &[String], pr_url: &str) -> Result<(), AppError> {
        self.draft.mark_proposed(ids, pr_url)
    }

    /// Propose les décisions du brouillon non encore proposées dans une pull request.
    pub async fn propose(&self, by: &str) -> Result<ProposedPullRequest, ProposeError> {
        let st = self.publisher.status();
        if !st.disponible {
            return Err(ProposeError::Refused(
                st.raison
                    .unwrap_or_else(|| "publication indisponible".into()),
            ));
        }
        let (files, items) = self.scan().await?;
        let stored: BTreeMap<String, StoredDecision> = self
            .draft
            .list()?
            .into_iter()
            .map(|d| (d.item_id.clone(), d))
            .collect();
        let changes = self.changes(&files, &items, &stored).map_err(|e| {
            ProposeError::Refused(format!("le brouillon ne s'applique plus au dépôt : {e}"))
        })?;
        if changes.is_empty() {
            return Err(ProposeError::Refused(
                "aucune décision à proposer : confirmez ou infirmez au moins un élément".into(),
            ));
        }
        let pending: Vec<(&Item, &StoredDecision)> = items
            .iter()
            .filter_map(|i| {
                stored
                    .get(&i.id)
                    .filter(|d| d.pr_url.is_none())
                    .map(|d| (i, d))
            })
            .collect();
        let now = self.clock.now();
        let proposal = Proposal {
            branch: format!("confirmations/{}", now.format("%Y%m%d-%H%M%S")),
            title: format!(
                "Confirmations : {} élément{} traité{}",
                pending.len(),
                if pending.len() > 1 { "s" } else { "" },
                if pending.len() > 1 { "s" } else { "" }
            ),
            body: body(&pending, by),
            commit_message: format!(
                "docs: confirmation de {} élément(s) à confirmer",
                pending.len()
            ),
            changes: changes.into_iter().map(|(c, _)| c).collect(),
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
        let ids: Vec<String> = pending.iter().map(|(i, _)| i.id.clone()).collect();
        self.draft.mark_proposed(&ids, &pr.url)?;
        Ok(pr)
    }
}

fn body(pending: &[(&Item, &StoredDecision)], by: &str) -> String {
    format!(
        "Pull request proposée depuis l'onglet « Confirmations » du deployer par {by}.\n\n{}",
        list_section(pending)
    )
}

/// Corps décrivant les décisions (sans l'introduction), réutilisé par la pull request de la conformité.
fn list_section(pending: &[(&Item, &StoredDecision)]) -> String {
    let mut s = String::from(
        "Confirmer retire le marqueur ; infirmer supprime le flux ou remplace la mention par « infirmé : à corriger » (à reprendre à la relecture).\n",
    );
    for (title, d) in [
        ("Confirmés", Decision::Confirme),
        ("Infirmés", Decision::Infirme),
    ] {
        let list: Vec<_> = pending.iter().filter(|(_, s)| s.decision == d).collect();
        if list.is_empty() {
            continue;
        }
        s.push_str(&format!("\n## {title}\n\n"));
        for (i, st) in list {
            let what = match i.kind {
                ItemKind::Flux => format!("flux `{}`", i.title),
                ItemKind::Mention => format!("« {} »", i.title),
            };
            s.push_str(&format!(
                "- `{}:{}` : {what} (décidé par {})\n",
                i.file, i.line, st.decided_by
            ));
        }
    }
    if pending.iter().any(|(i, _)| i.kind == ItemKind::Flux) {
        s.push_str("\nLes flux de `diagrammes/reseau.yaml` ont changé : régénérer les diagrammes (`make diagramme`, `make images`).\n");
    }
    s
}
