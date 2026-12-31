//! Inventaire des tâches pour les droits par périmètre (DROITS-PERIMETRES.md §4, §7) : permission requise et impact déclarés
//! par pipeline. **Une pipeline absente de cette table est non classée et refusée** en modèle périmétré.

use deployer_domain::access::Permission;

/// Ce qu'une tâche exige de l'utilisateur qui la lance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PipelineAccess {
    /// Non classée : refusée.
    Unclassified,
    /// Droit global (sans périmètre) ; la tâche n'est visible dans les exécutions qu'avec `admin.pipelines`.
    Global(Permission),
    /// Droit périmétré sur des références `<serveur>/<chemin>[#service]` du catalogue : toutes doivent se résoudre.
    Scoped {
        permission: Permission,
        refs: Vec<String>,
    },
    /// Droit périmétré sur la stack principale d'une ressource de `ressources.yaml` désignée par son alias, à l'endroit `param`
    /// des paramètres (chemin séparé par des points). Alias → équipe Coolify + uuid → `.coolify.yaml` → stack ; sinon non résolu.
    Alias {
        permission: Permission,
        param: &'static str,
    },
    /// Opération sur tout le dépôt : l'impact est l'ensemble des stacks principales du catalogue (toutes résolues).
    AllStacks(Permission),
}

pub fn pipeline_access(pipeline: &str, _params: &serde_json::Value) -> PipelineAccess {
    use crate::task_pipelines::{COMPLIANCE_PR, CONFIRMATIONS_PR, DEPOT_SYNC};
    use PipelineAccess::*;
    match pipeline {
        "verification-coherence" | DEPOT_SYNC => Global(Permission::AdminPipelines),
        CONFIRMATIONS_PR => Global(Permission::ConfirmationsWrite),
        COMPLIANCE_PR => Global(Permission::CoolifyLinksWrite),
        crate::deploy::github_pipelines::TRAEFIK_SYNC
        | crate::deploy::github_pipelines::TRAEFIK_RESTORE
        | crate::deploy::github_pipelines::TRAEFIK_PROXY => Global(Permission::AdminTraefik),
        crate::deploy::github_pipelines::DEPLOY | crate::deploy::UNLOCK => Alias {
            permission: Permission::ApplicationsOperate,
            param: "ressource",
        },
        crate::deploy::github_pipelines::CRONS_SYNC => Alias {
            permission: Permission::CronsOperate,
            param: "plan.ressource",
        },
        crate::deploy::READ_APPLICATIONS => AllStacks(Permission::ApplicationsRead),
        crate::backups::overview::PIPELINE_ID => AllStacks(Permission::BackupsOperate),
        crate::backups::overview::READ_PIPELINE_ID => AllStacks(Permission::BackupsRead),
        // Analyses d'images : travaillent sur toutes les utilisations d'images du dépôt.
        crate::images::pipelines::PIPELINE_ANALYSE | crate::images::pipelines::PIPELINE_SCAN => {
            AllStacks(Permission::DockerImagesOperate)
        }
        // Relecture de l'inventaire Keycloak (lecture seule, tous les realms couverts).
        deployer_domain::keycloak::PIPELINE_LECTURE => AllStacks(Permission::KeycloakRead),
        // Écritures Keycloak : mêmes niveaux que le modèle historique (opérateur : plan, application, injection, liens, resynchronisation ;
        // administrateur : adoption, suppression). L'impact porte sur **toutes** les stacks (aucune résolution par client à ce jour) :
        // il faut donc le droit sur toutes, ou `tous`. La ré-authentification récente et le step-up restent exigés par la route.
        deployer_domain::keycloak::PIPELINE_PLAN
        | deployer_domain::keycloak::PIPELINE_APPLICATION
        | deployer_domain::keycloak::PIPELINE_INJECTION
        | deployer_domain::keycloak::PIPELINE_LIEN
        | deployer_domain::keycloak::PIPELINE_LIEN_RETRAIT
        | deployer_domain::keycloak::PIPELINE_RESYNC
        | deployer_domain::keycloak::PIPELINE_LIEN_PR => AllStacks(Permission::KeycloakOperate),
        deployer_domain::keycloak::PIPELINE_ADOPTION
        | deployer_domain::keycloak::PIPELINE_SUPPRESSION
        | deployer_domain::keycloak::PIPELINE_SUPPRESSION_PREPARATION => {
            AllStacks(Permission::KeycloakAdmin)
        }
        _ => Unclassified,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn unknown_and_unmigrated_pipelines_are_unclassified() {
        for p in [
            "",
            "inconnue",
            "keycloak-inconnue",
            "cluster-redemarrage",
            "deploiement-retour-arriere",
        ] {
            assert_eq!(
                pipeline_access(p, &json!({})),
                PipelineAccess::Unclassified,
                "{p}"
            );
        }
    }

    #[test]
    fn run_visibility_needs_every_impact_and_hides_unknown_ones() {
        use crate::RunVisibility;
        use deployer_domain::{Run, Trigger};
        let run = |impact: Option<Vec<&str>>| {
            Run::new(
                "r".into(),
                "p",
                Trigger {
                    kind: "manual".into(),
                    actor: "a".into(),
                },
                chrono::Utc::now(),
            )
            .with_impact(impact.map(|v| v.into_iter().map(String::from).collect()))
        };
        let only = |names: &[&str], unscoped: bool| RunVisibility {
            allowed: Some(names.iter().map(|s| s.to_string()).collect()),
            include_unscoped: unscoped,
        };
        assert!(only(&["losc"], false).admits(&run(Some(vec!["losc"]))));
        assert!(
            !only(&["losc"], false).admits(&run(Some(vec!["losc", "rcl"]))),
            "un impact non autorisé suffit à masquer"
        );
        assert!(only(&["losc", "rcl"], false).admits(&run(Some(vec!["losc", "rcl"]))));
        // global ou inconnu : jamais visible sans droit explicite, même avec `tous`
        let tous = RunVisibility {
            allowed: None,
            include_unscoped: false,
        };
        assert!(!tous.admits(&run(None)) && !tous.admits(&run(Some(vec![]))));
        assert!(tous.admits(&run(Some(vec!["x"]))));
        assert!(only(&[], true).admits(&run(None)));
        assert!(!only(&[], true).admits(&run(Some(vec!["losc"]))));
    }

    #[test]
    fn keycloak_writes_keep_the_historical_levels() {
        use deployer_domain::keycloak::*;
        use deployer_domain::keycloak::{requirement, KeycloakRole, Requirement};
        for p in [
            PIPELINE_PLAN,
            PIPELINE_APPLICATION,
            PIPELINE_INJECTION,
            PIPELINE_LIEN,
            PIPELINE_LIEN_RETRAIT,
            PIPELINE_RESYNC,
            PIPELINE_LIEN_PR,
            PIPELINE_ADOPTION,
            PIPELINE_SUPPRESSION,
            PIPELINE_SUPPRESSION_PREPARATION,
        ] {
            let want = match requirement(p) {
                Some(Requirement::Keycloak(KeycloakRole::Admin)) => Permission::KeycloakAdmin,
                Some(Requirement::Keycloak(KeycloakRole::Operator)) => Permission::KeycloakOperate,
                other => panic!("{p}: {other:?}"),
            };
            assert_eq!(
                pipeline_access(p, &json!({})),
                PipelineAccess::AllStacks(want),
                "{p}"
            );
        }
    }

    #[test]
    fn global_and_whole_repo_pipelines_are_declared() {
        assert_eq!(
            pipeline_access("traefik-synchronisation", &json!({})),
            PipelineAccess::Global(Permission::AdminTraefik)
        );
        assert_eq!(
            pipeline_access("liens-coolify-pull-request", &json!({})),
            PipelineAccess::Global(Permission::CoolifyLinksWrite)
        );
        assert_eq!(
            pipeline_access("sauvegardes-sync", &json!({})),
            PipelineAccess::AllStacks(Permission::BackupsOperate)
        );
    }
}
