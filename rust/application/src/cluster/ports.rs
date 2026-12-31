//! Ports du redémarrage de clusters (spec `docs/rust/CLUSTERS-REDEMARRAGE.md` §12) : dépôt des définitions, surface Coolify minimale,
//! évaluation des contrôles typés. Aucun n'accepte de commande libre ni d'uuid saisi par l'utilisateur.

use crate::deploy::{CoolifyDeployment, CoolifyError};
use async_trait::async_trait;
use deployer_domain::cluster::{Cluster, Controle, EtatControle};
use std::collections::BTreeMap;

/// Ressource Coolify d'une stack, résolue par son `.coolify.yaml` (équipe = suffixe de `COOLIFY_<NOM>_*`).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Liaison {
    pub equipe: String,
    pub uuid: String,
    /// `application`, `service` ou `database`.
    pub kind: String,
}

/// Définitions lues dans le dépôt : un fichier invalide est rapporté, jamais ignoré en silence.
#[derive(Debug, Clone, Default)]
pub struct ClustersLus {
    pub clusters: BTreeMap<String, Cluster>,
    pub problemes: Vec<String>,
}

#[async_trait]
pub trait DepotClusters: Send + Sync {
    async fn lire(&self) -> ClustersLus;
    /// Stack → liaison, pour les ressources de la définition (une stack sans liaison est absente).
    async fn liaisons(&self, c: &Cluster) -> BTreeMap<String, Liaison>;
    /// Dernier commit de `main` touchant les dossiers du cluster (indicateur de retard de déploiement) ; `None` si inconnu.
    async fn dernier_commit(&self, _c: &Cluster) -> Option<String> {
        None
    }
}

/// État d'une ressource Coolify.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct StatutRessource {
    /// Ex. `running:healthy`.
    pub statut: String,
    pub commit: Option<String>,
    /// « Automatic Deploy » : `None` si l'API ne le dit pas.
    pub deploiement_auto: Option<bool>,
    /// Pourquoi `deploiement_auto` est inconnu (route interrogée, champ absent, valeur inattendue) ; `None` quand il est connu.
    pub deploiement_auto_cause: Option<String>,
}

/// Surface Coolify du redémarrage : redémarrer, déployer, lire. Rien d'autre. Un seul jeton par équipe (`COOLIFY_<NOM>_TOKEN`).
#[async_trait]
pub trait CoolifyCluster: Send + Sync {
    /// « Redémarrer » une ressource = la **redéployer** dans Coolify (déploiement forcé : conteneurs recréés, pas un simple reboot). Renvoie l'uuid
    /// du déploiement créé, que l'appelant suit jusqu'à son état final.
    async fn redemarrer(&self, l: &Liaison) -> Result<Option<String>, CoolifyError>;
    async fn statut_deploiement(
        &self,
        l: &Liaison,
        deploiement: &str,
    ) -> Result<CoolifyDeployment, CoolifyError>;
    async fn statut_ressource(&self, l: &Liaison) -> Result<StatutRessource, CoolifyError>;
    /// Déploiements en file ou en cours pour cette ressource.
    async fn deploiements_en_cours(&self, l: &Liaison) -> Result<usize, CoolifyError>;
}

/// Évalue un contrôle typé `http` ou `metrique` (GET, sans redirection, hôtes bornés). `coolify_sante` n'y passe pas.
#[async_trait]
pub trait Controles: Send + Sync {
    /// `taille_groupe` : valeur attendue d'une métrique `valeur: taille_groupe`.
    async fn evaluer(&self, c: &Controle, taille_groupe: usize) -> EtatControle;
    /// Version en marche d'un membre (`http://<hote>:<port><source>`, champ `version`), `None` si non mesurable.
    async fn version_en_marche(&self, _hote: &str, _source: &str) -> Option<String> {
        None
    }
}
