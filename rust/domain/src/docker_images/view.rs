//! Vue de l'inventaire : une entrée par ressource ou service, chaque traitement avec son état propre (spec sections 2, 3 et 7).

use super::scan::ScanReport;
use super::versions::{RegistryTag, Selection};
use super::{DockerImageUpdatePolicy, ImageUpdateStatus, MinAgeSource};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

/// Attente, en cours, résultat disponible, résultat périmé, erreur.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TreatmentState {
    Pending,
    Running,
    Available,
    /// Résultat conservé mais plus récent que la fréquence configurée, ou dernière actualisation en échec.
    Stale,
    /// Aucun résultat et dernière tentative en échec.
    Error,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TreatmentError {
    pub message: String,
    pub at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Treatment<T> {
    pub state: TreatmentState,
    pub result: Option<T>,
    /// Date du résultat (jamais celle d'une tentative en échec).
    pub computed_at: Option<DateTime<Utc>>,
    /// Dernière erreur : affichée aussi lorsqu'un ancien résultat est conservé.
    pub error: Option<TreatmentError>,
}

impl<T> Treatment<T> {
    pub fn pending() -> Self {
        Self {
            state: TreatmentState::Pending,
            result: None,
            computed_at: None,
            error: None,
        }
    }
}

/// Enregistrement du cache : dernier résultat connu et dernière erreur, indépendants l'un de l'autre.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedResult<T> {
    pub value: Option<T>,
    pub value_at: Option<DateTime<Utc>>,
    pub error: Option<TreatmentError>,
}

impl<T> Default for CachedResult<T> {
    fn default() -> Self {
        Self {
            value: None,
            value_at: None,
            error: None,
        }
    }
}

impl<T: Clone> CachedResult<T> {
    pub fn success(value: T, at: DateTime<Utc>) -> Self {
        Self {
            value: Some(value),
            value_at: Some(at),
            error: None,
        }
    }

    /// Conserve le dernier résultat et consigne l'échec.
    pub fn with_failure(previous: Option<Self>, message: String, at: DateTime<Utc>) -> Self {
        let mut record = previous.unwrap_or_default();
        record.error = Some(TreatmentError { message, at });
        record
    }

    /// État d'un enregistrement : `running` prime ; une erreur postérieure au résultat le rend périmé.
    pub fn treatment(
        record: Option<Self>,
        running: bool,
        now: DateTime<Utc>,
        max_age: chrono::Duration,
    ) -> Treatment<T> {
        let Some(record) = record else {
            return Treatment {
                state: if running {
                    TreatmentState::Running
                } else {
                    TreatmentState::Pending
                },
                result: None,
                computed_at: None,
                error: None,
            };
        };
        let failed_after = match (&record.error, record.value_at) {
            (Some(error), Some(at)) => error.at > at,
            (Some(_), None) => true,
            _ => false,
        };
        let state = if running {
            TreatmentState::Running
        } else if record.value.is_none() {
            if failed_after {
                TreatmentState::Error
            } else {
                TreatmentState::Pending
            }
        } else if failed_after || record.value_at.is_some_and(|at| now - at > max_age) {
            TreatmentState::Stale
        } else {
            TreatmentState::Available
        };
        Treatment {
            state,
            result: record.value,
            computed_at: record.value_at,
            error: if failed_after { record.error } else { None },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReferenceKind {
    Numeric,
    Latest,
    Opaque,
    Digest,
    Variable,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ResolutionSource {
    Deployer { application: String },
    Coolify { resource: String },
}

/// Résultat de la résolution d'un tag piloté par une variable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Resolution {
    pub variable: String,
    /// Tag résolu ; `None` si aucune valeur exploitable n'a été trouvée.
    pub tag: Option<String>,
    pub source: Option<ResolutionSource>,
    /// Explication affichable : ambiguïté, valeur masquée, absence… (jamais de valeur sensible).
    pub detail: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Warning {
    pub code: String,
    pub message: String,
}

impl Warning {
    pub fn new(code: &str, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

/// Résultat de la recherche de versions pour un dépôt, partagé entre les entrées qui l'utilisent.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RepositoryTags {
    pub tags: Vec<RegistryTag>,
    /// Les dates de publication n'ont pas pu être lues pour ce registre.
    pub dates_unavailable: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VersionsResult {
    pub selection: Selection,
    pub tags_count: usize,
    pub dates_unavailable: Option<String>,
}

/// Image identifiée par son digest de plateforme, à une date donnée (un tag est mutable).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResolvedImage {
    pub digest: String,
    pub platform: String,
}

/// Analyse d'une référence : identification (digest) puis rapport.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ScanSlot {
    /// Référence effectivement analysée (`dépôt:tag`).
    pub reference: String,
    pub enabled: bool,
    /// Motif lorsque l'analyse n'est pas applicable (scan désactivé, référence non résolue).
    pub unavailable_reason: Option<String>,
    pub image: Option<ResolvedImage>,
    pub identification: Treatment<ResolvedImage>,
    pub report: Treatment<ScanReport>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageEntry {
    /// `stack/service` : identifiant stable d'une utilisation.
    pub id: String,
    pub stack: String,
    pub service: String,
    pub file: String,
    pub reference: String,
    pub repository: String,
    pub declared_tag: Option<String>,
    pub kind: ReferenceKind,
    pub resolution: Option<Resolution>,
    /// Tag servant aux comparaisons : déclaré, ou résolu depuis la variable.
    pub effective_tag: Option<String>,
    pub update_policy: DockerImageUpdatePolicy,
    pub min_age_seconds: i64,
    pub min_age_source: MinAgeSource,
    pub scan_enabled: bool,
    pub status: ImageUpdateStatus,
    pub warnings: Vec<Warning>,
    pub versions: Treatment<VersionsResult>,
    pub scan_current: ScanSlot,
    /// Analyse de la version suggérée, quand elle existe et diffère de la référence courante.
    pub scan_suggested: Option<ScanSlot>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CacheInfo {
    pub kind: String,
    pub available: bool,
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageInventoryView {
    pub generated_at: DateTime<Utc>,
    pub interval_seconds: i64,
    pub cache: CacheInfo,
    /// Au moins un traitement est en attente ou en cours : l'interface actualise la vue.
    pub busy: bool,
    pub images: Vec<ImageEntry>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn at(hours: i64) -> DateTime<Utc> {
        "2026-01-10T00:00:00Z".parse::<DateTime<Utc>>().unwrap() + Duration::hours(hours)
    }

    #[test]
    fn distingue_attente_cours_disponible_perime_et_erreur() {
        let max = Duration::hours(24);
        let none: Option<CachedResult<u8>> = None;
        assert_eq!(
            CachedResult::treatment(none.clone(), false, at(0), max).state,
            TreatmentState::Pending
        );
        assert_eq!(
            CachedResult::treatment(none, true, at(0), max).state,
            TreatmentState::Running
        );
        let ok = CachedResult::success(1u8, at(0));
        assert_eq!(
            CachedResult::treatment(Some(ok.clone()), false, at(1), max).state,
            TreatmentState::Available
        );
        assert_eq!(
            CachedResult::treatment(Some(ok.clone()), false, at(30), max).state,
            TreatmentState::Stale
        );
        let failed = CachedResult::<u8>::with_failure(None, "boom".into(), at(2));
        let t = CachedResult::treatment(Some(failed), false, at(3), max);
        assert_eq!(t.state, TreatmentState::Error);
        assert!(t.result.is_none() && t.error.is_some());
    }

    #[test]
    fn un_echec_conserve_le_resultat_et_son_anciennete_sans_le_presenter_comme_recent() {
        let ok = CachedResult::success(7u8, at(0));
        let failed = CachedResult::with_failure(Some(ok), "registre HS".into(), at(5));
        let t = CachedResult::treatment(Some(failed), false, at(6), Duration::hours(24));
        assert_eq!(t.state, TreatmentState::Stale);
        assert_eq!(t.result, Some(7));
        assert_eq!(t.computed_at, Some(at(0)));
        assert_eq!(t.error.unwrap().message, "registre HS");
        // Une réussite ultérieure efface l'erreur.
        let again = CachedResult::success(8u8, at(7));
        assert_eq!(
            CachedResult::treatment(Some(again), false, at(8), Duration::hours(24)).state,
            TreatmentState::Available
        );
    }
}
