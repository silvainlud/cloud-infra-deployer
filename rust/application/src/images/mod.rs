//! Évolution de la page Images Docker (spec `docs/rust/IMAGES-DOCKER-EVOLUTION.md`).

pub mod cache;
pub mod ports;
pub mod service;

pub use cache::MemoryImageCache;
pub use ports::{
    DockerImageRegistry, ImageCache, ImageScanner, ImageVariables, ManagedApplication, VariableLookup,
};
pub use service::{ImagesConfig, ImagesService, Note, NoteLevel, PlannedScan, Preparation};

#[cfg(test)]
mod tests;
