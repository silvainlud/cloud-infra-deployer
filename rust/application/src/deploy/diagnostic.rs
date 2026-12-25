//! Diagnostic en lecture seule d'une ressource déclarée : aucune écriture, aucun déploiement, jamais le jeton.

use super::ports::{CoolifyDeployer, CoolifyError};
use deployer_domain::deploy::Resource;
use std::fmt::Write;

/// Code HTTP lisible et cause probable.
fn verdict(e: &CoolifyError) -> String {
    match e {
        CoolifyError::Http { code, .. } => format!("HTTP {code}{}", e.hint()),
        CoolifyError::Unavailable(m) => format!("injoignable ou erreur 5xx ({m}). Indice : vérifier COOLIFY_<NOM>_URL (http(s)://hôte:port ; un suffixe /api est toléré), réseau entre le proxy et Coolify"),
        other => format!("erreur : {other}"),
    }
}

/// Rapport lisible et verdict (`true` si tout est en ordre).
pub async fn diagnose_resource(
    alias: &str,
    res: &Resource,
    coolify: &dyn CoolifyDeployer,
    base: &str,
    envs_path: &str,
) -> (bool, String) {
    let mut out = String::new();
    let mut ok = true;
    let _ = writeln!(
        out,
        "Ressource {alias} : serveur {}, uuid {}, variable {}\nCoolify : {base}",
        res.server, res.uuid, res.variable.name
    );
    let app_path = format!("/api/v1/applications/{}", res.uuid);
    let env_path = envs_path.replace("{uuid}", &res.uuid);

    let app_ok = match coolify.health(&res.uuid).await {
        Ok(status) => {
            let _ = writeln!(out, "1. GET {app_path} : HTTP 200, statut {status:?}");
            true
        }
        Err(e) => {
            ok = false;
            let _ = writeln!(out, "1. GET {app_path} : {}", verdict(&e));
            false
        }
    };
    match coolify.get_env(&res.uuid, &res.variable.name).await {
        Ok(Some(_)) => {
            let _ = writeln!(
                out,
                "2. GET {env_path} : HTTP 200, variable {} présente",
                res.variable.name
            );
        }
        Ok(None) => {
            let _ = writeln!(out, "2. GET {env_path} : HTTP 200, variable {} absente (elle sera créée au premier déploiement ; rollback impossible ce jour-là)", res.variable.name);
        }
        Err(e) => {
            ok = false;
            let _ = writeln!(out, "2. GET {env_path} : {}", verdict(&e));
        }
    }
    let conclusion = if ok {
        "Conclusion : lecture OK. L'écriture (PATCH/POST sur la même route) et le déploiement ne sont pas testés (lecture seule)."
    } else if !app_ok {
        "Conclusion : l'application n'est pas lisible : vérifier l'uuid dans deploy/ressources.yaml, l'URL et le jeton."
    } else {
        "Conclusion : l'application existe mais la route des variables échoue : adapter DEPLOY_COOLIFY_ENVS_PATH à cette version de Coolify."
    };
    let _ = writeln!(out, "{conclusion}");
    (ok, out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::deploy::fakes::FakeCoolify;
    use deployer_domain::deploy::ResourcesConfig;

    fn res() -> Resource {
        ResourcesConfig::parse("version: 1\nserveurs: { project: { coolify: PROJECT } }\nressources:\n  riftbound-api:\n    serveur: project\n    uuid: appuuid12345\n    depots: [a/b]\n    environnements: [production]\n    variable: { nom: TAG, valeur: '^[0-9.]+$' }\n")
            .unwrap()
            .resources
            .remove("riftbound-api")
            .unwrap()
    }

    #[tokio::test]
    async fn everything_readable_is_ok_and_nothing_is_written() {
        let f = FakeCoolify::new();
        f.set_env_value("appuuid12345", "TAG", "1.0");
        f.set_status("finished", "running:healthy");
        let (ok, out) = diagnose_resource(
            "riftbound-api",
            &res(),
            &f,
            "https://c.example",
            "/api/v1/applications/{uuid}/envs",
        )
        .await;
        assert!(ok, "{out}");
        assert!(
            out.contains("variable TAG présente")
                && out.contains("lecture OK")
                && out.contains("running:healthy"),
            "{out}"
        );
        assert!(
            f.calls().iter().all(|c| c.starts_with("get_env")),
            "{:?}",
            f.calls()
        );
    }

    #[tokio::test]
    async fn a_missing_variable_is_only_informational() {
        let f = FakeCoolify::new();
        let (ok, out) = diagnose_resource("riftbound-api", &res(), &f, "u", "/e/{uuid}").await;
        assert!(
            ok && out.contains("variable TAG absente") && out.contains("rollback impossible"),
            "{out}"
        );
    }

    #[tokio::test]
    async fn a_failing_envs_route_points_to_the_override_variable() {
        struct NoEnvs;
        #[async_trait::async_trait]
        impl CoolifyDeployer for NoEnvs {
            async fn get_env(&self, _: &str, _: &str) -> Result<Option<String>, CoolifyError> {
                Err(CoolifyError::Http {
                    code: 404,
                    op: "x".into(),
                    method: "GET".into(),
                    path: "/p".into(),
                    message: String::new(),
                })
            }
            async fn set_env(
                &self,
                _: &str,
                _: &str,
                _: &str,
                _: bool,
            ) -> Result<(), CoolifyError> {
                unreachable!()
            }
            async fn deploy(&self, _: &str) -> Result<String, CoolifyError> {
                unreachable!()
            }
            async fn deployment(
                &self,
                _: &str,
            ) -> Result<super::super::CoolifyDeployment, CoolifyError> {
                unreachable!()
            }
            async fn health(&self, _: &str) -> Result<String, CoolifyError> {
                Ok("running:healthy".into())
            }
        }
        let (ok, out) = diagnose_resource(
            "riftbound-api",
            &res(),
            &NoEnvs,
            "u",
            "/api/v1/autre/{uuid}/envs",
        )
        .await;
        assert!(!ok);
        assert!(
            out.contains("HTTP 404")
                && out.contains("DEPLOY_COOLIFY_ENVS_PATH")
                && out.contains("/api/v1/autre/appuuid12345/envs"),
            "{out}"
        );
        assert!(out.contains("la route des variables échoue"), "{out}");
    }

    #[tokio::test]
    async fn an_unreadable_application_suggests_checking_uuid_url_and_token() {
        struct Down;
        #[async_trait::async_trait]
        impl CoolifyDeployer for Down {
            async fn get_env(&self, _: &str, _: &str) -> Result<Option<String>, CoolifyError> {
                Err(CoolifyError::Unavailable("réseau".into()))
            }
            async fn set_env(
                &self,
                _: &str,
                _: &str,
                _: &str,
                _: bool,
            ) -> Result<(), CoolifyError> {
                unreachable!()
            }
            async fn deploy(&self, _: &str) -> Result<String, CoolifyError> {
                unreachable!()
            }
            async fn deployment(
                &self,
                _: &str,
            ) -> Result<super::super::CoolifyDeployment, CoolifyError> {
                unreachable!()
            }
            async fn health(&self, _: &str) -> Result<String, CoolifyError> {
                Err(CoolifyError::Http {
                    code: 401,
                    op: "x".into(),
                    method: "GET".into(),
                    path: "/p".into(),
                    message: String::new(),
                })
            }
        }
        let (ok, out) = diagnose_resource("riftbound-api", &res(), &Down, "u", "/e/{uuid}").await;
        assert!(
            !ok && out.contains("jeton Coolify refusé") && out.contains("vérifier l'uuid"),
            "{out}"
        );
    }
}
