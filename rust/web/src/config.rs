//! Configuration par variables d'environnement.

use deployer_adapters::oidc::OidcConfig;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct Config {
    pub listen: String,
    pub infra_dir: PathBuf,
    pub data_dir: PathBuf,
    /// Base SQLite (`DEPLOYER_DB_PATH`, défaut `<data_dir>/deployer.db`).
    pub db_path: PathBuf,
    /// Conservation des runs, en jours (`DEPLOYER_RETENTION_DAYS`, défaut 90).
    pub retention_days: i64,
    pub web_dist: PathBuf,
    pub oidc: Option<OidcConfig>,
    /// Mode développement : aucune authentification, identité fixe opérateur. Refusé sans `DEPLOYER_AUTH_DEV=1` explicite.
    pub auth_dev: bool,
    pub viewer_groups: Vec<String>,
    pub operator_groups: Vec<String>,
    pub secure_cookies: bool,
    /// Durée maximale d'une intention de validation, sans réutilisation entre actions.
    pub step_up_ttl: Duration,
    /// Valeur exacte d'ACR que Keycloak doit retourner pour une validation renforcée.
    pub step_up_acr: String,
    pub version: String,
}

fn list(name: &str, default: &str) -> Vec<String> {
    std::env::var(name)
        .unwrap_or_else(|_| default.to_string())
        .split(',')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Aide affichée quand le dépôt cloud-infra (dossier `src/`) est introuvable ; `None` si tout va bien. `synchro` : `DEPLOYER_REPO_GIT_URL`
/// est défini, donc `dir` est le lien `current` que la synchronisation intégrée doit créer (sinon c'est `CLOUD_INFRA_DIR` lui-même).
pub fn infra_dir_problem(dir: &Path, synchro: bool) -> Option<String> {
    if dir.join("src").is_dir() {
        return None;
    }
    let raison = if dir.exists() {
        "ne contient pas de dossier `src/`"
    } else {
        "n'existe pas"
    };
    let conseil = if synchro {
        "La synchronisation intégrée (DEPLOYER_REPO_GIT_URL) n'a pas produit de clone : lire l'erreur de la première synchronisation \
         juste avant, puis vérifier DEPLOYER_REPO_GIT_TOKEN (lecture de cloud-infra), l'adresse et que CLOUD_INFRA_DIR (dossier de \
         travail du clone, lien `current` créé dedans) est inscriptible par l'utilisateur du conteneur. « Synchroniser maintenant » réessaie."
    } else {
        "Aucune synchronisation n'est configurée (DEPLOYER_REPO_GIT_URL absent) : pour que le service clone cloud-infra lui-même, définir \
         DEPLOYER_REPO_GIT_URL (https://github.com/<propriétaire>/cloud-infra.git), DEPLOYER_REPO_GIT_TOKEN et CLOUD_INFRA_DIR (dossier de \
         travail inscriptible, ex. /data/repo) ; sinon, CLOUD_INFRA_DIR doit désigner un clone existant (chemin absolu, ex. \
         CLOUD_INFRA_DIR=$HOME/cloud-infra ; `make rust-run` le déduit de ../cloud-infra)."
    };
    Some(format!(
        "dépôt cloud-infra introuvable : {} {raison}. {conseil}",
        dir.display()
    ))
}

/// `DEPLOYER_RETENTION_DAYS` : entier positif, 90 par défaut.
pub fn retention_days(v: Option<&str>) -> Result<i64, String> {
    match v {
        None => Ok(90),
        Some(s) => s
            .trim()
            .parse::<i64>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| {
                format!("DEPLOYER_RETENTION_DAYS invalide : {s:?} (entier positif attendu)")
            }),
    }
}

fn step_up_ttl(v: Option<&str>) -> Result<Duration, String> {
    let seconds = match v {
        None => 300,
        Some(s) => s
            .trim()
            .parse::<u64>()
            .ok()
            .filter(|seconds| (1..=3600).contains(seconds))
            .ok_or_else(|| {
                "DEPLOYER_STEP_UP_TTL_SECONDS invalide : entier entre 1 et 3600 attendu".to_string()
            })?,
    };
    Ok(Duration::from_secs(seconds))
}

fn step_up_acr(v: Option<&str>) -> Result<String, String> {
    match v {
        None => Ok("2".into()),
        Some(value) if !value.is_empty() && value.len() <= 128 && !value.chars().any(char::is_whitespace) => {
            Ok(value.into())
        }
        Some(_) => Err("DEPLOYER_STEP_UP_ACR invalide : valeur non vide sans espaces, de 128 caractères au maximum".into()),
    }
}

fn optional_env(name: &str) -> Result<Option<String>, String> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(format!("{name} invalide : UTF-8 attendu")),
    }
}

impl Config {
    pub fn from_env() -> Result<Self, String> {
        let get = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
        let auth_dev = get("DEPLOYER_AUTH_DEV").as_deref() == Some("1");
        let oidc = match (
            get("OIDC_ISSUER"),
            get("OIDC_CLIENT_ID"),
            get("OIDC_REDIRECT_URL"),
        ) {
            (Some(issuer), Some(client_id), Some(redirect_url)) => Some(OidcConfig {
                issuer,
                client_id,
                client_secret: get("OIDC_CLIENT_SECRET"),
                redirect_url,
                groups_claim: get("OIDC_GROUPS_CLAIM").unwrap_or_else(|| "groups".into()),
            }),
            _ => None,
        };
        if oidc.is_none() && !auth_dev {
            return Err("authentification requise : définir OIDC_ISSUER, OIDC_CLIENT_ID et OIDC_REDIRECT_URL (ou DEPLOYER_AUTH_DEV=1 en local uniquement)".into());
        }
        let secure_cookies = oidc
            .as_ref()
            .map(|o| o.redirect_url.starts_with("https://"))
            .unwrap_or(false);
        let data_dir: PathBuf = get("DEPLOYER_DATA_DIR")
            .unwrap_or_else(|| "/data".into())
            .into();
        let db_path = get("DEPLOYER_DB_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| data_dir.join("deployer.db"));
        let retention_days = retention_days(get("DEPLOYER_RETENTION_DAYS").as_deref())?;
        // Une variable explicitement vide est une erreur et ne doit pas revenir silencieusement au défaut.
        let configured_ttl = optional_env("DEPLOYER_STEP_UP_TTL_SECONDS")?;
        let configured_acr = optional_env("DEPLOYER_STEP_UP_ACR")?;
        let step_up_ttl = step_up_ttl(configured_ttl.as_deref())?;
        let step_up_acr = step_up_acr(configured_acr.as_deref())?;
        Ok(Self {
            listen: get("DEPLOYER_LISTEN").unwrap_or_else(|| "0.0.0.0:8080".into()),
            infra_dir: get("CLOUD_INFRA_DIR")
                .unwrap_or_else(|| "/cloud-infra".into())
                .into(),
            data_dir,
            db_path,
            retention_days,
            web_dist: get("DEPLOYER_WEB_DIST")
                .unwrap_or_else(|| "/app/web".into())
                .into(),
            oidc,
            auth_dev,
            viewer_groups: list("DEPLOYER_VIEWER_GROUPS", "deployer-viewers"),
            operator_groups: list("DEPLOYER_OPERATOR_GROUPS", "deployer-admins"),
            secure_cookies,
            step_up_ttl,
            step_up_acr,
            version: get("DEPLOYER_VERSION").unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retention_defaults_to_90_days_and_refuses_nonsense() {
        assert_eq!(retention_days(None), Ok(90));
        assert_eq!(retention_days(Some("30")), Ok(30));
        for bad in ["0", "-3", "abc", ""] {
            assert!(
                retention_days(Some(bad))
                    .unwrap_err()
                    .contains("DEPLOYER_RETENTION_DAYS"),
                "{bad}"
            );
        }
    }

    #[test]
    fn step_up_configuration_is_bounded_and_explicit() {
        assert_eq!(step_up_ttl(None), Ok(Duration::from_secs(300)));
        assert_eq!(step_up_ttl(Some("120")), Ok(Duration::from_secs(120)));
        for bad in ["", "0", "-1", "3601", "abc", "18446744073709551616"] {
            assert!(step_up_ttl(Some(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(step_up_acr(None), Ok("2".into()));
        assert_eq!(
            step_up_acr(Some("deployer-step-up")),
            Ok("deployer-step-up".into())
        );
        for bad in ["", "2 3", "2\n", " 2", &"x".repeat(129)] {
            assert!(step_up_acr(Some(bad)).is_err(), "{bad:?}");
        }
    }

    fn dossier_temp(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deployer-cfg-{}-{nom}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn depot_absent_donne_une_aide() {
        let d = dossier_temp("absent").join("inexistant");
        let msg = infra_dir_problem(&d, false).expect("problème attendu");
        assert!(msg.contains("n'existe pas") && msg.contains("CLOUD_INFRA_DIR"));
        assert!(msg.contains("DEPLOYER_REPO_GIT_URL") && !msg.contains("monter"));
    }

    #[test]
    fn depot_absent_avec_synchro_parle_du_clone() {
        let d = dossier_temp("synchro").join("current");
        let msg = infra_dir_problem(&d, true).expect("problème attendu");
        assert!(
            msg.contains("DEPLOYER_REPO_GIT_TOKEN") && msg.contains("première synchronisation")
        );
        assert!(!msg.contains("absent"));
    }

    #[test]
    fn depot_sans_src_donne_une_aide() {
        let d = dossier_temp("sans-src");
        let msg = infra_dir_problem(&d, false).expect("problème attendu");
        assert!(msg.contains("src/"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn depot_valide_ne_signale_rien() {
        let d = dossier_temp("ok");
        std::fs::create_dir_all(d.join("src")).unwrap();
        assert!(infra_dir_problem(&d, true).is_none());
        let _ = std::fs::remove_dir_all(d);
    }
}
