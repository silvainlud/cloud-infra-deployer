//! Variables injectées dans les ressources Coolify (§6.6) : cibles déclarées et valeurs **non confidentielles** calculées depuis le fichier
//! central, le realm et le client — jamais depuis une saisie. Le secret du client n'est calculé nulle part ici : il vient de Keycloak, en
//! mémoire, le temps d'une écriture.

use super::{ClientDecl, Souhaite};

/// Une variable à écrire dans une ressource.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct VariableCible {
    pub ressource: String,
    pub variable: String,
    pub information: String,
}

impl VariableCible {
    pub fn confidentielle(&self) -> bool {
        self.information == "secret"
    }
}

/// Toutes les variables listées par une déclaration (`ressource:` ou `ressources:` × `variables:`), dans un ordre stable.
pub fn cibles(d: &ClientDecl) -> Vec<VariableCible> {
    let mut v = vec![];
    for inj in &d.injection {
        for r in inj.ressource.iter().chain(inj.ressources.iter()) {
            for (variable, information) in &inj.variables {
                v.push(VariableCible {
                    ressource: r.clone(),
                    variable: variable.clone(),
                    information: information.clone(),
                });
            }
        }
    }
    v.sort_by(|a, b| (&a.ressource, &a.variable).cmp(&(&b.ressource, &b.variable)));
    v
}

/// Valeur d'une information **non confidentielle** ; `None` pour `secret` (jamais calculé ici) ou une information inconnue.
pub fn valeur_information(
    information: &str,
    base_url: &str,
    realm: &str,
    client_id: &str,
    voulu: Option<&Souhaite>,
) -> Option<String> {
    let issuer = format!("{}/realms/{realm}", base_url.trim_end_matches('/'));
    let oidc = |chemin: &str| Some(format!("{issuer}/protocol/openid-connect/{chemin}"));
    match information {
        "client_id" | "jwt_audience" => Some(client_id.to_string()),
        "realm" => Some(realm.to_string()),
        "issuer" => Some(issuer),
        "url_discovery" => Some(format!("{issuer}/.well-known/openid-configuration")),
        "url_jwks" => oidc("certs"),
        "url_token" => oidc("token"),
        "url_userinfo" => oidc("userinfo"),
        "url_auth" => oidc("auth"),
        "redirection" => voulu.and_then(|v| v.redirections.first().cloned()),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycloak::StackFile;

    #[test]
    fn cibles_et_valeurs_non_confidentielles() {
        let d = StackFile::from_yaml("version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    profil: web-confidentiel\n    urls: {racine: 'https://a.x', redirections: [/cb]}\n    injection:\n      - ressources: [x/y, x/z]\n        variables: { S: secret, ISS: issuer }\n")
            .unwrap().clients.remove(0);
        let c = cibles(&d);
        assert_eq!(c.len(), 4);
        assert!(c[0].ressource == "x/y" && c[0].variable == "ISS" && !c[0].confidentielle());
        assert!(c.iter().filter(|x| x.confidentielle()).count() == 2);
        assert_eq!(
            valeur_information("issuer", "https://auth.silvain.eu/", "R", "a", None).as_deref(),
            Some("https://auth.silvain.eu/realms/R")
        );
        assert_eq!(
            valeur_information("url_jwks", "https://k", "R", "a", None).as_deref(),
            Some("https://k/realms/R/protocol/openid-connect/certs")
        );
        assert_eq!(
            valeur_information(
                "redirection",
                "https://k",
                "R",
                "a",
                crate::keycloak::souhaite(&d).as_ref()
            )
            .as_deref(),
            Some("https://a.x/cb")
        );
        assert_eq!(
            valeur_information("secret", "https://k", "R", "a", None),
            None
        );
    }
}
