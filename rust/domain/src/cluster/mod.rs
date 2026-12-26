//! Clusters redémarrables par le deployer : définition déclarative, états, plan (spec `docs/rust/CLUSTERS-REDEMARRAGE.md`).

mod definition;
mod plan;

pub use definition::{
    avec_hote, hote_sonde_admis, nom_valide, url_sonde_valide, Cluster, Compatibilite, Controle,
    Delais, Droits, Groupe, Impact, JsonAttendu, Membre, Mode, Ordre, Ressource, Role, Seuils,
    OPERATIONS_PAR_JOUR_MAX,
};
pub use plan::{
    cle_exclusion, conflits_du_cluster, en_conflit, familles_de, meme_mineure, planifier,
    version_d_image, ActionMembre, ControleEvalue, EtatCluster, EtatControle, EtatGlobal,
    EtatMembre, PlanRedemarrage, RefusPlan, RessourcePlanifiee,
};

/// État d'un cluster (lecture seule, ouverte au rôle lecteur, parallélisable).
pub const PIPELINE_CLUSTER_LECTURE: &str = "cluster-lecture";
/// Redémarrage ou redéploiement membre par membre (administrateur, ré-authentification, mode d'écriture).
pub const PIPELINE_CLUSTER_REDEMARRAGE: &str = "cluster-redemarrage";

/// Mode d'écriture des clusters (`DEPLOYER_CLUSTER_MODE`, surchargeable par cluster, réglé dans Coolify, jamais dans le dépôt).
pub use crate::keycloak::Mode as ModeEcriture;

/// Mot à retaper pour confirmer.
pub fn mot_de_confirmation(m: Mode) -> &'static str {
    m.nom()
}
