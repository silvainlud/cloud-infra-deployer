//! Inventaire des images Docker : états par traitement, cache non durable, relances ciblées et analyses.
//!
//! Aucune méthode de lecture (`view`) n'interroge le réseau : elle ne montre que ce que le cache contient. Les traitements
//! (`prepare`, `scan_target`) alimentent le cache entrée par entrée et ne se bloquent jamais mutuellement.

use super::ports::{DockerImageRegistry, ImageCache, ImageScanner, ImageVariables, VariableLookup};
use crate::ports::{Clock, InfraRepo};
use crate::AppError;
use chrono::{DateTime, Duration, Utc};
use deployer_domain::docker_images::references::{is_registry_supported, tag_variable};
use deployer_domain::docker_images::scan::{SbomOutcome, ScanReport, ScanTarget};
use deployer_domain::docker_images::versions::{
    classify_tag, select_version, DeclaredTag, Eligibility, Selection, SelectionInput,
    SelectionStatus,
};
use deployer_domain::docker_images::view::{
    CacheInfo, CachedResult, ImageEntry, ImageInventoryView, ReferenceKind, RepositoryTags,
    Resolution, ResolutionSource, ResolvedImage, ScanSlot, Treatment, TreatmentState,
    VersionsResult, Warning,
};
use deployer_domain::docker_images::{
    DockerImageDeclaration, DockerImageUpdatePolicy, ImageUpdateStatus,
};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::{Arc, Mutex};
use std::time::Duration as StdDuration;

/// Durée de conservation d'un résultat dans le cache : au-delà de la fraîcheur, il reste affiché comme périmé.
const RESULT_TTL: StdDuration = StdDuration::from_secs(30 * 24 * 3600);
const LOCK_TTL: StdDuration = StdDuration::from_secs(15 * 60);

#[derive(Debug, Clone)]
pub struct ImagesConfig {
    /// Fréquence commune des recherches et scans (`DEPLOYER_DOCKER_IMAGES_INTERVAL`).
    pub interval: Duration,
    /// Plateforme analysée (`linux/amd64` par défaut) : une architecture non identifiée n'est jamais présentée comme analysée.
    pub platform: String,
    /// Registres autres que Docker Hub consultés (jeton configuré) : `ghcr.io` quand `DEPLOYER_GHCR_TOKEN` est défini.
    pub registries: Vec<String>,
}

impl Default for ImagesConfig {
    fn default() -> Self {
        Self {
            interval: Duration::hours(24),
            platform: "linux/amd64".into(),
            registries: Vec::new(),
        }
    }
}

/// Analyse à exécuter par une pipeline enfant : une image, une plateforme.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedScan {
    pub target: ScanTarget,
    /// Entrées qui partagent ce résultat (identifiants `stack/service`).
    pub entries: Vec<String>,
    /// Références analysées (`dépôt:tag`) menant à ce digest.
    pub references: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub level: NoteLevel,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteLevel {
    Info,
    Warn,
}

/// Résultat de la phase « reader » : ce qu'il reste à analyser et ce qui s'est passé avant.
#[derive(Debug, Clone, Default)]
pub struct Preparation {
    pub scans: Vec<PlannedScan>,
    pub notes: Vec<Note>,
    pub entries: usize,
    pub failures: usize,
}

pub struct ImagesService {
    pub(super) repo: Arc<dyn InfraRepo>,
    registry: Arc<dyn DockerImageRegistry>,
    cache: Arc<dyn ImageCache>,
    scanner: Option<Arc<dyn ImageScanner>>,
    variables: Option<Arc<dyn ImageVariables>>,
    pub(super) history: Option<Arc<dyn super::ports::ImageHistory>>,
    pub(super) files: Option<Arc<dyn super::ports::ImageFiles>>,
    pub(super) publisher: Option<Arc<dyn crate::confirmations::PullRequestPublisher>>,
    pub(super) clock: Arc<dyn Clock>,
    config: ImagesConfig,
    /// Traitements en cours dans ce processus (pour l'état « en cours »).
    running: Mutex<HashSet<String>>,
    instance: String,
}

pub(super) fn versions_key(repository: &str) -> String {
    format!("images:versions:{repository}")
}
fn resolution_key(entry: &str) -> String {
    format!("images:resolution:{entry}")
}
fn identification_key(repository: &str, reference: &str, platform: &str) -> String {
    format!("images:ident:{repository}:{reference}:{platform}")
}
fn scan_key(target: &ScanTarget) -> String {
    format!("images:scan:{}", target.cache_key())
}

struct RunningGuard<'a> {
    set: &'a Mutex<HashSet<String>>,
    key: String,
}
impl Drop for RunningGuard<'_> {
    fn drop(&mut self) {
        self.set.lock().unwrap().remove(&self.key);
    }
}

/// Politique de recherche de versions applicable à une entrée.
fn needs_versions(
    declaration: &DockerImageDeclaration,
    effective_tag: Option<&str>,
    registries: &[String],
) -> bool {
    declaration.update_policy != DockerImageUpdatePolicy::None
        && is_registry_supported(&declaration.repository, registries)
        && declaration.digest.is_none()
        && !declaration.repository.contains('$')
        && effective_tag.is_some_and(|tag| !matches!(classify_tag(tag), DeclaredTag::Opaque))
}

impl ImagesService {
    pub fn new(
        repo: Arc<dyn InfraRepo>,
        registry: Arc<dyn DockerImageRegistry>,
        cache: Arc<dyn ImageCache>,
        clock: Arc<dyn Clock>,
        config: ImagesConfig,
    ) -> Self {
        Self {
            repo,
            registry,
            cache,
            scanner: None,
            variables: None,
            history: None,
            files: None,
            publisher: None,
            clock,
            config,
            running: Mutex::new(HashSet::new()),
            instance: format!("{:016x}", rand_id()),
        }
    }

    pub fn with_scanner(mut self, scanner: Arc<dyn ImageScanner>) -> Self {
        self.scanner = Some(scanner);
        self
    }

    pub fn with_variables(mut self, variables: Arc<dyn ImageVariables>) -> Self {
        self.variables = Some(variables);
        self
    }

    pub fn with_history(mut self, history: Arc<dyn super::ports::ImageHistory>) -> Self {
        self.history = Some(history);
        self
    }

    pub fn with_files(mut self, files: Arc<dyn super::ports::ImageFiles>) -> Self {
        self.files = Some(files);
        self
    }

    pub fn with_publisher(
        mut self,
        publisher: Arc<dyn crate::confirmations::PullRequestPublisher>,
    ) -> Self {
        self.publisher = Some(publisher);
        self
    }

    pub fn config(&self) -> &ImagesConfig {
        &self.config
    }

    pub fn scanner_configured(&self) -> bool {
        self.scanner.is_some()
    }

    pub(super) async fn read<T: DeserializeOwned>(
        &self,
        key: &str,
    ) -> Result<Option<CachedResult<T>>, String> {
        match self.cache.get(key).await? {
            None => Ok(None),
            // Un enregistrement illisible (version antérieure) équivaut à une absence : il sera recalculé.
            Some(text) => Ok(serde_json::from_str(&text).ok()),
        }
    }

    async fn write<T: Serialize>(&self, key: &str, record: &CachedResult<T>) -> Result<(), String> {
        let text = serde_json::to_string(record).map_err(|e| e.to_string())?;
        self.cache.set(key, &text, RESULT_TTL).await
    }

    fn is_running(&self, key: &str) -> bool {
        self.running.lock().unwrap().contains(key)
    }

    fn mark_running(&self, key: &str) -> RunningGuard<'_> {
        self.running.lock().unwrap().insert(key.to_string());
        RunningGuard {
            set: &self.running,
            key: key.to_string(),
        }
    }

    // --- Lecture ------------------------------------------------------------------------------------------------------

    /// Inventaire instantané : déclarations du dépôt et résultats présents dans le cache, sans aucun appel réseau.
    pub async fn view(&self) -> Result<ImageInventoryView, AppError> {
        let declarations = self.repo.docker_images().await?;
        let now = self.clock.now();
        let cache = match self.cache.get("images:probe").await {
            Ok(_) => CacheInfo {
                kind: self.cache.kind().into(),
                available: true,
                error: None,
            },
            Err(error) => CacheInfo {
                kind: self.cache.kind().into(),
                available: false,
                error: Some(error),
            },
        };
        let mut images = Vec::with_capacity(declarations.len());
        for declaration in &declarations {
            images.push(self.entry_view(declaration, now, cache.available).await);
        }
        // « En cours » = un traitement tourne réellement. Un état « en attente » (jamais calculé, rien ne le traite pour
        // l'instant) n'allume pas l'indicateur : l'interface relit de toute façon la vue à intervalle régulier.
        let working = |state: &TreatmentState| matches!(state, TreatmentState::Running);
        let busy = images.iter().any(|image| {
            // Seules les entrées dont la recherche de versions a lieu d'être attendent un résultat : une entrée non comparable,
            // exclue ou à variable non résolue garde un état « en attente » sans qu'aucun traitement ne la concerne.
            let searched = !matches!(
                image.status,
                ImageUpdateStatus::PolicyDisabled
                    | ImageUpdateStatus::NotComparable
                    | ImageUpdateStatus::VariableUnresolved
                    | ImageUpdateStatus::RegistryExcluded
            );
            // Analyse : identification ou rapport en cours d'exécution.
            let scanning = [Some(&image.scan_current), image.scan_suggested.as_ref()]
                .into_iter()
                .flatten()
                .any(|slot| {
                    slot.enabled
                        && slot.unavailable_reason.is_none()
                        && slot.identification.state != TreatmentState::Error
                        && (working(&slot.identification.state)
                            || (slot.image.is_some() && working(&slot.report.state)))
                });
            (searched && working(&image.versions.state)) || scanning
        }) && cache.available;
        Ok(ImageInventoryView {
            generated_at: now,
            interval_seconds: self.config.interval.num_seconds(),
            cache,
            busy,
            images,
        })
    }

    /// Une actualisation périodique est due : un traitement n'a jamais été tenté, ou sa dernière tentative (réussie ou non) est plus
    /// ancienne que la fréquence configurée. Un échec récent n'est donc pas réessayé en boucle.
    pub async fn refresh_due(&self) -> Result<bool, AppError> {
        let view = self.view().await?;
        if !view.cache.available {
            return Ok(false);
        }
        let now = view.generated_at;
        let interval = self.config.interval;
        let stale = |state: TreatmentState,
                     computed: Option<DateTime<Utc>>,
                     error: Option<DateTime<Utc>>| {
            if state == TreatmentState::Running {
                return false;
            }
            match computed.into_iter().chain(error).max() {
                None => true,
                Some(last) => now - last >= interval,
            }
        };
        for entry in &view.images {
            if entry.status != ImageUpdateStatus::PolicyDisabled
                && !matches!(
                    entry.status,
                    ImageUpdateStatus::NotComparable
                        | ImageUpdateStatus::VariableUnresolved
                        | ImageUpdateStatus::RegistryExcluded
                )
                && stale(
                    entry.versions.state,
                    entry.versions.computed_at,
                    entry.versions.error.as_ref().map(|e| e.at),
                )
            {
                return Ok(true);
            }
            for slot in [Some(&entry.scan_current), entry.scan_suggested.as_ref()]
                .into_iter()
                .flatten()
            {
                if !slot.enabled || slot.unavailable_reason.is_some() {
                    continue;
                }
                let ident = &slot.identification;
                if stale(
                    ident.state,
                    ident.computed_at,
                    ident.error.as_ref().map(|e| e.at),
                ) {
                    return Ok(true);
                }
                let report = &slot.report;
                if slot.image.is_some()
                    && stale(
                        report.state,
                        report.computed_at,
                        report.error.as_ref().map(|e| e.at),
                    )
                {
                    return Ok(true);
                }
            }
        }
        Ok(false)
    }

    async fn record<T: DeserializeOwned>(
        &self,
        key: &str,
        available: bool,
    ) -> Option<CachedResult<T>> {
        if !available {
            return None;
        }
        self.read(key).await.ok().flatten()
    }

    async fn entry_view(
        &self,
        declaration: &DockerImageDeclaration,
        now: DateTime<Utc>,
        cache_available: bool,
    ) -> ImageEntry {
        let id = format!("{}/{}", declaration.stack, declaration.service);
        let max_age = self.config.interval;
        let mut warnings = Vec::new();
        let mut resolution_record = None;
        let mut resolution = None;
        if declaration.tag_expression.is_some() {
            resolution_record = self
                .record::<Resolution>(&resolution_key(&id), cache_available)
                .await;
            resolution = resolution_record.as_ref().and_then(|r| r.value.clone());
            if let Some(detail) = resolution.as_ref().and_then(|r| r.detail.clone()) {
                warnings.push(Warning::new("variable", detail));
            }
        }
        let repository_variable = declaration.repository.contains('$');
        let effective_tag = if declaration.digest.is_some() {
            None
        } else if declaration.tag_expression.is_some() {
            resolution.as_ref().and_then(|r| r.tag.clone())
        } else {
            declaration.current_tag.clone()
        };
        let kind = if declaration.digest.is_some() {
            ReferenceKind::Digest
        } else if declaration.tag_expression.is_some() || repository_variable {
            ReferenceKind::Variable
        } else {
            match effective_tag.as_deref().map(classify_tag) {
                Some(DeclaredTag::Latest(_)) => ReferenceKind::Latest,
                Some(DeclaredTag::Numeric(_)) => ReferenceKind::Numeric,
                _ => ReferenceKind::Opaque,
            }
        };
        let searching = needs_versions(
            declaration,
            effective_tag.as_deref(),
            &self.config.registries,
        );
        let versions_key = versions_key(&declaration.repository);
        let tags_record = if searching {
            self.record::<RepositoryTags>(&versions_key, cache_available)
                .await
        } else {
            None
        };
        let selection = match (&tags_record, effective_tag.as_deref()) {
            (
                Some(CachedResult {
                    value: Some(tags), ..
                }),
                Some(tag),
            ) => Some(select_version(&SelectionInput {
                declared_tag: tag,
                policy: declaration.update_policy,
                min_age: Duration::seconds(declaration.min_age_seconds),
                now,
                tags: &tags.tags,
            })),
            _ => None,
        };
        let versions_treatment = if searching {
            let treatment = CachedResult::treatment(
                tags_record.clone(),
                self.is_running(&versions_key),
                now,
                max_age,
            );
            Treatment {
                state: treatment.state,
                result: match (&selection, &tags_record) {
                    (
                        Some(selection),
                        Some(CachedResult {
                            value: Some(tags), ..
                        }),
                    ) => Some(VersionsResult {
                        selection: selection.clone(),
                        tags_count: tags.tags.len(),
                        dates_unavailable: tags.dates_unavailable.clone(),
                    }),
                    _ => None,
                },
                computed_at: treatment.computed_at,
                error: treatment.error,
            }
        } else {
            Treatment::pending()
        };
        let (status, mut status_warnings) = self.status_of(
            declaration,
            kind,
            effective_tag.as_deref(),
            resolution.as_ref(),
            searching,
            &versions_treatment.state,
            selection.as_ref(),
            declaration.min_age_seconds,
        );
        warnings.append(&mut status_warnings);
        if let Some(error) = &versions_treatment.error {
            warnings.push(Warning::new(
                "registry_error",
                format!("Dernière actualisation en échec : {}", error.message),
            ));
        }
        if let Some(reason) = versions_treatment
            .result
            .as_ref()
            .and_then(|v| v.dates_unavailable.clone())
        {
            warnings.push(Warning::new("dates_unavailable", reason));
        }
        // Analyses : référence courante puis suggestion.
        let current_reference = declaration
            .digest
            .as_ref()
            .map(|digest| format!("@{digest}"))
            .or_else(|| effective_tag.clone());
        let scan_current = self
            .scan_slot(
                declaration,
                current_reference.as_deref(),
                if repository_variable {
                    Some(
                        "référence dont le dépôt dépend d'une variable : analyse impossible"
                            .to_string(),
                    )
                } else if declaration.tag_expression.is_some() && effective_tag.is_none() {
                    Some("référence non résolue : analyse impossible".to_string())
                } else {
                    None
                },
                now,
                cache_available,
            )
            .await;
        let suggested_tag = selection
            .as_ref()
            .and_then(|s| s.suggested.as_ref())
            .map(|s| s.tag.clone())
            .filter(|tag| Some(tag) != effective_tag.as_ref());
        let scan_suggested = match suggested_tag {
            Some(tag) => Some(
                self.scan_slot(declaration, Some(&tag), None, now, cache_available)
                    .await,
            ),
            None => None,
        };
        let _ = resolution_record;
        ImageEntry {
            id,
            stack: declaration.stack.clone(),
            service: declaration.service.clone(),
            file: declaration.file.clone(),
            reference: declaration.reference.clone(),
            repository: declaration.repository.clone(),
            declared_tag: declaration.current_tag.clone(),
            kind,
            resolution,
            effective_tag,
            update_policy: declaration.update_policy,
            min_age_seconds: declaration.min_age_seconds,
            min_age_source: declaration.min_age_source,
            scan_enabled: declaration.scan,
            status,
            warnings,
            versions: versions_treatment,
            scan_current,
            scan_suggested,
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn status_of(
        &self,
        declaration: &DockerImageDeclaration,
        kind: ReferenceKind,
        effective_tag: Option<&str>,
        resolution: Option<&Resolution>,
        searching: bool,
        versions_state: &TreatmentState,
        selection: Option<&Selection>,
        min_age_seconds: i64,
    ) -> (ImageUpdateStatus, Vec<Warning>) {
        let mut warnings = Vec::new();
        let status = match kind {
            ReferenceKind::Digest => {
                warnings.push(Warning::new(
                    "digest",
                    "Référence épinglée par digest : les tags numériques ne sont pas comparés.",
                ));
                ImageUpdateStatus::NotComparable
            }
            ReferenceKind::Variable if effective_tag.is_none() => {
                if declaration.repository.contains('$') {
                    warnings.push(Warning::new(
                        "variable",
                        "Variable hors du tag : la référence n'est pas comparée.",
                    ));
                } else if resolution.is_none() {
                    warnings.push(Warning::new(
                        "variable_pending",
                        "Valeur de la variable en attente de résolution.",
                    ));
                } else {
                    warnings.push(Warning::new(
                        "variable_unresolved",
                        "Aucune valeur exploitable pour la variable : la référence est ignorée pour la comparaison de versions.",
                    ));
                }
                ImageUpdateStatus::VariableUnresolved
            }
            _ if declaration.update_policy == DockerImageUpdatePolicy::None => {
                ImageUpdateStatus::PolicyDisabled
            }
            _ if !is_registry_supported(&declaration.repository, &self.config.registries) => {
                warnings.push(Warning::new(
                    "registre_exclu",
                    "Registre autre que Docker Hub : exclu pour l'instant (un jeton ou une configuration dédiée sera nécessaire).",
                ));
                ImageUpdateStatus::RegistryExcluded
            }
            _ if !searching => ImageUpdateStatus::NotComparable,
            _ => {
                let latest = kind == ReferenceKind::Latest
                    || effective_tag
                        .is_some_and(|t| matches!(classify_tag(t), DeclaredTag::Latest(_)));
                if latest {
                    warnings.push(Warning::new(
                        "latest",
                        "Tag latest : considéré à jour par convention, ce qui ne prouve pas qu'une version immuable soit à jour. Déclarez une version précise.",
                    ));
                }
                match (selection, versions_state) {
                    (Some(selection), _) => {
                        self.selection_warnings(selection, min_age_seconds, &mut warnings);
                        if latest {
                            ImageUpdateStatus::LatestByConvention
                        } else {
                            match selection.status {
                                SelectionStatus::UpdateAvailable => {
                                    ImageUpdateStatus::UpdateAvailable
                                }
                                SelectionStatus::UpToDate => ImageUpdateStatus::UpToDate,
                                SelectionStatus::PolicyBlocked => ImageUpdateStatus::PolicyBlocked,
                                SelectionStatus::AgeBlocked => ImageUpdateStatus::AgeBlocked,
                                SelectionStatus::NotComparable => ImageUpdateStatus::NotComparable,
                            }
                        }
                    }
                    (None, TreatmentState::Error) => ImageUpdateStatus::RegistryUnavailable,
                    (None, _) => {
                        if latest {
                            ImageUpdateStatus::LatestByConvention
                        } else {
                            ImageUpdateStatus::Pending
                        }
                    }
                }
            }
        };
        (status, warnings)
    }

    fn selection_warnings(
        &self,
        selection: &Selection,
        min_age_seconds: i64,
        out: &mut Vec<Warning>,
    ) {
        if selection.policy_unverifiable {
            out.push(Warning::new(
                "policy_unverifiable",
                "La version de départ est inconnue (latest) : la restriction max_update ne peut pas être vérifiée.",
            ));
        }
        if let Some(precise) = &selection.more_precise {
            let mut message = format!(
                "La déclaration pourrait être plus précise : le tag {} est disponible.",
                precise.tag
            );
            match &precise.eligibility {
                Eligibility::PolicyBlocked => {
                    message.push_str(" Il dépasse la règle de mise à jour configurée.");
                }
                Eligibility::TooRecent { eligible_at } => {
                    message.push_str(&format!(
                        " Il est trop récent pour l'âge minimal ({}) ; éligible le {}.",
                        deployer_domain::docker_images::duration::format_duration(
                            Duration::seconds(min_age_seconds)
                        ),
                        eligible_at.format("%Y-%m-%d %H:%M UTC")
                    ));
                }
                Eligibility::AgeUnknown => {
                    message.push_str(" Son âge n'a pas pu être vérifié.");
                }
                Eligibility::Eligible => {}
            }
            out.push(Warning::new("precision", message));
        }
        if let Some(best) = &selection.best_overall {
            let differs = selection.suggested.as_ref().map(|s| &s.tag) != Some(&best.tag);
            if differs {
                match &best.eligibility {
                    Eligibility::TooRecent { eligible_at } => out.push(Warning::new(
                        "too_recent",
                        format!(
                            "La version {} est trop récente (âge minimal {}) ; éligible le {}.",
                            best.tag,
                            deployer_domain::docker_images::duration::format_duration(
                                Duration::seconds(min_age_seconds)
                            ),
                            eligible_at.format("%Y-%m-%d %H:%M UTC")
                        ),
                    )),
                    Eligibility::PolicyBlocked => out.push(Warning::new(
                        "policy_blocked",
                        format!(
                            "La version {} dépasse la règle de mise à jour configurée.",
                            best.tag
                        ),
                    )),
                    _ => {}
                }
            }
        }
        if let Some(suggested) = &selection.suggested {
            if suggested.eligibility == Eligibility::AgeUnknown {
                out.push(Warning::new(
                    "age_unverifiable",
                    format!(
                        "La date de publication de {} est indisponible : son âge n'a pas pu être vérifié.",
                        suggested.tag
                    ),
                ));
            }
        }
        if selection.suggested.is_none() && selection.best_overall.is_some() {
            out.push(Warning::new(
                "no_eligible",
                "Aucune version éligible : la meilleure version trouvée est exclue par la règle ou par l'âge minimal.",
            ));
        }
    }

    async fn scan_slot(
        &self,
        declaration: &DockerImageDeclaration,
        reference: Option<&str>,
        blocked: Option<String>,
        now: DateTime<Utc>,
        cache_available: bool,
    ) -> ScanSlot {
        let display = reference
            .map(|r| {
                if r.starts_with('@') {
                    format!("{}{}", declaration.repository, r)
                } else {
                    format!("{}:{r}", declaration.repository)
                }
            })
            .unwrap_or_else(|| declaration.reference.clone());
        let unavailable = if !declaration.scan {
            Some("scan désactivé pour cette image (scan: false)".to_string())
        } else if !is_registry_supported(&declaration.repository, &self.config.registries) {
            Some("registre autre que Docker Hub : exclu pour l'instant".to_string())
        } else if self.scanner.is_none() {
            Some("worker Trivy non configuré".to_string())
        } else {
            blocked.or_else(|| {
                reference
                    .is_none()
                    .then(|| "référence non résolue : analyse impossible".to_string())
            })
        };
        let max_age = self.config.interval;
        let (identification, image, report) = match (reference, &unavailable) {
            (Some(reference), None) => {
                let ident_key =
                    identification_key(&declaration.repository, reference, &self.config.platform);
                let ident_record = self
                    .record::<ResolvedImage>(&ident_key, cache_available)
                    .await;
                let ident = CachedResult::treatment(
                    ident_record,
                    self.is_running(&ident_key),
                    now,
                    max_age,
                );
                let image = ident.result.clone();
                let report = match &image {
                    Some(image) => {
                        let target = ScanTarget {
                            repository: declaration.repository.clone(),
                            digest: image.digest.clone(),
                            platform: image.platform.clone(),
                        };
                        let key = scan_key(&target);
                        let record = self.record::<ScanReport>(&key, cache_available).await;
                        CachedResult::treatment(record, self.is_running(&key), now, max_age)
                    }
                    None => Treatment::pending(),
                };
                (ident, image, report)
            }
            _ => (Treatment::pending(), None, Treatment::pending()),
        };
        ScanSlot {
            reference: display,
            enabled: declaration.scan,
            unavailable_reason: unavailable,
            image,
            identification,
            report,
        }
    }

    // --- Traitements ---------------------------------------------------------------------------------------------------

    /// Exécute `work` sous le verrou du traitement : un seul à la fois par processus (les demandes simultanées attendent puis
    /// réutilisent le résultat) et par instance (verrou du cache). `Ok(None)` : un autre traitement s'en charge.
    async fn exclusive<T, F, Fut>(&self, key: &str, work: F) -> Result<Option<T>, String>
    where
        F: FnOnce() -> Fut,
        Fut: std::future::Future<Output = Result<T, String>>,
    {
        let lock_key = format!("lock:{key}");
        if !self
            .cache
            .try_lock(&lock_key, &self.instance, LOCK_TTL)
            .await?
        {
            return Ok(None);
        }
        let _guard = self.mark_running(key);
        let result = work().await;
        let _ = self.cache.unlock(&lock_key, &self.instance).await;
        result.map(Some)
    }

    /// Recherche des versions d'un dépôt (partagée par toutes les entrées qui l'utilisent). Un échec conserve le dernier résultat.
    pub async fn refresh_versions(&self, repository: &str) -> Result<(), String> {
        let key = versions_key(repository);
        let outcome = self
            .exclusive(&key, || async {
                let previous = self.read::<RepositoryTags>(&key).await?;
                let now = self.clock.now();
                match self.registry.tags(repository).await {
                    Ok(tags) => self.write(&key, &CachedResult::success(tags, now)).await,
                    Err(error) => {
                        let record = CachedResult::with_failure(previous, error.clone(), now);
                        let _ = self.write(&key, &record).await;
                        Err(error)
                    }
                }
            })
            .await?;
        let _ = outcome;
        Ok(())
    }

    /// Résout le tag piloté par une variable (section 4.2) : application du deployer sans ambiguïté, sinon valeur Coolify.
    pub async fn refresh_resolution(
        &self,
        declaration: &DockerImageDeclaration,
    ) -> Result<(), String> {
        let Some(expression) = &declaration.tag_expression else {
            return Ok(());
        };
        let id = format!("{}/{}", declaration.stack, declaration.service);
        let key = resolution_key(&id);
        self.exclusive(&key, || async {
            let now = self.clock.now();
            let resolution = self.resolve_variable(declaration, expression).await;
            self.write(&key, &CachedResult::success(resolution, now))
                .await
        })
        .await?;
        Ok(())
    }

    async fn resolve_variable(
        &self,
        declaration: &DockerImageDeclaration,
        expression: &str,
    ) -> Resolution {
        let Some((variable, default)) = tag_variable(expression) else {
            return Resolution {
                variable: expression.to_string(),
                tag: None,
                source: None,
                detail: Some(
                    "Expression de variable non prise en charge dans le tag : référence ignorée."
                        .into(),
                ),
            };
        };
        let unresolved = |detail: String| Resolution {
            variable: variable.clone(),
            tag: None,
            source: None,
            detail: Some(detail),
        };
        let Some(variables) = &self.variables else {
            return unresolved("Lecture des variables non configurée : référence ignorée.".into());
        };
        let mut notes: Vec<String> = Vec::new();
        match variables.managed_applications(&variable).await {
            Ok(apps) if apps.len() == 1 => {
                let alias = apps[0].alias.clone();
                match variables.managed_value(&alias, &variable).await {
                    VariableLookup::Value(value) if !value.trim().is_empty() => {
                        return Resolution {
                            variable,
                            tag: Some(value.trim().to_string()),
                            source: Some(ResolutionSource::Deployer { application: alias }),
                            detail: Some("Version gérée par le deployer.".into()),
                        };
                    }
                    VariableLookup::Value(_) | VariableLookup::Absent => notes.push(format!(
                        "L'application {alias} du deployer n'a pas de valeur pour la variable."
                    )),
                    VariableLookup::Masked => notes.push(format!(
                        "La valeur de la variable de l'application {alias} est masquée par Coolify."
                    )),
                    VariableLookup::Unavailable(why) => notes.push(format!(
                        "Lecture de l'application {alias} du deployer impossible : {why}"
                    )),
                }
            }
            Ok(apps) if apps.len() > 1 => {
                let names: Vec<_> = apps.iter().map(|a| a.alias.as_str()).collect();
                notes.push(format!(
                    "Ambiguïté : plusieurs applications du deployer portent cette variable ({}) ; aucune n'est choisie.",
                    names.join(", ")
                ));
            }
            Ok(_) => {}
            Err(why) => notes.push(format!("Applications du deployer illisibles : {why}")),
        }
        match variables.resource_value(&declaration.stack, &variable).await {
            VariableLookup::Value(value) if !value.trim().is_empty() => {
                return Resolution {
                    variable,
                    tag: Some(value.trim().to_string()),
                    source: Some(ResolutionSource::Coolify {
                        resource: declaration.stack.clone(),
                    }),
                    detail: if notes.is_empty() {
                        Some("Valeur lue dans Coolify.".into())
                    } else {
                        Some(format!("Valeur lue dans Coolify. {}", notes.join(" ")))
                    },
                };
            }
            VariableLookup::Value(_) | VariableLookup::Absent => {
                notes.push("Variable absente ou vide dans la ressource Coolify.".into())
            }
            VariableLookup::Masked => notes.push(
                "La valeur est masquée par Coolify (variable sensible ou non lisible) : considérée comme non résolue.".into(),
            ),
            VariableLookup::Unavailable(why) => notes.push(format!("Lecture Coolify impossible : {why}")),
        }
        if let Some(default) = default {
            notes.push(format!(
                "Une valeur par défaut `{default}` figure dans le Compose, elle n'est pas utilisée comme valeur résolue."
            ));
        }
        unresolved(notes.join(" "))
    }

    /// Identifie la référence par le digest de sa plateforme (un tag est mutable : le digest identifie le contenu).
    pub async fn refresh_identification(
        &self,
        repository: &str,
        reference: &str,
    ) -> Result<(), String> {
        let platform = &self.config.platform;
        let key = identification_key(repository, reference, platform);
        self.exclusive(&key, || async {
            let previous = self.read::<ResolvedImage>(&key).await?;
            let now = self.clock.now();
            match self.registry.resolve(repository, reference, platform).await {
                Ok(image) => self.write(&key, &CachedResult::success(image, now)).await,
                Err(error) => {
                    let record = CachedResult::with_failure(previous, error.clone(), now);
                    let _ = self.write(&key, &record).await;
                    Err(error)
                }
            }
        })
        .await?;
        Ok(())
    }

    /// Phase « reader » (section 6.2) : résolutions, recherches de versions, identification des références, puis liste dédupliquée des
    /// analyses. `only` limite le travail à une entrée (relance ciblée). Les échecs d'une entrée n'arrêtent pas les autres.
    pub async fn prepare(&self, only: Option<&str>) -> Result<Preparation, AppError> {
        self.prepare_scoped(only, None).await
    }

    /// Comme `prepare`, limité aux dossiers de stack `allowed` (droits par périmètre : l'appelant n'actualise et n'analyse que les
    /// utilisations d'images de sa portée). `None` : aucune restriction.
    pub async fn prepare_scoped(
        &self,
        only: Option<&str>,
        allowed: Option<&std::collections::BTreeSet<String>>,
    ) -> Result<Preparation, AppError> {
        let declarations: Vec<_> = self
            .repo
            .docker_images()
            .await?
            .into_iter()
            .filter(|d| allowed.is_none_or(|a| a.contains(&d.stack)))
            .filter(|d| only.is_none_or(|id| format!("{}/{}", d.stack, d.service) == id))
            .collect();
        if let Some(id) = only {
            if declarations.is_empty() {
                return Err(AppError::NotFound(format!("entrée d'image {id}")));
            }
        }
        let mut preparation = Preparation {
            entries: declarations.len(),
            ..Preparation::default()
        };
        let note = |preparation: &mut Preparation, level, message: String| {
            preparation.notes.push(Note { level, message });
        };
        // 1. variables
        let mut effective: BTreeMap<String, Option<String>> = BTreeMap::new();
        for declaration in &declarations {
            let id = format!("{}/{}", declaration.stack, declaration.service);
            if declaration.tag_expression.is_some() {
                if let Err(error) = self.refresh_resolution(declaration).await {
                    preparation.failures += 1;
                    note(
                        &mut preparation,
                        NoteLevel::Warn,
                        format!("{id} : résolution de la variable impossible : {error}"),
                    );
                }
                let resolution = self
                    .read::<Resolution>(&resolution_key(&id))
                    .await
                    .ok()
                    .flatten()
                    .and_then(|r| r.value);
                match &resolution {
                    Some(r) if r.tag.is_some() => note(
                        &mut preparation,
                        NoteLevel::Info,
                        format!(
                            "{id} : variable {} résolue ({})",
                            r.variable,
                            describe_source(r)
                        ),
                    ),
                    Some(r) => note(
                        &mut preparation,
                        NoteLevel::Warn,
                        format!(
                            "{id} : variable {} non résolue : {}",
                            r.variable,
                            r.detail.clone().unwrap_or_default()
                        ),
                    ),
                    None => {}
                }
                effective.insert(id, resolution.and_then(|r| r.tag));
            } else if declaration.digest.is_some() {
                effective.insert(id, None);
            } else {
                effective.insert(id, declaration.current_tag.clone());
            }
        }
        // 2. versions, une seule recherche par dépôt
        let repositories: BTreeSet<String> = declarations
            .iter()
            .filter(|d| {
                needs_versions(
                    d,
                    effective
                        .get(&format!("{}/{}", d.stack, d.service))
                        .and_then(|t| t.as_deref()),
                    &self.config.registries,
                )
            })
            .map(|d| d.repository.clone())
            .collect();
        for repository in &repositories {
            match self.refresh_versions(repository).await {
                Ok(()) => note(
                    &mut preparation,
                    NoteLevel::Info,
                    format!("{repository} : versions recherchées"),
                ),
                Err(error) => {
                    preparation.failures += 1;
                    note(
                        &mut preparation,
                        NoteLevel::Warn,
                        format!("{repository} : recherche de versions en échec : {error}"),
                    );
                }
            }
        }
        // 3. références à analyser
        let now = self.clock.now();
        let mut wanted: BTreeMap<(String, String), Vec<String>> = BTreeMap::new();
        for declaration in &declarations {
            let id = format!("{}/{}", declaration.stack, declaration.service);
            if !declaration.scan
                || self.scanner.is_none()
                || declaration.repository.contains('$')
                || !is_registry_supported(&declaration.repository, &self.config.registries)
            {
                continue;
            }
            let current = match &declaration.digest {
                Some(digest) => Some(format!("@{digest}")),
                None => effective.get(&id).cloned().flatten(),
            };
            if let Some(reference) = current.clone() {
                wanted
                    .entry((declaration.repository.clone(), reference))
                    .or_default()
                    .push(id.clone());
            }
            if let Some(tag) = effective.get(&id).cloned().flatten() {
                if needs_versions(declaration, Some(&tag), &self.config.registries) {
                    let tags = self
                        .read::<RepositoryTags>(&versions_key(&declaration.repository))
                        .await
                        .ok()
                        .flatten()
                        .and_then(|r| r.value);
                    if let Some(tags) = tags {
                        let selection = select_version(&SelectionInput {
                            declared_tag: &tag,
                            policy: declaration.update_policy,
                            min_age: Duration::seconds(declaration.min_age_seconds),
                            now,
                            tags: &tags.tags,
                        });
                        if let Some(suggested) = selection.suggested {
                            if suggested.tag != tag {
                                wanted
                                    .entry((declaration.repository.clone(), suggested.tag))
                                    .or_default()
                                    .push(id.clone());
                            }
                        }
                    }
                }
            }
        }
        let mut by_target: BTreeMap<String, PlannedScan> = BTreeMap::new();
        for ((repository, reference), entries) in wanted {
            if let Err(error) = self.refresh_identification(&repository, &reference).await {
                preparation.failures += 1;
                note(
                    &mut preparation,
                    NoteLevel::Warn,
                    format!("{repository}:{reference} : identification impossible : {error}"),
                );
                continue;
            }
            let image = self
                .read::<ResolvedImage>(&identification_key(
                    &repository,
                    &reference,
                    &self.config.platform,
                ))
                .await
                .ok()
                .flatten()
                .and_then(|r| r.value);
            let Some(image) = image else { continue };
            let target = ScanTarget {
                repository: repository.clone(),
                digest: image.digest,
                platform: image.platform,
            };
            let planned = by_target
                .entry(target.cache_key())
                .or_insert_with(|| PlannedScan {
                    target,
                    entries: vec![],
                    references: vec![],
                });
            for entry in entries {
                if !planned.entries.contains(&entry) {
                    planned.entries.push(entry);
                }
            }
            let shown = if reference.starts_with('@') {
                format!("{repository}{reference}")
            } else {
                format!("{repository}:{reference}")
            };
            if !planned.references.contains(&shown) {
                planned.references.push(shown);
            }
        }
        preparation.scans = by_target.into_values().collect();
        Ok(preparation)
    }

    /// Analyse d'une image pour une plateforme (pipeline enfant) : SBOM d'abord, image en repli, jamais de résultat vide en cas d'échec.
    pub async fn scan_target(&self, target: &ScanTarget) -> Result<ScanReport, String> {
        deployer_domain::docker_images::scan::validate_target(target)?;
        let scanner = self
            .scanner
            .as_ref()
            .ok_or_else(|| "worker Trivy non configuré".to_string())?;
        let key = scan_key(target);
        let report = self
            .exclusive(&key, || async {
                let previous = self.read::<ScanReport>(&key).await?;
                let outcome = Self::run_scan(scanner.as_ref(), target).await;
                let now = self.clock.now();
                match outcome {
                    Ok(mut report) => {
                        report.scanned_at = now;
                        report.counts = ScanReport::count_by_severity(&report.vulnerabilities);
                        self.write(&key, &CachedResult::success(report.clone(), now))
                            .await?;
                        Ok(report)
                    }
                    Err(error) => {
                        let record = CachedResult::with_failure(previous, error.clone(), now);
                        let _ = self.write(&key, &record).await;
                        Err(error)
                    }
                }
            })
            .await?;
        report.ok_or_else(|| "analyse déjà en cours sur une autre instance".to_string())
    }

    async fn run_scan(
        scanner: &dyn ImageScanner,
        target: &ScanTarget,
    ) -> Result<ScanReport, String> {
        let fallback_reason = match scanner.scan_sbom(target).await {
            Ok(SbomOutcome::Scanned { report }) => {
                check_report(&report, target)?;
                return Ok(report);
            }
            Ok(SbomOutcome::Unusable { reason }) => format!("SBOM non utilisé : {reason}"),
            Err(error) => format!("analyse du SBOM en échec : {error}"),
        };
        match scanner.scan_image(target).await {
            Ok(mut report) => {
                check_report(&report, target)?;
                report.fallback_reason = Some(fallback_reason);
                Ok(report)
            }
            Err(error) => Err(format!(
                "{fallback_reason} ; analyse de l'image en échec : {error}"
            )),
        }
    }
}

/// Le worker ne peut pas répondre pour une autre image que celle demandée : un résultat non corrélé est rejeté.
fn check_report(report: &ScanReport, target: &ScanTarget) -> Result<(), String> {
    if &report.target != target {
        return Err(
            "le worker a répondu pour une autre image ou plateforme : résultat rejeté".into(),
        );
    }
    Ok(())
}

fn describe_source(resolution: &Resolution) -> String {
    match &resolution.source {
        Some(ResolutionSource::Deployer { application }) => {
            format!("gérée par le deployer, application {application}")
        }
        Some(ResolutionSource::Coolify { resource }) => format!("valeur Coolify de {resource}"),
        None => "source inconnue".into(),
    }
}

fn rand_id() -> u64 {
    use rand::Rng;
    rand::thread_rng().gen()
}
