//! Évolution de la page Images Docker (spec `docs/rust/IMAGES-DOCKER-EVOLUTION.md`).

pub mod cache;
pub mod pipelines;
pub mod ports;
pub mod service;
pub mod wizard;

pub use cache::MemoryImageCache;
pub use pipelines::{
    parse_scan_concurrency, ChildRuns, ChildRunsHandle, ImagesAnalysePipeline, ImagesScanPipeline,
    RunServiceChildren, PIPELINE_ANALYSE, PIPELINE_SCAN,
};
pub use ports::{
    DockerImageRegistry, ImageCache, ImageFiles, ImageHistory, ImageScanner, ImageVariables,
    ManagedApplication, VariableLookup,
};
pub use service::{ImagesConfig, ImagesService, Note, NoteLevel, PlannedScan, Preparation};
pub use wizard::{WizardCandidate, WizardEntry, WizardPreview, WizardRequest, WizardSelection};

#[cfg(test)]
pub(crate) mod tests;
