//! Port Zerobyte (jobs `files`). Rempli à l'étape suivante.

use super::sync::Synchro;
use async_trait::async_trait;

#[async_trait]
pub trait ZerobytePort: Send + Sync {}

pub(super) async fn sync_files(_s: &mut Synchro<'_>) {}
