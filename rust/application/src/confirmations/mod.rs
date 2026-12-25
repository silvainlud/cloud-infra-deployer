//! Onglet « Confirmations » : confirmer ou infirmer les éléments « à confirmer » de cloud-infra, brouillon partagé, puis pull request.
//!
//! Le dépôt cloud-infra n'est jamais écrit : il est lu (`ConfigSource`), les décisions s'accumulent dans un brouillon (`DraftStore`)
//! et seul le port `PullRequestPublisher` les propose, sous forme de branche, de commit et de pull request.

pub mod fakes;
mod ports;
mod service;

pub use ports::{
    ConfigSource, DraftStore, FileChange, ProposedPullRequest, Proposal, PublishError,
    PublisherStatus, PullRequestPublisher, SourceFile, StoredDecision,
};
pub use service::{
    ConfirmationService, DraftSummary, FileDiff, ItemState, ItemView, Overview, ProposeError,
};

#[cfg(test)]
mod tests;
