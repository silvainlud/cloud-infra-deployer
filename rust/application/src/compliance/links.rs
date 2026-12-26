use super::{ChangeSource, Pending};
use crate::confirmations::FileChange;
use crate::{AppError, Clock, CoolifyReader, InfraRepo};
use async_trait::async_trait;
use chrono::{DateTime, Utc};
use deployer_domain::coolify_link::{
    analyse, choices, propose_choice, Choice, LinkDoc, LinkFile, LinkState, Proposition,
    StackInput, StackReport,
};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

/// Correction d'un `.coolify.yaml` acceptée par un opérateur, en attente de pull request. Une ligne par fichier : plusieurs
/// stacks d'une même famille s'y cumulent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkDraft {
    /// Chemin dans le dépôt (`src/…/.coolify.yaml`).
    pub fichier: String,
    pub stacks: Vec<String>,
    /// Texte du fichier au moment de la décision (`None` : le fichier n'existait pas).
    pub base: Option<String>,
    pub content: String,
    pub explications: Vec<String>,
    pub by: String,
    pub at: DateTime<Utc>,
    pub pr_url: Option<String>,
}

pub trait LinkDraftStore: Send + Sync {
    fn list(&self) -> Result<Vec<LinkDraft>, AppError>;
    fn put(&self, d: &LinkDraft) -> Result<(), AppError>;
    fn remove(&self, fichier: &str) -> Result<(), AppError>;
    fn mark_proposed(&self, fichiers: &[String], pr_url: &str) -> Result<(), AppError>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DraftState {
    EnAttente,
    Propose,
    /// Le fichier a changé dans le dépôt depuis la décision : à refaire.
    Obsolete,
}

#[derive(Debug, Clone, Serialize)]
pub struct StackView {
    #[serde(flatten)]
    pub rapport: StackReport,
    pub brouillon: Option<DraftState>,
    pub pr: Option<String>,
    /// Chargement progressif : équipe dont la lecture Coolify est attendue pour compléter la carte (`*` : toutes, pour proposer
    /// une ressource à une stack sans fichier). Absent quand la carte est complète.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attente: Option<String>,
}

/// Première étape du chargement : stacks et contrôles locaux, sans aucun appel à Coolify.
#[derive(Debug, Clone, Serialize)]
pub struct LinksLocal {
    pub stacks: Vec<StackView>,
    /// Équipes à lire ensuite, une étape par équipe.
    pub equipes: Vec<String>,
    /// Y a-t-il des stacks sans fichier (étape finale `equipe` absente).
    pub manquantes: bool,
    /// Toutes les équipes connues (fichiers et configuration) : première étape de l'assistant de liaison.
    pub toutes_equipes: Vec<String>,
}

/// Étape Coolify d'une équipe (ou, sans équipe, des stacks sans fichier) : les cartes complétées.
#[derive(Debug, Clone, Serialize)]
pub struct LinksStep {
    pub stacks: Vec<StackView>,
    pub equipes_illisibles: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct LinksSummary {
    pub total: usize,
    pub lies: usize,
    pub manquants: usize,
    pub incoherents: usize,
    pub illisibles: usize,
    pub non_verifiables: usize,
    pub brouillons: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct LinksOverview {
    pub stacks: Vec<StackView>,
    pub resume: LinksSummary,
    /// Équipe → raison, quand l'API Coolify n'a pas pu être lue (les contrôles locaux restent faits).
    pub equipes_illisibles: BTreeMap<String, String>,
}

pub struct LinksService {
    repo: Arc<dyn InfraRepo>,
    coolify: Arc<dyn CoolifyReader>,
    pub(crate) drafts: Arc<dyn LinkDraftStore>,
    clock: Arc<dyn Clock>,
}

struct Snapshot {
    stacks: Vec<StackInput>,
    files: Vec<LinkFile>,
    observed: deployer_domain::coolify_link::ObservedInventory,
}

fn view(r: StackReport, d: Option<&(LinkDraft, DraftState)>) -> StackView {
    StackView {
        brouillon: d.map(|(_, s)| *s),
        pr: d.and_then(|(d, _)| d.pr_url.clone()),
        rapport: r,
        attente: None,
    }
}

fn file_path(dir: &str) -> String {
    format!("src/{dir}/.coolify.yaml")
}

impl LinksService {
    pub fn new(
        repo: Arc<dyn InfraRepo>,
        coolify: Arc<dyn CoolifyReader>,
        drafts: Arc<dyn LinkDraftStore>,
        clock: Arc<dyn Clock>,
    ) -> Self {
        Self {
            repo,
            coolify,
            drafts,
            clock,
        }
    }

    /// Ce qui se lit sans Coolify : stacks, fichiers `.coolify.yaml`, équipes nommées (fichiers et configuration).
    async fn local(&self) -> Result<(Vec<StackInput>, Vec<LinkFile>, Vec<String>), AppError> {
        let catalog = self.repo.catalog().await?;
        let stacks: Vec<StackInput> = catalog
            .nodes
            .values()
            .filter(|n| n.has_compose)
            .map(|n| StackInput {
                path: n.path.clone(),
                server: n.server.clone(),
            })
            .collect();
        let files = self.repo.link_files().await?;
        let mut teams: BTreeSet<String> = catalog
            .nodes
            .values()
            .filter_map(|n| n.link.as_ref())
            .map(|l| l.coolify.clone())
            .collect();
        teams.extend(
            files
                .iter()
                .filter_map(|f| LinkDoc::parse(&f.text).ok())
                .map(|d| d.coolify),
        );
        teams.extend(self.coolify.teams());
        Ok((stacks, files, teams.into_iter().collect()))
    }

    async fn snapshot(&self) -> Result<Snapshot, AppError> {
        let (stacks, files, teams) = self.local().await?;
        let observed = self.coolify.observed(&teams).await;
        Ok(Snapshot {
            stacks,
            files,
            observed,
        })
    }

    /// Brouillons vivants : un brouillon déjà proposé dont le fichier correspond maintenant au dépôt est fusionné et disparaît.
    fn drafts(&self, files: &[LinkFile]) -> Result<Vec<(LinkDraft, DraftState)>, AppError> {
        let current = |f: &str| {
            files
                .iter()
                .find(|x| file_path(&x.dir) == f)
                .map(|x| x.text.clone())
        };
        let mut out = vec![];
        for d in self.drafts.list()? {
            let now = current(&d.fichier);
            if d.pr_url.is_some() && now.as_deref() == Some(d.content.as_str()) {
                self.drafts.remove(&d.fichier)?;
                continue;
            }
            let state = if d.pr_url.is_some() {
                DraftState::Propose
            } else if now != d.base {
                DraftState::Obsolete
            } else {
                DraftState::EnAttente
            };
            out.push((d, state));
        }
        Ok(out)
    }

    pub async fn overview(&self) -> Result<LinksOverview, AppError> {
        let snap = self.snapshot().await?;
        let drafts = self.drafts(&snap.files)?;
        let mut resume = LinksSummary {
            total: snap.stacks.len(),
            ..Default::default()
        };
        let stacks = analyse(&snap.stacks, &snap.files, &snap.observed)
            .into_iter()
            .map(|r| {
                match r.etat {
                    LinkState::Lie => resume.lies += 1,
                    LinkState::Manquant => resume.manquants += 1,
                    LinkState::Incoherent => resume.incoherents += 1,
                    LinkState::Illisible => resume.illisibles += 1,
                    LinkState::NonVerifiable => resume.non_verifiables += 1,
                }
                let d = drafts.iter().find(|(d, _)| d.stacks.contains(&r.stack));
                view(r, d)
            })
            .collect::<Vec<_>>();
        resume.brouillons = drafts
            .iter()
            .filter(|(_, s)| *s != DraftState::Propose)
            .map(|(d, _)| d.stacks.len())
            .sum();
        Ok(LinksOverview {
            stacks,
            resume,
            equipes_illisibles: snap.observed.unreachable,
        })
    }

    /// Étape 1 : stacks et contrôles locaux (fichier illisible, liaison manquante…), sans Coolify. Les cartes encore à compléter
    /// portent `attente` ; les anomalies qui dépendent de Coolify n'y figurent pas.
    pub async fn overview_local(&self) -> Result<LinksLocal, AppError> {
        let (stacks, files, toutes_equipes) = self.local().await?;
        let drafts = self.drafts(&files)?;
        let none = deployer_domain::coolify_link::ObservedInventory::default();
        let mut equipes = BTreeSet::new();
        let mut manquantes = false;
        let views = analyse(&stacks, &files, &none)
            .into_iter()
            .map(|mut r| {
                r.anomalies.retain(|a| a.code != "coolify-injoignable");
                r.candidats.clear();
                r.proposition = None;
                let attente = match (r.etat, r.equipe.clone()) {
                    (LinkState::Illisible, _) => None,
                    (_, Some(t)) => {
                        equipes.insert(t.clone());
                        Some(t)
                    }
                    (_, None) => {
                        manquantes = true;
                        Some("*".to_string())
                    }
                };
                let d = drafts.iter().find(|(d, _)| d.stacks.contains(&r.stack));
                StackView {
                    attente,
                    ..view(r, d)
                }
            })
            .collect();
        Ok(LinksLocal {
            stacks: views,
            equipes: equipes.into_iter().collect(),
            manquantes,
            toutes_equipes,
        })
    }

    /// Étape 2 : cartes d'une équipe complétées avec Coolify (lecture partagée et mise en cache avec les autres appels) ; sans
    /// équipe, cartes des stacks sans fichier, qui cherchent leur ressource dans toutes les équipes. Une équipe illisible (429…)
    /// n'est qu'une entrée de `equipes_illisibles` : les autres étapes ne sont pas touchées.
    pub async fn overview_step(&self, team: Option<&str>) -> Result<LinksStep, AppError> {
        let (stacks, files, all) = self.local().await?;
        let teams: Vec<String> = match team {
            Some(t) => vec![t.to_string()],
            None => all,
        };
        let observed = self.coolify.observed(&teams).await;
        let drafts = self.drafts(&files)?;
        let out = analyse(&stacks, &files, &observed)
            .into_iter()
            .filter(|r| match team {
                Some(t) => r.equipe.as_deref() == Some(t),
                None => r.equipe.is_none() && r.etat != LinkState::Illisible,
            })
            .map(|r| {
                let d = drafts.iter().find(|(d, _)| d.stacks.contains(&r.stack));
                view(r, d)
            })
            .collect();
        Ok(LinksStep {
            stacks: out,
            equipes_illisibles: observed.unreachable,
        })
    }

    /// Correction pour une stack : celle que l'analyse propose, ou celle de la ressource choisie à la main (`choix` = équipe, uuid).
    /// Les corrections déjà au brouillon sur le même fichier sont prises en compte (une seconde stack s'y ajoute à la première).
    async fn proposal(
        &self,
        snap: &Snapshot,
        live: &[(LinkDraft, DraftState)],
        stack: &str,
        choix: Option<(&str, &str)>,
    ) -> Result<Proposition, AppError> {
        let input = snap
            .stacks
            .iter()
            .find(|s| s.path == stack)
            .ok_or_else(|| AppError::NotFound(format!("stack {stack}")))?
            .clone();
        let mut files = snap.files.clone();
        for (d, s) in live {
            if *s != DraftState::EnAttente {
                continue;
            }
            if let Some(f) = files.iter_mut().find(|f| file_path(&f.dir) == d.fichier) {
                f.text = d.content.clone();
            } else if let Some(dir) = d
                .fichier
                .strip_prefix("src/")
                .and_then(|p| p.strip_suffix("/.coolify.yaml"))
            {
                files.push(LinkFile {
                    dir: dir.to_string(),
                    text: d.content.clone(),
                });
            }
        }
        match choix {
            Some((team, uuid)) => propose_choice(&input, &files, &snap.observed, team, uuid)
                .map_err(AppError::Other)?
                .ok_or_else(|| {
                    AppError::Other(format!("{stack} est déjà liée à cette ressource"))
                }),
            None => analyse(&[input], &files, &snap.observed)
                .remove(0)
                .proposition
                .ok_or_else(|| AppError::Other(format!("aucune correction à proposer pour {stack} (ambiguïté, ressource introuvable ou déjà au brouillon)"))),
        }
    }

    /// Ressources Coolify proposées dans la liste de choix (aucun jeton, aucune valeur secrète).
    /// `team` limite la lecture à une équipe (étape d'un assistant) ; sans équipe, toutes les équipes configurées.
    pub async fn resources(
        &self,
        team: Option<&str>,
    ) -> Result<(Vec<Choice>, BTreeMap<String, String>), AppError> {
        let (_, files, all) = self.local().await?;
        let teams = match team {
            Some(t) => vec![t.to_string()],
            None => all,
        };
        let observed = self.coolify.observed(&teams).await;
        Ok((choices(&files, &observed), observed.unreachable))
    }

    /// Aperçu de la correction qu'écrirait le choix d'une ressource (rien n'est enregistré).
    pub async fn preview(
        &self,
        stack: &str,
        team: &str,
        uuid: &str,
    ) -> Result<Proposition, AppError> {
        let snap = self.snapshot().await?;
        let live = self.drafts(&snap.files)?;
        self.proposal(&snap, &live, stack, Some((team, uuid))).await
    }

    /// Ajoute au brouillon la correction proposée pour une stack, ou celle de la ressource choisie (équipe, uuid).
    pub async fn draft_add(
        &self,
        stack: &str,
        by: &str,
        choix: Option<(&str, &str)>,
    ) -> Result<(), AppError> {
        let snap = self.snapshot().await?;
        let live = self.drafts(&snap.files)?;
        let p = self.proposal(&snap, &live, stack, choix).await?;
        LinkDoc::parse(&p.apres)
            .map_err(|e| AppError::Other(format!("correction invalide : {e}")))?;
        let existing = live
            .iter()
            .find(|(d, s)| d.fichier == p.fichier && *s == DraftState::EnAttente)
            .map(|(d, _)| d.clone());
        let mut stacks = existing
            .as_ref()
            .map(|d| d.stacks.clone())
            .unwrap_or_default();
        if !stacks.iter().any(|s| s == stack) {
            stacks.push(stack.to_string());
        }
        let mut explications = existing
            .as_ref()
            .map(|d| d.explications.clone())
            .unwrap_or_default();
        explications.push(format!("{stack} : {}", p.explication));
        let base = match &existing {
            Some(d) => d.base.clone(),
            None => snap
                .files
                .iter()
                .find(|f| file_path(&f.dir) == p.fichier)
                .map(|f| f.text.clone()),
        };
        self.drafts.put(&LinkDraft {
            fichier: p.fichier,
            stacks,
            base,
            content: p.apres,
            explications,
            by: by.to_string(),
            at: self.clock.now(),
            pr_url: None,
        })
    }

    /// Retire du brouillon le fichier qui porte la stack (et donc toutes les corrections cumulées sur ce fichier).
    pub async fn draft_remove(&self, stack: &str) -> Result<(), AppError> {
        let d = self
            .drafts
            .list()?
            .into_iter()
            .find(|d| d.stacks.iter().any(|s| s == stack) && d.pr_url.is_none())
            .ok_or_else(|| AppError::NotFound(format!("brouillon pour {stack}")))?;
        self.drafts.remove(&d.fichier)
    }
}

#[async_trait]
impl ChangeSource for LinksService {
    fn id(&self) -> &'static str {
        "coolify"
    }
    fn libelle(&self) -> &'static str {
        "Liaisons .coolify.yaml"
    }

    async fn pending(&self) -> Result<Pending, AppError> {
        let files = self.repo.link_files().await?;
        let mut out = Pending::default();
        let mut obsolete = vec![];
        for (d, s) in self.drafts(&files)? {
            match s {
                DraftState::Propose => {}
                DraftState::Obsolete => obsolete.push(d.fichier),
                DraftState::EnAttente => {
                    out.nombre += d.stacks.len();
                    out.ids.push(d.fichier.clone());
                    for e in &d.explications {
                        out.notes.push_str(&format!("- `{}` : {e}\n", d.fichier));
                    }
                    out.changes.push(FileChange {
                        path: d.fichier,
                        before: d.base.unwrap_or_default(),
                        after: d.content,
                    });
                }
            }
        }
        if !obsolete.is_empty() {
            out.erreur = Some(format!("brouillon obsolète (le fichier a changé dans le dépôt) : {} ; retirez-le puis recommencez", obsolete.join(", ")));
        }
        Ok(out)
    }

    async fn mark_proposed(&self, ids: &[String], pr_url: &str) -> Result<(), AppError> {
        self.drafts.mark_proposed(ids, pr_url)
    }

    async fn last_pr(&self) -> Result<Option<(DateTime<Utc>, String)>, AppError> {
        Ok(self
            .drafts
            .list()?
            .into_iter()
            .filter_map(|d| d.pr_url.map(|u| (d.at, u)))
            .max_by_key(|(at, _)| *at))
    }
}
