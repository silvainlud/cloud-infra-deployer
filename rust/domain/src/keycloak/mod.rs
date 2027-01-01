//! Clients Keycloak : types purs (fichier central, `keycloak.yaml` de stack, clients observés), classification et rôles.
//!
//! Spécification : `docs/rust/KEYCLOAK-CLIENTS.md`. Rien ici ne fait d'entrée/sortie : la lecture de Keycloak est un port de la couche
//! application, la lecture des fichiers un adaptateur.

mod audit;
mod central;
mod classify;
mod ecriture;
mod icone_selfhst;
mod injection;
mod observed;
mod plan;
mod reprise;
mod resync;
mod roles;
mod secret;
mod stack_file;
mod validation;

pub use audit::{
    hacher, verifier_chaine, EntreeAudit, NouvelleEntree, DOMAINE_CLIENT, DOMAINE_CLUSTER,
};
pub use central::{CentralConfig, RealmCouvert, Seuils, ACCES_CLIENT_ID_PAR_DEFAUT};
pub use classify::{
    classify, Classe, ClientGere, Declarations, Declare, Protections, RaisonSysteme,
    BUILTIN_CLIENTS, DEPLOYER_UI_CLIENT, REALM_MASTER,
};
pub use ecriture::{
    a_adopter, a_creer, a_supprimer, ClientAAdopter, ClientACreer, ClientASupprimer,
};
pub use icone_selfhst::{
    noms_candidats as noms_icone_selfhst, urls_candidates as urls_icones_selfhst, ICONS_CDN,
};
pub use injection::{cibles, valeur_information, VariableCible};
pub use observed::{
    ClientObserve, Inventaire, InventaireRealm, LigneClient, RoleObserve, ATTR_GERE, ATTR_ID,
    ATTR_LOGO, ATTR_LOGO_SOURCE, ATTR_SYSTEME,
};
pub use plan::{
    logo_declare_et_stack, logo_declare_et_stack_depuis, planifier, planifier_avec_icones,
    souhaite, souhaite_depuis, Action, Ecart, LignePlan, Plan, RoleVoulu, Souhaite,
    VALIDITE_PLAN_MINUTES,
};
pub use reprise::{
    entree_minimale, reprendre, violations_yamllint, DetailClient, LigneRapport, Origine, Reprise,
    RoleClient,
};
pub use resync::{
    appliquer as appliquer_ecarts, comparer as comparer_fichier, entree_existante,
    remplacer_entree, EcartFichier, GenreEcart,
};
pub use roles::{requirement, KeycloakPolicy, KeycloakRole, Requirement};
pub use secret::Secret;
pub use stack_file::{
    client_integre, ClientDecl, Injection, Mapper, ModeLien, Prerequis, Profil, RoleAgrege,
    RoleDecl, RoleDetail, RolesDecl, StackFile, Urls, CLIENTS_INTEGRES, ROLES_RESERVES,
};
pub use validation::{
    origine_valide, uri_de_redirection_valide, valider_depot, Niveau, Probleme, INFORMATIONS,
};

/// Noms de pipelines Keycloak (toutes réservées à l'interface, jamais à un workflow GitHub).
pub const PIPELINE_LECTURE: &str = "keycloak-lecture";
/// Ajoute le lien d'un client à une ressource au brouillon (entrée `mode: observe` du keycloak.yaml) : aucune écriture dans Keycloak ni dans le dépôt.
pub const PIPELINE_LIEN: &str = "keycloak-lien-brouillon";
/// Plan sans écriture (valide, lit, compare ; empreinte et expiration).
pub const PIPELINE_PLAN: &str = "keycloak-plan";
/// Adopte un client existant (administrateur Keycloak).
pub const PIPELINE_ADOPTION: &str = "keycloak-adoption";
/// Supprime un client orphelin créé par le deployer (administrateur Keycloak, confirmation tapée).
pub const PIPELINE_SUPPRESSION: &str = "keycloak-suppression";
/// Ouvre l'étape finale d'une suppression : revérifie l'éligibilité, calcule l'impact, démarre le délai minimal (administrateur Keycloak).
pub const PIPELINE_SUPPRESSION_PREPARATION: &str = "keycloak-suppression-preparation";
/// Écrit les variables Keycloak dans les ressources Coolify (mode écriture seulement).
pub const PIPELINE_INJECTION: &str = "keycloak-injection";
/// Applique un plan précis (mode écriture seulement).
pub const PIPELINE_APPLICATION: &str = "keycloak-application";
/// Retire le brouillon d'un fichier.
pub const PIPELINE_LIEN_RETRAIT: &str = "keycloak-lien-retrait";
/// Propose les liens du brouillon en une pull request cloud-infra (branche `liens-keycloak/…`).
/// Resynchronisation d'un keycloak.yaml d'après l'instance (écarts, aperçu, brouillon).
pub const PIPELINE_RESYNC: &str = "keycloak-resync";
/// Pull request des liens du brouillon.
pub const PIPELINE_LIEN_PR: &str = "keycloak-lien-pull-request";

/// Mode d'écriture du service (`DEPLOYER_KEYCLOAK_MODE`, réglé dans Coolify, jamais dans le dépôt).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// Fonctionnalité désactivée : aucun appel à Keycloak.
    Off,
    /// Inventaire et plans seulement (défaut).
    #[default]
    Lecture,
    /// Écritures permises (étapes suivantes ; rien n'est écrit à ce jour).
    Ecriture,
}

impl Mode {
    pub fn parse(v: Option<&str>) -> Result<Self, String> {
        match v.map(|s| s.trim().to_lowercase()).as_deref() {
            None | Some("") | Some("lecture") => Ok(Mode::Lecture),
            Some("off") => Ok(Mode::Off),
            Some("ecriture") | Some("écriture") => Ok(Mode::Ecriture),
            Some(autre) => Err(format!(
                "DEPLOYER_KEYCLOAK_MODE invalide : {autre:?} (off, lecture ou ecriture attendu)"
            )),
        }
    }
}

/// Nom de realm admissible : lettres, chiffres, point, tiret, souligné (liste blanche contre toute injection dans une URL).
pub fn realm_valide(nom: &str) -> bool {
    !nom.is_empty()
        && nom.len() <= 64
        && nom
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !nom.starts_with('.')
        && !nom.contains("..")
}

/// `Silvain.Eu` → `SILVAIN_EU` (suffixe des variables `KEYCLOAK_ACCES_<REALM>_…`).
pub fn realm_env_key(nom: &str) -> String {
    nom.chars()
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
    fn mode_par_defaut_et_valeurs() {
        assert_eq!(Mode::parse(None), Ok(Mode::Lecture));
        assert_eq!(Mode::parse(Some("off")), Ok(Mode::Off));
        assert_eq!(Mode::parse(Some("Ecriture")), Ok(Mode::Ecriture));
        assert!(Mode::parse(Some("write")).is_err());
    }

    #[test]
    fn realms_valides_et_cle_d_environnement() {
        for ok in ["Silvain.Eu", "headScale.silvain.eu", "riftbound"] {
            assert!(realm_valide(ok), "{ok}");
        }
        for ko in ["", "a/b", "a b", "..", "a..b", ".a", "a?b=c", "é"] {
            assert!(!realm_valide(ko), "{ko}");
        }
        assert_eq!(realm_env_key("Silvain.Eu"), "SILVAIN_EU");
        assert_eq!(
            realm_env_key("headScale.silvain.eu"),
            "HEADSCALE_SILVAIN_EU"
        );
    }
}
