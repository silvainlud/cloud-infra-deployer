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

static ADMIN_REASON: OnceLock<String> = OnceLock::new();

/// Raison précise (sans secret) pour laquelle la gestion des groupes n'est pas disponible ; `None` si elle l'est ou n'a pas été évaluée.
pub fn admin_unavailable_reason() -> Option<&'static str> {
    ADMIN_REASON.get().map(String::as_str)
}

/// Pourquoi aucun service de gestion des groupes : variable manquante ou erreur d'adresse, jamais la valeur du secret.
pub fn admin_reason(env: &dyn Fn(&str) -> Option<String>) -> String {
    let set = |k: &str| env(k).is_some_and(|v| !v.is_empty());
    if !set("KEYCLOAK_DROITS_SECRET") {
        return "KEYCLOAK_DROITS_SECRET absent ou vide dans le conteneur (à lister dans `environment:` du compose et à définir dans Coolify)".into();
    }
    match config_from_env(env, false) {
        Err(e) => format!("configuration invalide : {e}"),
        Ok(None) => "KEYCLOAK_DROITS_SECRET absent ou vide".into(),
        Ok(Some(c)) => format!(
            "compte de service `{}` configuré pour le realm `{}` mais client HTTP non construit (voir les journaux « droits : »)",
            c.service_client_id, c.realm
        ),
    }
}

/// Console d'administration Keycloak par défaut.
pub const DEFAULT_ADMIN_URL: &str = "https://auth-admin.silvain.eu";

/// Adresse de la liste des groupes dans la console d'administration Keycloak (`<base>/admin/master/console/#/<realm>/groups` ; le groupe
/// s'ouvre en ajoutant `/<id>`). Le realm est celui de l'issuer (realm de connexion du deployer). La base est `KEYCLOAK_ADMIN_PUBLIC_URL`
/// (console d'administration, souvent sur un hôte distinct de l'URL publique d'authentification, ex. `https://auth-admin.silvain.eu`) ;
/// absente ou invalide, elle vaut `DEFAULT_ADMIN_URL` (la console d'administration, pas l'URL publique d'authentification).
/// `None` si l'issuer n'a pas la forme attendue (realm introuvable).
pub fn console_groups_url(issuer: &str, admin_base: Option<&str>) -> Option<String> {
    let (_, realm) = split_issuer(issuer)?;
    let base = admin_base
        .map(|b| b.trim().trim_end_matches('/'))
        .filter(|b| b.starts_with("http://") || b.starts_with("https://"))
        .unwrap_or(DEFAULT_ADMIN_URL);
    Some(format!("{base}/admin/master/console/#/{realm}/groups"))
}

/// Service de gestion des accès (même compte de service que la synchronisation) ; `Err(raison)` sans configuration exploitable.
pub fn admin(
    env: &dyn Fn(&str) -> Option<String>,
) -> Result<Arc<deployer_application::access_admin::AccessAdmin>, String> {
    let fail = |reason: String| {
        tracing::error!(raison = %reason, "droits : gestion des groupes indisponible");
        let _ = ADMIN_REASON.set(reason.clone());
        Err(reason)
    };
    let cfg = match config_from_env(env, false) {
        Ok(Some(c)) => c,
        _ => return fail(admin_reason(env)),
    };
    match deployer_adapters::HttpGroupAdmin::new(cfg) {
        Ok(a) => Ok(Arc::new(
            deployer_application::access_admin::AccessAdmin::new(
                Arc::new(a),
                Arc::new(deployer_application::access_admin::TracingAudit),
            ),
        )),
        Err(e) => fail(format!("client Keycloak non construit : {e}")),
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

    #[test]
    fn admin_reason_names_the_missing_variable_and_never_the_secret() {
        let r = admin_reason(&|_| None);
        assert!(r.contains("KEYCLOAK_DROITS_SECRET"));
        let empty = |k: &str| (k == "KEYCLOAK_DROITS_SECRET").then(String::new);
        assert!(admin_reason(&empty).contains("absent ou vide"));
        let no_issuer = |k: &str| (k == "KEYCLOAK_DROITS_SECRET").then(|| "TOPSECRET".to_string());
        let r = admin_reason(&no_issuer);
        assert!(r.contains("OIDC_ISSUER") && !r.contains("TOPSECRET"));
        let no_client = |k: &str| match k {
            "KEYCLOAK_DROITS_SECRET" => Some("TOPSECRET".to_string()),
            "OIDC_ISSUER" => Some("https://a.org/realms/r".into()),
            _ => None,
        };
        assert!(admin_reason(&no_client).contains("OIDC_CLIENT_ID"));
        let bad = |k: &str| match k {
            "KEYCLOAK_DROITS_SECRET" => Some("TOPSECRET".to_string()),
            "OIDC_ISSUER" => Some("https://a.org".into()),
            "OIDC_CLIENT_ID" => Some("d".into()),
            _ => None,
        };
        assert!(admin_reason(&bad).contains("/realms/<realm>"));
        assert!(admin(&|_| None).is_err());
        assert!(admin_unavailable_reason().is_some());
    }

    #[test]
    fn console_url_uses_the_admin_base_and_falls_back_to_the_admin_console() {
        let i = "https://auth.example.org/realms/dep";
        assert_eq!(
            console_groups_url(i, Some("https://auth-admin.example.org/")).as_deref(),
            Some("https://auth-admin.example.org/admin/master/console/#/dep/groups")
        );
        for vide in [None, Some(""), Some("pas-une-url")] {
            assert_eq!(
                console_groups_url(i, vide).as_deref(),
                Some("https://auth-admin.silvain.eu/admin/master/console/#/dep/groups")
            );
        }
        assert_eq!(console_groups_url("https://auth.example.org", None), None);
    }
}
