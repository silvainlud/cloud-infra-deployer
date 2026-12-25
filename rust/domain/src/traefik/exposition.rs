//! Interprétation des middlewares Traefik d'une route, sur deux axes cumulables : le réseau (qui atteint la route) et l'authentification
//! (OIDC par-dessus). Un seul endroit, réutilisé par l'API, la page Traefik et les contrôles.

use serde::Serialize;
use std::collections::HashSet;

/// Axe réseau : `private-app` réserve la route au réseau Headscale ; sans lui, la route est publique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Reseau {
    Public,
    RestreintVpn,
}

/// Axe authentification : un middleware `forwardAuth` (oauth2-proxy, Keycloak…) ajoute une authentification OIDC par-dessus.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    Aucune,
    OidcForwardAuth,
}

/// Les deux axes ; `inconnus` : middlewares non reconnus, affichés tels quels (aucun effet sur l'accès).
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Interpretation {
    pub reseau: Reseau,
    pub auth: Auth,
    pub inconnus: Vec<String>,
}

/// `private-app@file` → `private-app` (le fournisseur après `@` ne change pas le sens).
pub fn base_name(m: &str) -> &str {
    m.trim().split('@').next().unwrap_or("").trim()
}

fn is_vpn(n: &str) -> bool {
    n.eq_ignore_ascii_case("private-app")
}

/// Repli par le nom quand le type du middleware n'est pas connu.
fn looks_like_oidc(n: &str) -> bool {
    let n = n.to_ascii_lowercase();
    [
        "oauth2-proxy",
        "oauth2proxy",
        "forward-auth",
        "forwardauth",
        "sso",
        "keycloak",
        "oidc",
    ]
    .iter()
    .any(|w| n.contains(w))
}

/// Interprète les middlewares d'une route. `forward_auth` : noms (sans fournisseur, en minuscules) des middlewares dont le type déclaré est
/// `forwardAuth` ; `oidc_par_flux` : `reseau.yaml` déclare un flux SSO pour la stack.
pub fn interpret(
    middlewares: &[String],
    forward_auth: &HashSet<String>,
    oidc_par_flux: bool,
) -> Interpretation {
    let mut vpn = false;
    let mut oidc = oidc_par_flux;
    let mut inconnus = vec![];
    for m in middlewares {
        let n = base_name(m);
        if n.is_empty() {
            continue;
        }
        if is_vpn(n) {
            vpn = true;
        } else if forward_auth.contains(&n.to_ascii_lowercase()) || looks_like_oidc(n) {
            oidc = true;
        } else {
            inconnus.push(m.trim().to_string());
        }
    }
    Interpretation {
        reseau: if vpn {
            Reseau::RestreintVpn
        } else {
            Reseau::Public
        },
        auth: if oidc {
            Auth::OidcForwardAuth
        } else {
            Auth::Aucune
        },
        inconnus,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mw(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }
    fn none() -> HashSet<String> {
        HashSet::new()
    }
    fn fa(l: &[&str]) -> HashSet<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn private_app_alone_is_vpn_only_whatever_the_provider_suffix() {
        for m in ["private-app@file", "private-app@docker", "private-app"] {
            let i = interpret(&mw(&[m]), &none(), false);
            assert_eq!(
                (i.reseau, i.auth),
                (Reseau::RestreintVpn, Auth::Aucune),
                "{m}"
            );
            assert!(i.inconnus.is_empty());
        }
    }

    #[test]
    fn no_middleware_is_public_without_authentication() {
        let i = interpret(&[], &none(), false);
        assert_eq!((i.reseau, i.auth), (Reseau::Public, Auth::Aucune));
    }

    #[test]
    fn a_forward_auth_by_declared_type_is_oidc_on_top_of_a_public_route() {
        let i = interpret(&mw(&["proxy-auth@file"]), &fa(&["proxy-auth"]), false);
        assert_eq!((i.reseau, i.auth), (Reseau::Public, Auth::OidcForwardAuth));
        assert!(i.inconnus.is_empty());
    }

    #[test]
    fn forward_auth_and_private_app_accumulate() {
        let i = interpret(
            &mw(&["private-app@file", "Proxy-Auth@file"]),
            &fa(&["proxy-auth"]),
            false,
        );
        assert_eq!(
            (i.reseau, i.auth),
            (Reseau::RestreintVpn, Auth::OidcForwardAuth)
        );
    }

    #[test]
    fn the_name_is_the_fallback_when_the_type_is_unknown() {
        for m in [
            "oauth2-proxy@docker",
            "forward-auth@file",
            "keycloak-sso@file",
            "oidc@file",
        ] {
            assert_eq!(
                interpret(&mw(&[m]), &none(), false).auth,
                Auth::OidcForwardAuth,
                "{m}"
            );
        }
        assert_eq!(interpret(&[], &none(), true).auth, Auth::OidcForwardAuth);
    }

    #[test]
    fn an_unknown_middleware_is_kept_as_is_and_changes_nothing() {
        let i = interpret(
            &mw(&["compress@file", "private-app@file", " "]),
            &none(),
            false,
        );
        assert_eq!((i.reseau, i.auth), (Reseau::RestreintVpn, Auth::Aucune));
        assert_eq!(i.inconnus, vec!["compress@file".to_string()]);
        let i = interpret(&mw(&["headers-secure@docker"]), &none(), false);
        assert_eq!((i.reseau, i.auth), (Reseau::Public, Auth::Aucune));
        assert_eq!(i.inconnus.len(), 1);
    }

    #[test]
    fn serialized_names_are_stable() {
        assert_eq!(
            serde_json::to_string(&Reseau::RestreintVpn).unwrap(),
            "\"restreint_vpn\""
        );
        assert_eq!(
            serde_json::to_string(&Auth::OidcForwardAuth).unwrap(),
            "\"oidc_forward_auth\""
        );
    }
}
