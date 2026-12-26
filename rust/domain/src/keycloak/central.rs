use super::realm_valide;
use serde::Deserialize;

/// Nom par défaut du client d'accès du deployer dans chaque realm.
pub const ACCES_CLIENT_ID_PAR_DEFAUT: &str = "deployer-acces";

/// Fichier central `src/project/deployer/config/keycloak.yaml` : le cadre dans lequel le deployer a le droit d'agir.
/// Aucun client, aucun secret ; les protections intégrées au code ne peuvent pas être retirées par ce fichier.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CentralConfig {
    pub version: u32,
    /// Informatif : les appels partent vers `KEYCLOAK_BASE_URL` (environnement), jamais vers une URL lue dans le dépôt (pas de SSRF
    /// ni de fuite des identifiants d'accès vers une adresse écrite dans un fichier modifiable).
    pub base_url: String,
    pub realms: Vec<RealmCouvert>,
    /// Protections supplémentaires : `client_id` exacts ou motifs avec `*`.
    #[serde(default)]
    pub systeme: Vec<String>,
    #[serde(default)]
    pub validation_supplementaire: Seuils,
    #[serde(default)]
    pub exceptions: Vec<serde_yaml::Value>,
    #[serde(default)]
    pub clients_critiques: Vec<serde_yaml::Value>,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RealmCouvert {
    pub nom: String,
    /// Nom du client d'accès dans ce realm (jamais de secret ici).
    #[serde(default)]
    pub client_acces: Option<String>,
}

impl RealmCouvert {
    pub fn client_acces(&self) -> &str {
        self.client_acces
            .as_deref()
            .unwrap_or(ACCES_CLIENT_ID_PAR_DEFAUT)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seuils {
    #[serde(default = "dix")]
    pub clients_modifies_plus_de: u32,
    #[serde(default = "un")]
    pub suppressions_plus_de: u32,
    /// Plafond d'écritures réussies (clients créés, modifiés, adoptés, supprimés) sur 24 h glissantes : au-delà, confirmation forte
    /// (jamais un blocage).
    #[serde(default = "cinquante")]
    pub ecritures_par_jour: u32,
}

fn dix() -> u32 {
    10
}
fn cinquante() -> u32 {
    50
}
fn un() -> u32 {
    1
}

impl Default for Seuils {
    fn default() -> Self {
        Seuils {
            clients_modifies_plus_de: 10,
            suppressions_plus_de: 1,
            ecritures_par_jour: 50,
        }
    }
}

impl CentralConfig {
    pub fn from_yaml(texte: &str) -> Result<Self, String> {
        let c: CentralConfig = serde_yaml::from_str(texte)
            .map_err(|e| format!("keycloak.yaml central illisible : {e}"))?;
        c.valider()?;
        Ok(c)
    }

    /// Contrôles de cohérence : version, realms admissibles, `master` jamais couvert, pas de doublon.
    pub fn valider(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!(
                "version {} non prise en charge (1 attendue)",
                self.version
            ));
        }
        if !self.base_url.starts_with("https://") {
            return Err("base_url : une adresse https:// est attendue".into());
        }
        let mut vus = std::collections::BTreeSet::new();
        for r in &self.realms {
            if !realm_valide(&r.nom) {
                return Err(format!("realm {:?} : nom non admis", r.nom));
            }
            if r.nom == super::REALM_MASTER {
                return Err(
                    "le realm master n'est ni lu ni écrit : il ne peut pas être couvert".into(),
                );
            }
            if !vus.insert(r.nom.clone()) {
                return Err(format!("realm {} déclaré deux fois", r.nom));
            }
            if let Some(c) = &r.client_acces {
                if c.is_empty() || c.chars().any(|ch| ch.is_whitespace() || ch.is_control()) {
                    return Err(format!("realm {} : client_acces invalide", r.nom));
                }
            }
        }
        Ok(())
    }

    pub fn realm(&self, nom: &str) -> Option<&RealmCouvert> {
        self.realms.iter().find(|r| r.nom == nom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const OK: &str = "version: 1\nbase_url: https://auth.silvain.eu\nrealms:\n  - nom: Silvain.Eu\n    client_acces: deployer-acces\n  - nom: riftbound\nsysteme: [authentik-*]\n";

    #[test]
    fn lit_le_fichier_central() {
        let c = CentralConfig::from_yaml(OK).unwrap();
        assert_eq!(c.realms.len(), 2);
        assert_eq!(c.realms[1].client_acces(), "deployer-acces");
        assert_eq!(c.validation_supplementaire, Seuils::default());
        assert_eq!(c.systeme, vec!["authentik-*"]);
    }

    #[test]
    fn refuse_champ_inconnu_master_et_http() {
        assert!(CentralConfig::from_yaml(&format!("{OK}clients: []\n")).is_err());
        assert!(CentralConfig::from_yaml(&OK.replace("riftbound", "master"))
            .unwrap_err()
            .contains("master"));
        assert!(CentralConfig::from_yaml(&OK.replace("https://", "http://")).is_err());
        assert!(CentralConfig::from_yaml(&OK.replace("riftbound", "Silvain.Eu")).is_err());
        assert!(CentralConfig::from_yaml(&OK.replace("version: 1", "version: 2")).is_err());
    }
}
