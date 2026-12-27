use crate::identity::Identity;

/// Rôle Keycloak du deployer, **distinct** du rôle opérateur historique (`deployer-admins` n'a pas ces droits : séparation des tâches).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum KeycloakRole {
    /// Planifier, appliquer un plan, lier.
    Operator,
    /// Adoption, suppression, rotation, audit.
    Admin,
}

#[derive(Debug, Clone, Default)]
pub struct KeycloakPolicy {
    pub operator_groups: Vec<String>,
    pub admin_groups: Vec<String>,
}

impl KeycloakPolicy {
    pub fn role_for(&self, who: &Identity) -> Option<KeycloakRole> {
        let has = |list: &[String]| {
            who.groups.iter().any(|g| {
                list.iter()
                    .any(|x| x.trim_start_matches('/') == g.trim_start_matches('/'))
            })
        };
        if has(&self.admin_groups) {
            Some(KeycloakRole::Admin)
        } else if has(&self.operator_groups) {
            Some(KeycloakRole::Operator)
        } else {
            None
        }
    }
}

/// Droit exigé pour lancer une pipeline Keycloak.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Requirement {
    /// Rôle lecteur du deployer (pipeline de lecture seule).
    Viewer,
    Keycloak(KeycloakRole),
}

/// Droit exigé pour une pipeline donnée ; `None` si ce n'est pas une pipeline Keycloak (droits habituels).
/// Toute pipeline `keycloak-*` inconnue exige l'administrateur Keycloak (refus par défaut).
pub fn requirement(pipeline: &str) -> Option<Requirement> {
    if !pipeline.starts_with("keycloak-") {
        return None;
    }
    Some(match pipeline {
        super::PIPELINE_LECTURE => Requirement::Viewer,
        super::PIPELINE_PLAN
        | super::PIPELINE_APPLICATION
        | super::PIPELINE_INJECTION
        | super::PIPELINE_LIEN
        | super::PIPELINE_LIEN_RETRAIT
        | super::PIPELINE_RESYNC
        | super::PIPELINE_LIEN_PR => Requirement::Keycloak(KeycloakRole::Operator),
        _ => Requirement::Keycloak(KeycloakRole::Admin),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn qui(groups: &[&str]) -> Identity {
        Identity {
            subject: "s".into(),
            name: "n".into(),
            email: None,
            picture: None,
            groups: groups.iter().map(|g| g.to_string()).collect(),
        }
    }

    #[test]
    fn les_operateurs_historiques_n_ont_pas_le_droit_keycloak() {
        let p = KeycloakPolicy {
            operator_groups: vec!["deployer-keycloak".into()],
            admin_groups: vec!["deployer-keycloak-admin".into()],
        };
        assert_eq!(p.role_for(&qui(&["deployer-admins"])), None);
        assert_eq!(
            p.role_for(&qui(&["/deployer-keycloak"])),
            Some(KeycloakRole::Operator)
        );
        assert_eq!(
            p.role_for(&qui(&["deployer-keycloak", "deployer-keycloak-admin"])),
            Some(KeycloakRole::Admin)
        );
    }

    #[test]
    fn exigences_par_pipeline() {
        assert_eq!(requirement("deploiement"), None);
        assert_eq!(requirement("keycloak-lecture"), Some(Requirement::Viewer));
        assert_eq!(
            requirement("keycloak-lien-brouillon"),
            Some(Requirement::Keycloak(KeycloakRole::Operator))
        );
        assert_eq!(
            requirement("keycloak-nouvelle"),
            Some(Requirement::Keycloak(KeycloakRole::Admin))
        );
    }
}
