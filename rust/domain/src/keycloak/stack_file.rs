//! `keycloak.yaml` d'une stack (`src/<serveur>/<stack>/keycloak.yaml`) : déclaration des clients Keycloak de la stack.
//! Champs inconnus **refusés** (comme `ressources.yaml`). Aucun secret dans ce fichier. Les étapes 1 et 2 n'en lisent que
//! l'identité des clients (realm, `id`, `client_id`) ; le reste (profils, URL, mappers) sert au plan de l'étape 3.

use serde::Deserialize;
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StackFile {
    pub version: u32,
    #[serde(default)]
    pub clients: Vec<ClientDecl>,
}

#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientDecl {
    /// Identifiant logique, stable, unique dans tout le dépôt (valeur de l'attribut Keycloak `deployer.id`).
    pub id: String,
    pub realm: String,
    pub client_id: String,
    #[serde(default)]
    pub nom: Option<String>,
    /// Ressource du catalogue liée sans injection (`project/deployer`).
    #[serde(default)]
    pub ressource: Option<String>,
    /// Obligatoire pour un client géré ; facultatif en mode `observe` (simple lien, rien n'est écrit dans Keycloak).
    #[serde(default)]
    pub profil: Option<Profil>,
    /// `observe` : le client existe dans Keycloak, le fichier ne fait que le relier à sa ressource. Absent : client géré.
    #[serde(default)]
    pub mode: Option<ModeLien>,
    #[serde(default)]
    pub urls: Option<Urls>,
    #[serde(default)]
    pub injection: Vec<Injection>,
    #[serde(default)]
    pub rotation: Option<String>,
    #[serde(default)]
    pub roles: Option<RolesDecl>,
    #[serde(default, with = "serde_yaml::with::singleton_map_recursive")]
    pub mappers: Vec<Mapper>,
    #[serde(default)]
    pub prerequis: Option<Prerequis>,
    #[serde(default)]
    pub protection: Option<String>,
    /// Fragment brut de `ClientRepresentation` (filtré par liste blanche à l'étape 3).
    #[serde(default)]
    pub representation: Option<serde_yaml::Value>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ModeLien {
    Observe,
}

impl ClientDecl {
    /// Déclaration de simple lien (client non géré par le deployer).
    pub fn observe(&self) -> bool {
        self.mode == Some(ModeLien::Observe)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum Profil {
    #[serde(rename = "web-confidentiel")]
    WebConfidentiel,
    #[serde(rename = "spa-public-pkce")]
    SpaPublicPkce,
    #[serde(rename = "service")]
    Service,
    #[serde(rename = "bearer")]
    Bearer,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Urls {
    pub racine: String,
    #[serde(default)]
    pub redirections: Vec<String>,
    #[serde(default)]
    pub redirection: Option<String>,
    #[serde(default)]
    pub deconnexion: Vec<String>,
    #[serde(default)]
    pub origines: Vec<String>,
    #[serde(default)]
    pub hotes_supplementaires: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Injection {
    #[serde(default)]
    pub ressource: Option<String>,
    #[serde(default)]
    pub ressources: Vec<String>,
    /// Nom de variable → information Keycloak (`secret`, `client_id`, `issuer`…). Une variable listée est écrite.
    #[serde(default)]
    pub variables: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RolesDecl {
    #[serde(default)]
    pub client: Vec<String>,
    #[serde(default)]
    pub supprimer_orphelins: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Prerequis {
    #[serde(default)]
    pub roles_realm: Vec<String>,
}

/// Mapper : forme abrégée (`groupes`, `roles-realm`, `roles-client`, `attribut`, `audience`) ou `complet`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Mapper {
    Groupes(BTreeMap<String, serde_yaml::Value>),
    RolesRealm(BTreeMap<String, serde_yaml::Value>),
    RolesClient(BTreeMap<String, serde_yaml::Value>),
    Attribut(BTreeMap<String, serde_yaml::Value>),
    Audience(BTreeMap<String, serde_yaml::Value>),
    Complet(BTreeMap<String, serde_yaml::Value>),
}

impl StackFile {
    pub fn from_yaml(texte: &str) -> Result<Self, String> {
        let f: StackFile =
            serde_yaml::from_str(texte).map_err(|e| format!("keycloak.yaml illisible : {e}"))?;
        if f.version != 1 {
            return Err(format!(
                "version {} non prise en charge (1 attendue)",
                f.version
            ));
        }
        for c in &f.clients {
            if c.profil.is_none() && !c.observe() {
                return Err(format!(
                    "client {} : `profil` est obligatoire (sauf avec `mode: observe`)",
                    c.id
                ));
            }
        }
        Ok(f)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const EXEMPLE: &str = r#"
version: 1
clients:
  - id: dozzle
    realm: Silvain.Eu
    client_id: dozzle
    profil: web-confidentiel
    urls:
      racine: https://dozzle.silvain.eu
      redirections: [/api/auth/callback]
      deconnexion: ["{racine}/login"]
    injection:
      - ressource: data2/dozzle
        variables:
          DOZZLE_AUTH_OIDC_CLIENT_SECRET: secret
    roles: { client: [viewer, all] }
    mappers:
      - roles-client: { claim: "resource_access.${client_id}.roles", id_token: true }
      - attribut: { nom: dozzle_filters, claim: dozzle_filters }
      - complet: { name: x, protocolMapper: oidc-usermodel-attribute-mapper, config: { a: b } }
  - id: bield
    realm: headScale.silvain.eu
    client_id: bield
    profil: web-confidentiel
    prerequis: { roles_realm: [bield-admin] }
"#;

    #[test]
    fn lit_l_exemple_de_l_etude() {
        let f = StackFile::from_yaml(EXEMPLE).unwrap();
        assert_eq!(f.clients.len(), 2);
        assert_eq!(f.clients[0].profil, Some(Profil::WebConfidentiel));
        assert!(matches!(f.clients[0].mappers[0], Mapper::RolesClient(_)));
        assert!(matches!(f.clients[0].mappers[2], Mapper::Complet(_)));
        assert_eq!(
            f.clients[1].prerequis.as_ref().unwrap().roles_realm,
            vec!["bield-admin"]
        );
    }

    #[test]
    fn mode_observe_dispense_du_profil_sinon_il_est_obligatoire() {
        let ok = "version: 1\nclients:\n  - {id: hub, realm: Silvain.Eu, client_id: hub, mode: observe}\n";
        let f = StackFile::from_yaml(ok).unwrap();
        assert!(f.clients[0].observe() && f.clients[0].profil.is_none());
        let ko = "version: 1\nclients:\n  - {id: hub, realm: Silvain.Eu, client_id: hub}\n";
        assert!(StackFile::from_yaml(ko).unwrap_err().contains("profil"));
        assert!(StackFile::from_yaml(&ok.replace("observe", "gere")).is_err());
    }

    #[test]
    fn refuse_champ_inconnu_et_profil_inconnu() {
        let mauvais = EXEMPLE.replace(
            "profil: web-confidentiel\n    urls:",
            "profil: web-confidentiel\n    secret: x\n    urls:",
        );
        assert!(StackFile::from_yaml(&mauvais).is_err());
        assert!(StackFile::from_yaml(&EXEMPLE.replacen("web-confidentiel", "autre", 1)).is_err());
        assert!(StackFile::from_yaml("version: 2\nclients: []\n").is_err());
    }
}
