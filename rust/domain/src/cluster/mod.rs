//! Clusters redémarrables par le deployer : définition déclarative, états, plan (spec `docs/rust/CLUSTERS-REDEMARRAGE.md`).

mod definition;
mod plan;

pub use definition::{
    avec_hote, hote_sonde_admis, nom_valide, url_sonde_valide, Cluster, Compatibilite, Controle,
    Delais, Droits, Groupe, Impact, JsonAttendu, Membre, Mode, Ordre, Ressource, Role, Seuils,
    Surveillance, OPERATIONS_PAR_JOUR_MAX,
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

/// Droit exigé pour une pipeline `cluster-*` : toute pipeline inconnue de ce préfixe exige l'administrateur (refus par défaut) ;
/// `cluster-lecture` est ouverte aux lecteurs. `None` : ce n'est pas une pipeline de cluster.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Exigence {
    Lecteur,
    Administrateur,
}

pub fn exigence(pipeline: &str) -> Option<Exigence> {
    if !pipeline.starts_with("cluster-") {
        return None;
    }
    Some(if pipeline == PIPELINE_CLUSTER_LECTURE {
        Exigence::Lecteur
    } else {
        Exigence::Administrateur
    })
}

/// `deployer-keycloak` → `DEPLOYER_KEYCLOAK` : suffixe des variables `DEPLOYER_CLUSTER_<NOM>_…`.
pub fn cle_env(cluster: &str) -> String {
    cluster
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exigences_et_cle_d_environnement() {
        assert_eq!(exigence("cluster-lecture"), Some(Exigence::Lecteur));
        assert_eq!(
            exigence("cluster-redemarrage"),
            Some(Exigence::Administrateur)
        );
        assert_eq!(exigence("cluster-nouvelle"), Some(Exigence::Administrateur));
        assert_eq!(exigence("keycloak-lecture"), None);
        assert_eq!(cle_env("pg-replica"), "PG_REPLICA");
    }
}
