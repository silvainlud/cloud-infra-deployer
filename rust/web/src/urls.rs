//! Contrôle au démarrage des adresses de configuration : un message qui nomme la variable, jamais « builder error » ni la valeur.
//!
//! - Outils (Databasus, Zerobyte, Healthchecks, Coolify) : schéma absent → `https://` par défaut avec avertissement.
//! - Jetons et émetteurs OIDC : schéma absent → refus (une adresse devinée n'a pas sa place dans la validation d'un jeton).
//! - Toute adresse doit être une URL complète et analysable, avec un hôte.

/// Variables d'outils : un schéma manquant se complète.
const TOOLS: [&str; 4] = ["DATABASUS_URL", "ZEROBYTE_URL", "HC_URL", "HC_SITE_URL"];
/// Variables de sécurité : un schéma manquant se refuse.
const STRICT: [&str; 4] = [
    "OIDC_ISSUER",
    "OIDC_REDIRECT_URL",
    "DEPLOY_OIDC_ISSUER",
    "DEPLOY_OIDC_JWKS_URL",
];

/// `names` : noms des variables d'environnement présentes (pour trouver les `COOLIFY_<NOM>_URL`).
/// Renvoie les avertissements ; `Err` au premier défaut bloquant.
pub fn check(
    names: impl IntoIterator<Item = String>,
    get: &dyn Fn(&str) -> Option<String>,
) -> Result<Vec<String>, String> {
    let mut coolify: Vec<String> = names
        .into_iter()
        .filter(|n| n.starts_with("COOLIFY_") && n.ends_with("_URL"))
        .collect();
    coolify.sort();
    let mut warnings = vec![];
    let mut check_one = |name: &str, strict: bool| -> Result<(), String> {
        let Some(raw) = get(name) else { return Ok(()) };
        let v = raw.trim().trim_matches(|c| c == '"' || c == '\'').trim();
        if v.is_empty() {
            return Ok(());
        }
        if !v.contains("://") {
            if strict {
                return Err(format!(
                    "{name} doit être une URL complète (https://…) : le schéma est absent"
                ));
            }
            warnings.push(format!(
                "{name} sans schéma : https:// ajouté ; corrigez la configuration (URL complète attendue)"
            ));
        }
        let full = if v.contains("://") {
            v.to_string()
        } else {
            format!("https://{v}")
        };
        match url::Url::parse(&full) {
            Ok(u) if u.host_str().is_some() && matches!(u.scheme(), "http" | "https") => Ok(()),
            _ => Err(format!(
                "{name} doit être une URL complète (https://…) : valeur illisible (schéma http ou https et hôte attendus)"
            )),
        }
    };
    for n in TOOLS {
        check_one(n, false)?;
    }
    for n in &coolify {
        check_one(n, false)?;
    }
    for n in STRICT {
        check_one(n, true)?;
    }
    Ok(warnings)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn run(pairs: &[(&str, &str)]) -> Result<Vec<String>, String> {
        let m: BTreeMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        check(m.keys().cloned().collect::<Vec<_>>(), &|k| {
            m.get(k).cloned()
        })
    }

    #[test]
    fn complete_urls_pass_silently() {
        assert_eq!(
            run(&[
                ("DATABASUS_URL", "https://d.example.test"),
                ("OIDC_ISSUER", "https://k.example.test/realms/x"),
                ("COOLIFY_INFRA_URL", "https://c.example.test/api/v1/")
            ]),
            Ok(vec![])
        );
    }

    #[test]
    fn a_tool_url_without_scheme_warns_by_variable_name_only() {
        let w = run(&[
            ("DATABASUS_URL", "databasus.secret-host.test"),
            ("HC_URL", "hc.example.test"),
        ])
        .unwrap();
        assert_eq!(w.len(), 2);
        assert!(w[0].starts_with("DATABASUS_URL sans schéma"), "{w:?}");
        assert!(!w.join("").contains("secret-host"));
    }

    #[test]
    fn a_coolify_url_is_checked_by_pattern() {
        let w = run(&[("COOLIFY_PROJECT_URL", "coolify.example.test")]).unwrap();
        assert!(w[0].starts_with("COOLIFY_PROJECT_URL sans schéma"));
        let e = run(&[("COOLIFY_DATA2_URL", "http://")]).unwrap_err();
        assert!(
            e.starts_with("COOLIFY_DATA2_URL doit être une URL complète"),
            "{e}"
        );
    }

    #[test]
    fn security_urls_without_scheme_are_refused() {
        for n in [
            "OIDC_ISSUER",
            "DEPLOY_OIDC_ISSUER",
            "DEPLOY_OIDC_JWKS_URL",
            "OIDC_REDIRECT_URL",
        ] {
            let e = run(&[(n, "keycloak.example.test/realms/x")]).unwrap_err();
            assert_eq!(
                e,
                format!("{n} doit être une URL complète (https://…) : le schéma est absent")
            );
        }
    }

    #[test]
    fn unreadable_values_and_other_schemes_are_refused_without_the_value() {
        for v in ["ftp://d.example.test", "https://", "https://exa mple.test"] {
            let e = run(&[("ZEROBYTE_URL", v)]).unwrap_err();
            assert!(
                e.starts_with("ZEROBYTE_URL doit être une URL complète"),
                "{e}"
            );
            assert!(!e.contains("example"), "{e}");
        }
    }

    #[test]
    fn quotes_and_spaces_are_tolerated_and_empty_values_ignored() {
        assert_eq!(
            run(&[
                ("DATABASUS_URL", " \"https://d.example.test/\" "),
                ("HC_URL", "")
            ]),
            Ok(vec![])
        );
    }
}
