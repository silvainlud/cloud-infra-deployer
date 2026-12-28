//! Redémarrage de clusters (spec `docs/rust/CLUSTERS-REDEMARRAGE.md`) : ports, service, pipelines, doublures en mémoire.

mod fake;
mod pipelines;
mod ports;
mod service;
mod surveillance;

pub use fake::{
    CommandeMonde, ComportementMonde, FakeControles, FakeCoolifyCluster, FakeDepotClusters, Monde,
};
pub use pipelines::{ClusterGithubPipeline, ClusterReadPipeline, ClusterRestartPipeline};
pub use ports::{ClustersLus, Controles, CoolifyCluster, DepotClusters, Liaison, StatutRessource};
pub use service::{
    nom_etape, ClusterService, ConfigCluster, Demande, DerniereOperation, EnOperation,
    SnapshotRedemarrage, VueCluster, VueMembre, VueRessource, DELAI_APRES_MODIFICATION,
    INTERVALLE_LECTURE, PHASE_ACTION, PHASE_CONTROLES, PHASE_CONVERGENCE, PHASE_SANTE,
    PHASE_STABILISATION, TOUR,
};
pub use surveillance::{Verification, VueSurveillance};
