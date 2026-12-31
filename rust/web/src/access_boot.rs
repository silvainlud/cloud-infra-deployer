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

pub fn config_from_env(env: &dyn Fn(&str) -> Option<String>) -> Result<Option<RolesConfig>, String> {
    let Some(secret) = env("KEYCLOAK_DROITS_SECRET").filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let issuer = env("OIDC_ISSUER").ok_or("OIDC_ISSUER requis pour la synchronisation des rôles")?;
    let (base, realm) = split_issuer(&issuer).ok_or("OIDC_ISSUER : forme <adresse>/realms/<realm> attendue")?;
    Ok(Some(RolesConfig {
        base,
        realm,
        target_client_id: env("OIDC_CLIENT_ID").ok_or("OIDC_CLIENT_ID requis")?,
        service_client_id: env("KEYCLOAK_DROITS_CLIENT_ID")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "deployer-droits".into()),
        service_secret: secret,
    }))
}

/// Service de gestion des accès (même compte de service que la synchronisation) ; `None` sans configuration.
pub fn admin(env: &dyn Fn(&str) -> Option<String>) -> Option<Arc<deployer_application::access_admin::AccessAdmin>> {
    let cfg = config_from_env(env).ok().flatten()?;
    match deployer_adapters::HttpGroupAdmin::new(cfg) {
        Ok(a) => Some(Arc::new(deployer_application::access_admin::AccessAdmin::new(
            Arc::new(a),
            Arc::new(deployer_application::access_admin::TracingAudit),
        ))),
        Err(e) => {
            tracing::error!(erreur = %e, "droits : administration des groupes non configurable");
            None
        }
    }
}

/// Lance la synchronisation en tâche de fond (modèle `perimetres` seulement, appelé une fois au démarrage).
pub fn start(env: &dyn Fn(&str) -> Option<String>) {
    match config_from_env(env).and_then(|c| c.map(|c| HttpRoleAdmin::new(c)).transpose()) {
        Ok(Some(admin)) => {
            let sync = Arc::new(RoleSync::new(Arc::new(admin), Arc::new(LocalLock::default())));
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
        assert_eq!(split_issuer("https://auth.example.org/realms/dep"), Some(("https://auth.example.org".into(), "dep".into())));
        assert_eq!(split_issuer("https://a.org/realms/x/"), Some(("https://a.org".into(), "x".into())));
        assert_eq!(split_issuer("https://a.org/realms/"), None);
        assert_eq!(split_issuer("https://a.org"), None);
        assert_eq!(split_issuer("https://a.org/realms/x/y"), None);
    }

    #[test]
    fn no_secret_means_not_configured_and_issuer_errors_are_reported() {
        let none = |_: &str| None::<String>;
        assert!(config_from_env(&none).unwrap().is_none());
        let bad = |k: &str| (k == "KEYCLOAK_DROITS_SECRET").then(|| "s".to_string());
        assert!(config_from_env(&bad).is_err());
        let ok = |k: &str| match k {
            "KEYCLOAK_DROITS_SECRET" => Some("s".into()),
            "OIDC_ISSUER" => Some("https://a.org/realms/r".into()),
            "OIDC_CLIENT_ID" => Some("deployer".into()),
            _ => None,
        };
        let c = config_from_env(&ok).unwrap().unwrap();
        assert_eq!((c.realm.as_str(), c.service_client_id.as_str(), c.target_client_id.as_str()), ("r", "deployer-droits", "deployer"));
    }
}
