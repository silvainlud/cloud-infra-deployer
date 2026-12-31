//! Démarrage de la synchronisation du catalogue de rôles (DROITS-PERIMETRES.md §6.4) en modèle `perimetres`.
//!
//! Variables : `KEYCLOAK_DROITS_SECRET` (secret du compte de service d'administration), `KEYCLOAK_DROITS_CLIENT_ID` (défaut
//! `deployer-droits`) ; realm et adresse sont déduits de `OIDC_ISSUER` (`<base>/realms/<realm>`), le client cible est `OIDC_CLIENT_ID`.
//! Sans secret : aucune synchronisation, état exposé « non configurée ». Un échec n'arrête pas le deployer : il bloque la gestion des
//! accès (état lu par [`sync_state`]). Verrou : local au processus (une seule instance web est supportée, comme pour les sessions).

use deployer_adapters::{HttpRoleAdmin, RolesConfig};
use deployer_application::access_sync::{LocalLock, RoleSync, SyncState};
use std::sync::{Arc, OnceLock};

static SYNC: OnceLock<Arc<RoleSync>> = OnceLock::new();

/// État de la dernière synchronisation ; `None` : non configurée (aucun compte de service).
pub fn sync_state() -> Option<SyncState> {
    SYNC.get().map(|s| s.state())
}

/// `<base>/realms/<realm>` → (`<base>`, `<realm>`).
pub fn split_issuer(issuer: &str) -> Option<(String, String)> {
    let (base, realm) = issuer.trim_end_matches('/').rsplit_once("/realms/")?;
    (!base.is_empty() && !realm.is_empty() && !realm.contains('/'))
        .then(|| (base.to_string(), realm.to_string()))
}

pub fn config_from_env(
    env: &dyn Fn(&str) -> Option<String>,
    sync_only: bool,
) -> Result<Option<RolesConfig>, String> {
    let Some(secret) = env("KEYCLOAK_DROITS_SECRET").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let oidc = env("OIDC_ISSUER").filter(|s| !s.is_empty());
    let explicit = env("KEYCLOAK_DROITS_ISSUER").filter(|s| !s.is_empty());
    // Garde-fou : la synchronisation écrit (et supprime des rôles) dans le realm visé. Avant la bascule, `OIDC_ISSUER` désigne encore
    // l'ancien realm : en synchronisation seule, la cible doit être nommée explicitement, jamais déduite.
    let issuer = match (explicit, sync_only) {
        (Some(i), true) => i,
        (None, true) => {
            return Err("synchronisation seule : KEYCLOAK_DROITS_ISSUER requis (jamais déduit de OIDC_ISSUER, qui désigne encore l'ancien realm)".into())
        }
        (Some(i), false) => {
            if oidc.as_deref().map(|o| o.trim_end_matches('/')) != Some(i.trim_end_matches('/')) {
                return Err("KEYCLOAK_DROITS_ISSUER diffère de OIDC_ISSUER : refusé en modèle perimetres (retirez-le)".into());
            }
            i
        }
        (None, false) => oidc.ok_or("OIDC_ISSUER requis pour la synchronisation des rôles")?,
    };
    let (base, realm) =
        split_issuer(&issuer).ok_or("issuer : forme <adresse>/realms/<realm> attendue")?;
    let target = env("KEYCLOAK_DROITS_CIBLE_CLIENT_ID")
        .filter(|s| !s.is_empty())
        .or_else(|| env("OIDC_CLIENT_ID"))
        .ok_or("OIDC_CLIENT_ID requis")?;
    Ok(Some(RolesConfig {
        base,
        realm,
        target_client_id: target,
        service_client_id: env("KEYCLOAK_DROITS_CLIENT_ID")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "deployer-droits".into()),
        service_secret: secret,
    }))
}

/// `DEPLOYER_DROITS_SYNC_SEULE=true|1` : exécute la synchronisation (rôles + groupes par défaut) sans activer le modèle `perimetres`.
pub fn sync_only(env: &dyn Fn(&str) -> Option<String>) -> bool {
    matches!(
        env("DEPLOYER_DROITS_SYNC_SEULE").as_deref(),
        Some("true" | "1")
    )
}

/// Service de gestion des accès (même compte de service que la synchronisation) ; `None` sans configuration.
pub fn admin(
    env: &dyn Fn(&str) -> Option<String>,
) -> Option<Arc<deployer_application::access_admin::AccessAdmin>> {
    let cfg = config_from_env(env, false).ok().flatten()?;
    match deployer_adapters::HttpGroupAdmin::new(cfg) {
        Ok(a) => Some(Arc::new(
            deployer_application::access_admin::AccessAdmin::new(
                Arc::new(a),
                Arc::new(deployer_application::access_admin::TracingAudit),
            ),
        )),
        Err(e) => {
            tracing::error!(erreur = %e, "droits : administration des groupes non configurable");
            None
        }
    }
}

/// Lance la synchronisation en tâche de fond (rôles puis groupes par défaut), une fois au démarrage : en modèle `perimetres`, ou en
/// synchronisation seule (`DEPLOYER_DROITS_SYNC_SEULE`) avec une cible explicite.
pub fn start(env: &dyn Fn(&str) -> Option<String>, sync_only: bool) {
    let built = config_from_env(env, sync_only).and_then(|c| {
        c.map(|c| {
            let groups = deployer_adapters::HttpGroupAdmin::new(c.clone())?;
            Ok((HttpRoleAdmin::new(c)?, groups))
        })
        .transpose()
    });
    match built {
        Ok(Some((admin, groups))) => {
            let sync = Arc::new(
                RoleSync::new(Arc::new(admin), Arc::new(LocalLock::default()))
                    .with_default_groups(Arc::new(groups)),
            );
            if sync_only {
                tracing::warn!("droits : synchronisation seule (rôles et groupes par défaut), modèle de droits inchangé");
            }
            if SYNC.set(sync.clone()).is_ok() {
                tokio::spawn(async move {
                    sync.run().await;
                });
            }
        }
        Ok(None) => tracing::warn!("droits : KEYCLOAK_DROITS_SECRET absent, catalogue de rôles non synchronisé (rôles à créer à la main)"),
        Err(e) => tracing::error!(erreur = %e, "droits : synchronisation des rôles non configurable"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn issuer_is_split_strictly() {
        assert_eq!(
            split_issuer("https://auth.example.org/realms/dep"),
            Some(("https://auth.example.org".into(), "dep".into()))
        );
        assert_eq!(
            split_issuer("https://a.org/realms/x/"),
            Some(("https://a.org".into(), "x".into()))
        );
        assert_eq!(split_issuer("https://a.org/realms/"), None);
        assert_eq!(split_issuer("https://a.org"), None);
        assert_eq!(split_issuer("https://a.org/realms/x/y"), None);
    }

    #[test]
    fn no_secret_means_not_configured_and_issuer_errors_are_reported() {
        let none = |_: &str| None::<String>;
        assert!(config_from_env(&none, false).unwrap().is_none());
        let bad = |k: &str| (k == "KEYCLOAK_DROITS_SECRET").then(|| "s".to_string());
        assert!(config_from_env(&bad, false).is_err());
        let ok = |k: &str| match k {
            "KEYCLOAK_DROITS_SECRET" => Some("s".into()),
            "OIDC_ISSUER" => Some("https://a.org/realms/r".into()),
            "OIDC_CLIENT_ID" => Some("deployer".into()),
            _ => None,
        };
        let c = config_from_env(&ok, false).unwrap().unwrap();
        assert_eq!(
            (
                c.realm.as_str(),
                c.service_client_id.as_str(),
                c.target_client_id.as_str()
            ),
            ("r", "deployer-droits", "deployer")
        );
    }

    #[test]
    fn sync_only_never_derives_its_target_from_the_old_realm() {
        let env = |extra: Option<&'static str>| {
            move |k: &str| match k {
                "KEYCLOAK_DROITS_SECRET" => Some("s".to_string()),
                "OIDC_ISSUER" => Some("https://a.org/realms/ancien".into()),
                "OIDC_CLIENT_ID" => Some("deployer".into()),
                "KEYCLOAK_DROITS_ISSUER" => extra.map(String::from),
                _ => None,
            }
        };
        assert!(config_from_env(&env(None), true).is_err());
        let c = config_from_env(&env(Some("https://a.org/realms/dedie")), true)
            .unwrap()
            .unwrap();
        assert_eq!(c.realm, "dedie");
        // en modèle perimetres, une cible différente de OIDC_ISSUER est refusée
        assert!(config_from_env(&env(Some("https://a.org/realms/dedie")), false).is_err());
        assert!(config_from_env(&env(Some("https://a.org/realms/ancien/")), false).is_ok());
    }

    #[test]
    fn sync_only_flag_is_strict() {
        let v = |s: &'static str| move |_: &str| Some(s.to_string());
        assert!(sync_only(&v("true")) && sync_only(&v("1")));
        assert!(!sync_only(&v("TRUE")) && !sync_only(&v("yes")) && !sync_only(&|_| None));
    }
}
