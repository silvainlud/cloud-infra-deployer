//! Fiche de détail et assistant de pull request des images Docker (spec sections 7 et 7 bis).
//!
//! L'assistant ne fait que **proposer** : une seule pull request, sans fusion, déploiement ni action Coolify. Les fichiers sont relus
//! avant publication ; si une déclaration a changé depuis l'aperçu, rien n'est publié.

use super::service::{versions_key, ImagesService};
use crate::confirmations::{FileChange, Proposal, ProposedPullRequest, PublishError};
use crate::AppError;
use chrono::Duration;
use deployer_domain::docker_images::edit::{replace_service_image, service_image, LineChange};
use deployer_domain::docker_images::history::HistoryReport;
use deployer_domain::docker_images::versions::{
    classify_tag, select_version, DeclaredTag, Eligibility, RegistryTag, SelectionInput,
};
use deployer_domain::docker_images::view::{ImageEntry, ReferenceKind, RepositoryTags};
use deployer_domain::docker_images::DockerImageDeclaration;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Serialize)]
pub struct ResourceInfo {
    pub server: Option<String>,
    pub stack: String,
    pub file: String,
    /// Lien du catalogue vers la ressource Coolify (équipe, serveur, uuid), si la stack en porte un.
    pub coolify: Option<deployer_domain::CoolifyLinkEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ImageDetail {
    pub entry: ImageEntry,
    pub history: HistoryReport,
    pub resource: ResourceInfo,
    /// Rappel affiché : une date de commit n'est pas une preuve de déploiement.
    pub history_notice: &'static str,
}

#[derive(Debug, Clone, Serialize)]
pub struct WizardCandidate {
    pub tag: String,
    pub label: String,
    pub published_at: Option<chrono::DateTime<chrono::Utc>>,
    pub eligibility: Eligibility,
}

#[derive(Debug, Clone, Serialize)]
pub struct WizardEntry {
    pub id: String,
    pub reference: String,
    pub file: String,
    pub editable: bool,
    /// Motif lorsque l'entrée n'est pas modifiable par l'assistant.
    pub reason: Option<String>,
    pub candidates: Vec<WizardCandidate>,
    pub prefill: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WizardSelection {
    pub id: String,
    pub tag: String,
    /// L'opérateur confirme explicitement une version trop récente ou hors politique.
    #[serde(default)]
    pub confirm: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct WizardRequest {
    pub selections: Vec<WizardSelection>,
}

#[derive(Debug, Clone, Serialize)]
pub struct SelectionPreview {
    pub id: String,
    pub file: String,
    pub change: Option<LineChange>,
    pub warnings: Vec<String>,
    /// Confirmation explicite requise avant publication.
    pub needs_confirmation: Option<String>,
    pub blocking: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct FilePreview {
    pub path: String,
    pub diff: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct WizardPreview {
    pub selections: Vec<SelectionPreview>,
    pub files: Vec<FilePreview>,
    pub publishable: bool,
    pub publisher_unavailable: Option<String>,
}

struct Planned {
    file_changes: Vec<FileChange>,
    preview: WizardPreview,
    title: String,
    body: String,
}

fn variant_label(index: usize) -> &'static str {
    match index {
        0 => "Version plus précise de la série actuelle",
        1 => "Version suggérée (politique et âge minimal respectés)",
        _ => "Plus récente (hors politique ou trop récente)",
    }
}

fn unified_diff(path: &str, before: &str, after: &str) -> String {
    let b: Vec<&str> = before.lines().collect();
    let a: Vec<&str> = after.lines().collect();
    let mut out = format!("--- a/{path}\n+++ b/{path}\n");
    for (i, (x, y)) in b.iter().zip(a.iter()).enumerate() {
        if x != y {
            let from = i.saturating_sub(2);
            let to = (i + 3).min(b.len());
            out.push_str(&format!("@@ ligne {} @@\n", i + 1));
            for line in &b[from..i] {
                out.push_str(&format!(" {line}\n"));
            }
            out.push_str(&format!("-{x}\n+{y}\n"));
            for line in &b[(i + 1).min(to)..to] {
                out.push_str(&format!(" {line}\n"));
            }
        }
    }
    out
}

fn safe_repo_path(path: &str) -> bool {
    !path.is_empty()
        && !path.starts_with('/')
        && path
            .split('/')
            .all(|c| !c.is_empty() && c != "." && c != ".." && !c.contains('\\'))
}

impl ImagesService {
    async fn declaration(&self, id: &str) -> Result<DockerImageDeclaration, AppError> {
        self.repo
            .docker_images()
            .await?
            .into_iter()
            .find(|d| format!("{}/{}", d.stack, d.service) == id)
            .ok_or_else(|| AppError::NotFound(format!("entrée d'image {id}")))
    }

    /// Fiche de détail : entrée, historique Git de la référence et ressource du catalogue.
    pub async fn detail(&self, id: &str) -> Result<ImageDetail, AppError> {
        let view = self.view().await?;
        let entry = view
            .images
            .into_iter()
            .find(|e| e.id == id)
            .ok_or_else(|| AppError::NotFound(format!("entrée d'image {id}")))?;
        let history = match &self.history {
            Some(history) => history.history(&entry.file, &entry.service).await,
            None => HistoryReport {
                entries: vec![],
                limits: vec!["historique Git non configuré".into()],
            },
        };
        let (server, coolify) = match self.repo.catalog().await {
            Ok(catalog) => match catalog.nodes.get(&entry.stack) {
                Some(node) => (Some(node.server.clone()), node.link.clone()),
                None => (None, None),
            },
            Err(_) => (None, None),
        };
        Ok(ImageDetail {
            resource: ResourceInfo {
                server,
                stack: entry.stack.clone(),
                file: entry.file.clone(),
                coolify,
            },
            entry,
            history,
            history_notice: "Les dates sont celles des commits Git ; elles ne prouvent ni un déploiement ni une mise en production.",
        })
    }

    async fn tags_of(&self, repository: &str) -> Option<RepositoryTags> {
        self.read::<RepositoryTags>(&versions_key(repository))
            .await
            .ok()
            .flatten()
            .and_then(|r| r.value)
    }

    /// Entrées proposées par l'assistant : `latest` et tags numériques imprécis (moins de trois composants).
    pub async fn wizard_entries(&self) -> Result<Vec<WizardEntry>, AppError> {
        let view = self.view().await?;
        let mut out = vec![];
        for entry in &view.images {
            out.push(self.wizard_entry_of(entry).await);
        }
        Ok(out)
    }

    async fn wizard_entry_of(&self, entry: &ImageEntry) -> WizardEntry {
        let base = |editable: bool, reason: Option<&str>| WizardEntry {
            id: entry.id.clone(),
            reference: entry.reference.clone(),
            file: entry.file.clone(),
            editable,
            reason: reason.map(Into::into),
            candidates: vec![],
            prefill: None,
        };
        match entry.kind {
            ReferenceKind::Variable => {
                return base(false, Some("Tag piloté par une variable : l'assistant ne la remplace jamais silencieusement."))
            }
            ReferenceKind::Digest => return base(false, Some("Référence épinglée par digest.")),
            ReferenceKind::Opaque => return base(false, Some("Tag non numérique : aucune version comparable.")),
            ReferenceKind::Latest | ReferenceKind::Numeric => {}
        }
        let Some(tag) = entry.declared_tag.as_deref() else {
            return base(false, Some("Aucun tag déclaré."));
        };
        match classify_tag(tag) {
            DeclaredTag::Numeric(version) if version.precision() >= 3 => {
                return base(
                    false,
                    Some(
                        "Version déjà précise (trois composants) : mise à jour via la suggestion.",
                    ),
                )
            }
            DeclaredTag::Opaque => return base(false, Some("Tag non numérique.")),
            _ => {}
        }
        let mut result = base(true, None);
        if let Some(versions) = entry.versions.result.as_ref() {
            let selection = &versions.selection;
            let mut seen = Vec::<String>::new();
            for (index, option) in [
                selection.more_precise.as_ref(),
                selection.suggested.as_ref(),
                selection.best_overall.as_ref(),
            ]
            .into_iter()
            .enumerate()
            {
                let Some(option) = option else { continue };
                if option.tag == tag || seen.contains(&option.tag) {
                    continue;
                }
                seen.push(option.tag.clone());
                result.candidates.push(WizardCandidate {
                    tag: option.tag.clone(),
                    label: variant_label(index).into(),
                    published_at: option.published_at,
                    eligibility: option.eligibility.clone(),
                });
            }
            result.prefill = selection
                .more_precise
                .as_ref()
                .filter(|o| o.eligibility.is_suggestable())
                .or(selection.suggested.as_ref())
                .map(|o| o.tag.clone())
                .filter(|t| t != tag);
        } else {
            result.reason =
                Some("Versions du registre pas encore disponibles : actualisez l'entrée.".into());
        }
        result
    }

    async fn plan(&self, request: &WizardRequest) -> Result<Planned, AppError> {
        if request.selections.is_empty() {
            return Err(AppError::Conflict("aucune sélection".into()));
        }
        if request.selections.len() > 50 {
            return Err(AppError::Conflict("trop de sélections (50 au plus)".into()));
        }
        let Some(files) = self.files.as_ref() else {
            return Err(AppError::Conflict(
                "lecture des fichiers du dépôt non configurée".into(),
            ));
        };
        let now = self.clock.now();
        let mut texts: BTreeMap<String, (String, String)> = BTreeMap::new();
        let mut previews = vec![];
        let mut lines = vec![];
        let mut seen_ids = std::collections::BTreeSet::new();
        for selection in &request.selections {
            let mut warnings = vec![];
            let mut blocking = vec![];
            let mut needs = None;
            let mut change = None;
            let mut file = String::new();
            if !seen_ids.insert(selection.id.clone()) {
                blocking.push("entrée sélectionnée deux fois".into());
            } else {
                match self.declaration(&selection.id).await {
                    Err(_) => blocking.push("entrée inconnue du dépôt".into()),
                    Ok(declaration) => {
                        file = declaration.file.clone();
                        self.plan_one(
                            &declaration,
                            selection,
                            now,
                            files.as_ref(),
                            &mut texts,
                            &mut warnings,
                            &mut blocking,
                            &mut needs,
                            &mut change,
                            &mut lines,
                        )
                        .await;
                    }
                }
            }
            previews.push(SelectionPreview {
                id: selection.id.clone(),
                file,
                change,
                warnings,
                needs_confirmation: needs,
                blocking,
            });
        }
        let mut file_changes = vec![];
        let mut file_previews = vec![];
        for (path, (before, after)) in &texts {
            if before != after {
                file_previews.push(FilePreview {
                    path: path.clone(),
                    diff: unified_diff(path, before, after),
                });
                file_changes.push(FileChange {
                    path: path.clone(),
                    before: before.clone(),
                    after: after.clone(),
                });
            }
        }
        let status = self.publisher.as_ref().map(|p| p.status());
        let publisher_unavailable = match status {
            None => Some("publication par pull request non configurée".to_string()),
            Some(s) if !s.disponible => Some(
                s.raison
                    .unwrap_or_else(|| "publication indisponible".into()),
            ),
            Some(_) => None,
        };
        let publishable = previews
            .iter()
            .all(|p| p.blocking.is_empty() && p.change.is_some() && p.needs_confirmation.is_none())
            && !file_changes.is_empty()
            && publisher_unavailable.is_none();
        let title = if lines.len() == 1 {
            format!("Images Docker : {}", lines[0])
        } else {
            format!("Images Docker : précision de {} versions", lines.len())
        };
        let mut body = String::from(
            "Proposition générée depuis la page Images Docker du deployer. Elle ne modifie que les déclarations `image:` listées ci-dessous ;\nrien n'est déployé ni fusionné automatiquement.\n\n",
        );
        for line in &lines {
            body.push_str(&format!("- {line}\n"));
        }
        Ok(Planned {
            file_changes,
            preview: WizardPreview {
                selections: previews,
                files: file_previews,
                publishable,
                publisher_unavailable,
            },
            title,
            body,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn plan_one(
        &self,
        declaration: &DockerImageDeclaration,
        selection: &WizardSelection,
        now: chrono::DateTime<chrono::Utc>,
        files: &dyn super::ports::ImageFiles,
        texts: &mut BTreeMap<String, (String, String)>,
        warnings: &mut Vec<String>,
        blocking: &mut Vec<String>,
        needs: &mut Option<String>,
        change: &mut Option<LineChange>,
        lines: &mut Vec<String>,
    ) {
        if declaration.digest.is_some()
            || declaration.tag_expression.is_some()
            || declaration.repository.contains('$')
        {
            blocking.push(
                "référence pilotée par une variable ou un digest : modification refusée".into(),
            );
            return;
        }
        let Some(current) = declaration.current_tag.clone() else {
            blocking.push("aucun tag déclaré".into());
            return;
        };
        match classify_tag(&current) {
            DeclaredTag::Numeric(v) if v.precision() >= 3 => {
                blocking.push("version déjà précise".into());
                return;
            }
            DeclaredTag::Opaque => {
                blocking.push("tag non numérique".into());
                return;
            }
            _ => {}
        }
        let target = selection.tag.trim().to_string();
        if target.is_empty()
            || target
                .chars()
                .any(|c| c.is_whitespace() || c.is_control() || "\"'#\\@".contains(c))
        {
            blocking.push("version cible invalide".into());
            return;
        }
        if target == current {
            blocking.push("la version cible est déjà celle du fichier".into());
            return;
        }
        let Some(tags) = self.tags_of(&declaration.repository).await else {
            blocking.push("tags du registre indisponibles : actualisez l'entrée".into());
            return;
        };
        let Some(known) = tags.tags.iter().find(|t| t.name == target) else {
            blocking.push("cette version n'existe pas dans le registre".into());
            return;
        };
        // Validité : même variante, pas de régression ; politique et âge évalués sur ce seul candidat.
        let only: Vec<RegistryTag> = vec![known.clone()];
        let evaluation = select_version(&SelectionInput {
            declared_tag: &current,
            policy: deployer_domain::docker_images::DockerImageUpdatePolicy::Major,
            min_age: Duration::seconds(declaration.min_age_seconds),
            now,
            tags: &only,
        });
        let Some(option) = evaluation.best_overall else {
            blocking.push("version d'une autre variante ou antérieure à l'actuelle".into());
            return;
        };
        match &option.eligibility {
            Eligibility::TooRecent { eligible_at } => {
                let message = format!(
                    "version publiée depuis moins de l'âge minimal (éligible à partir du {})",
                    eligible_at.format("%Y-%m-%d %H:%M UTC")
                );
                if !selection.confirm {
                    *needs = Some(message.clone());
                }
                warnings.push(message);
            }
            Eligibility::AgeUnknown => warnings
                .push("date de publication inconnue : l'âge minimal n'est pas vérifiable".into()),
            _ => {}
        }
        // Politique `max_update` de l'image, vérifiée séparément.
        let policy = select_version(&SelectionInput {
            declared_tag: &current,
            policy: declaration.update_policy,
            min_age: Duration::zero(),
            now,
            tags: &only,
        });
        if declaration.update_policy
            != deployer_domain::docker_images::DockerImageUpdatePolicy::None
            && policy.suggested.is_none()
            && !matches!(classify_tag(&current), DeclaredTag::Latest(_))
        {
            let message = "version hors de la règle max_update de l'image".to_string();
            if !selection.confirm && needs.is_none() {
                *needs = Some(message.clone());
            }
            warnings.push(message);
        }
        let new_reference = format!(
            "{}:{}",
            declaration_repository_as_written(declaration),
            target
        );
        if !safe_repo_path(&declaration.file) {
            blocking.push("chemin de fichier non admis".into());
            return;
        }
        if !texts.contains_key(&declaration.file) {
            match files.read(&declaration.file).await {
                Ok(Some(text)) => {
                    texts.insert(declaration.file.clone(), (text.clone(), text));
                }
                Ok(None) => {
                    blocking.push("fichier Compose introuvable".into());
                    return;
                }
                Err(e) => {
                    blocking.push(format!("lecture du fichier impossible : {e}"));
                    return;
                }
            }
        }
        let (original, working) = texts.get(&declaration.file).cloned().unwrap();
        // La référence lue dans le fichier doit être celle que l'inventaire a analysée.
        match service_image(&working, &declaration.service) {
            Some(found) if found == declaration.reference => {}
            Some(found) => {
                blocking.push(format!(
                    "le fichier a changé depuis l'analyse : « {found} » au lieu de « {} »",
                    declaration.reference
                ));
                return;
            }
            None => {
                blocking.push("ligne image: du service introuvable".into());
                return;
            }
        }
        match replace_service_image(
            &working,
            &declaration.service,
            &declaration.reference,
            &new_reference,
        ) {
            Ok((after, edit)) => {
                texts.insert(declaration.file.clone(), (original, after));
                lines.push(format!(
                    "`{}/{}` : `{}` → `{}`",
                    declaration.stack, declaration.service, declaration.reference, new_reference
                ));
                *change = Some(edit);
            }
            Err(e) => blocking.push(e),
        }
    }

    pub async fn preview(&self, request: &WizardRequest) -> Result<WizardPreview, AppError> {
        Ok(self.plan(request).await?.preview)
    }

    /// Publie **une** pull request. Le plan est recalculé à partir des fichiers actuels : toute divergence avec l'aperçu bloque.
    pub async fn publish(&self, request: &WizardRequest) -> Result<ProposedPullRequest, AppError> {
        let planned = self.plan(request).await?;
        if !planned.preview.publishable {
            let reason = planned
                .preview
                .selections
                .iter()
                .flat_map(|s| {
                    s.blocking
                        .iter()
                        .cloned()
                        .chain(s.needs_confirmation.clone())
                })
                .chain(planned.preview.publisher_unavailable.clone())
                .collect::<Vec<_>>()
                .join(" ; ");
            return Err(AppError::Conflict(if reason.is_empty() {
                "rien à publier".into()
            } else {
                reason
            }));
        }
        let publisher = self
            .publisher
            .as_ref()
            .ok_or_else(|| AppError::Conflict("publication non configurée".into()))?;
        let now = self.clock.now();
        let proposal = Proposal {
            branch: format!("images-docker/{}", now.format("%Y%m%d-%H%M%S")),
            title: planned.title,
            body: planned.body,
            commit_message: "Préciser les versions d'images Docker".into(),
            changes: planned.file_changes,
        };
        publisher.propose(&proposal).await.map_err(|e| match e {
            PublishError::Diverged(m) => {
                AppError::Conflict(format!("le dépôt a changé depuis l'aperçu : {m}"))
            }
            PublishError::Unavailable(m) | PublishError::Remote(m) => AppError::Conflict(m),
        })
    }
}

/// Dépôt tel qu'écrit dans le fichier (`ghcr.io/org/app`), pour ne pas normaliser silencieusement la référence.
fn declaration_repository_as_written(declaration: &DockerImageDeclaration) -> String {
    match declaration.reference.rsplit_once(':') {
        Some((repo, tag)) if declaration.current_tag.as_deref() == Some(tag) => repo.to_string(),
        _ => declaration.repository.clone(),
    }
}
