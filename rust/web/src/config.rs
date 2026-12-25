//! Configuration par variables d'environnement.

use deployer_adapters::oidc::OidcConfig;
use std::path::{Path, PathBuf};

/// Rôle du processus (`DEPLOYER_MODE`) : l'interface et le proxy de déploiement vivent dans deux stacks distinctes
/// (interface derrière le VPN, proxy exposé à GitHub) ou ensemble (`all`, défaut).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Interface, `/api/*` et `/auth/*` seulement : ni `DEPLOY_OWNER_IDS` ni jeton de déploiement exigés.
    Ui,
    /// Proxy `/v1/*` seul sur `DEPLOY_LISTEN` (défaut 8081) : pas de Keycloak.
    Gateway,
    /// Les deux (comportement historique).
    All,
}

impl Mode {
    /// `None` ou vide : `all`. Toute autre valeur que `ui`, `gateway`, `all` est refusée (pas de repli silencieux).
    pub fn parse(v: Option<&str>) -> Result<Self, String> {
        match v.map(str::trim).filter(|s| !s.is_empty()) {
            None | Some("all") => Ok(Self::All),
            Some("ui") => Ok(Self::Ui),
            Some("gateway") => Ok(Self::Gateway),
            Some(o) => Err(format!(
                "DEPLOYER_MODE invalide : {o:?} (ui, gateway ou all attendu)"
            )),
        }
    }

    pub fn from_env() -> Result<Self, String> {
        Self::parse(std::env::var("DEPLOYER_MODE").ok().as_deref())
    }
}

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

/// Aide affichée quand le dépôt cloud-infra (dossier `src/`) est introuvable ; `None` si tout va bien.
pub fn infra_dir_problem(dir: &Path) -> Option<String> {
    if dir.join("src").is_dir() {
        return None;
    }
    let raison = if dir.exists() {
        "ne contient pas de dossier `src/`"
    } else {
        "n'existe pas"
    };
    Some(format!(
        "dépôt cloud-infra introuvable : {} {raison}. Définir CLOUD_INFRA_DIR vers le clone de cloud-infra \
         (chemin absolu, ex. CLOUD_INFRA_DIR=$HOME/cloud-infra) ; `make rust-run` le déduit de ../cloud-infra. \
         Dans le conteneur, monter le dépôt sur /cloud-infra.",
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
            version: get("DEPLOYER_VERSION").unwrap_or_else(|| env!("CARGO_PKG_VERSION").into()),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mode_defaults_to_all_and_refuses_unknown_values() {
        assert_eq!(Mode::parse(None), Ok(Mode::All));
        assert_eq!(Mode::parse(Some("")), Ok(Mode::All));
        assert_eq!(Mode::parse(Some("ui")), Ok(Mode::Ui));
        assert_eq!(Mode::parse(Some(" gateway ")), Ok(Mode::Gateway));
        assert_eq!(Mode::parse(Some("all")), Ok(Mode::All));
        assert!(Mode::parse(Some("proxy"))
            .unwrap_err()
            .contains("DEPLOYER_MODE"));
    }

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

    fn dossier_temp(nom: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("deployer-cfg-{}-{nom}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn depot_absent_donne_une_aide() {
        let d = dossier_temp("absent").join("inexistant");
        let msg = infra_dir_problem(&d).expect("problème attendu");
        assert!(msg.contains("n'existe pas") && msg.contains("CLOUD_INFRA_DIR"));
    }

    #[test]
    fn depot_sans_src_donne_une_aide() {
        let d = dossier_temp("sans-src");
        let msg = infra_dir_problem(&d).expect("problème attendu");
        assert!(msg.contains("src/"));
        let _ = std::fs::remove_dir_all(d);
    }

    #[test]
    fn depot_valide_ne_signale_rien() {
        let d = dossier_temp("ok");
        std::fs::create_dir_all(d.join("src")).unwrap();
        assert!(infra_dir_problem(&d).is_none());
        let _ = std::fs::remove_dir_all(d);
    }
}
