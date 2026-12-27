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
    /// Ancienne section, **ignorée** : l'affectation de rôles aux comptes de service reste manuelle (hors deployer). Acceptée pour ne pas
    /// casser le chargement d'un fichier qui la contiendrait ; la validation le signale par un avertissement non bloquant.
    #[serde(default)]
    pub roles_compte_service: Option<serde_yaml::Value>,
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
    /// Facultative (aucune URL n'est obligatoire) : vide = pas de racine, les redirections doivent alors être absolues.
    #[serde(default)]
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
    /// Rôles du client : forme simple (`- admin`) et forme détaillée (`- nom: admin`, description, rôles agrégés) coexistent dans la liste.
    #[serde(default)]
    pub client: Vec<RoleDecl>,
    /// Absent : un `roles:` explicite est la source de vérité (les rôles et agrégats non déclarés sont proposés à la suppression, ligne à
    /// cocher du plan). `false` : ils sont conservés.
    #[serde(default)]
    pub supprimer_orphelins: Option<bool>,
}

/// Un rôle de client : le nom seul (forme simple, historique) ou un mapping détaillé. Les deux formes se mélangent librement.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum RoleDecl {
    Simple(String),
    Detail(RoleDetail),
}

/// Forme détaillée d'un rôle de client. Tout est facultatif sauf `nom`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleDetail {
    pub nom: String,
    #[serde(default)]
    pub description: Option<String>,
    /// Rôles agrégés (rôle composite) : le rôle donne aussi tous ceux-là.
    #[serde(default)]
    pub agrege: Vec<RoleAgrege>,
    /// Attributs non sensibles du rôle (clé → valeurs).
    #[serde(default)]
    pub attributs: BTreeMap<String, Vec<String>>,
}

/// Rôle agrégé : une chaîne = autre rôle du MÊME client ; `{ realm: nom }` = rôle de realm ; `{ client: client_id, role: nom }` = rôle d'un
/// autre client (externe à ce client : seule sa forme est vérifiée).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(untagged)]
pub enum RoleAgrege {
    Meme(String),
    Realm { realm: String },
    Client { client: String, role: String },
}

/// Clients INTÉGRÉS de Keycloak : leurs rôles (realm-management, broker, account…) sont gérés hors du deployer, comme les rôles de realm.
/// Le deployer ne les crée, ne les modifie ni ne les supprime jamais.
pub const CLIENTS_INTEGRES: [&str; 6] = [
    "realm-management",
    "broker",
    "account",
    "account-console",
    "admin-cli",
    "security-admin-console",
];

pub fn client_integre(client_id: &str) -> bool {
    CLIENTS_INTEGRES.contains(&client_id)
}

/// Rôle créé par Keycloak lui-même (autorisations) : jamais proposé à la suppression.
pub const ROLES_RESERVES: [&str; 1] = ["uma_protection"];

impl RoleDecl {
    pub fn nom(&self) -> &str {
        match self {
            RoleDecl::Simple(n) => n,
            RoleDecl::Detail(d) => &d.nom,
        }
    }
    pub fn agrege(&self) -> &[RoleAgrege] {
        match self {
            RoleDecl::Simple(_) => &[],
            RoleDecl::Detail(d) => &d.agrege,
        }
    }
}

impl RolesDecl {
    /// Noms des rôles de client, quelle que soit la forme.
    pub fn noms(&self) -> Vec<&str> {
        self.client.iter().map(RoleDecl::nom).collect()
    }

    /// Doublons de nom (toutes formes confondues), agrégats vers un rôle du même client inexistant ou vers soi-même, cycles.
    pub fn valider(&self, client: &str) -> Result<(), String> {
        let mut vus = std::collections::BTreeSet::new();
        for n in self.noms() {
            if n.trim().is_empty() {
                return Err(format!("client {client} : un rôle a un nom vide"));
            }
            if !vus.insert(n) {
                return Err(format!(
                    "client {client} : rôle {n} déclaré deux fois (forme simple et/ou détaillée)"
                ));
            }
        }
        for r in &self.client {
            for a in r.agrege() {
                if let RoleAgrege::Meme(cible) = a {
                    if cible == r.nom() {
                        return Err(format!(
                            "client {client} : le rôle {} ne peut pas s'agréger lui-même",
                            r.nom()
                        ));
                    }
                    if !vus.contains(cible.as_str()) {
                        return Err(format!(
                            "client {client} : le rôle {} agrège {cible}, qui n'est pas déclaré dans `roles.client` (pour un rôle de realm : `{{ realm: {cible} }}`, d'un autre client : `{{ client: <client_id>, role: {cible} }}`)",
                            r.nom()
                        ));
                    }
                }
            }
        }
        // cycles entre rôles du même client (parcours en profondeur)
        fn visite<'a>(
            n: &'a str,
            roles: &'a [RoleDecl],
            pile: &mut Vec<&'a str>,
            ok: &mut std::collections::BTreeSet<&'a str>,
        ) -> Option<Vec<String>> {
            if ok.contains(n) {
                return None;
            }
            if let Some(i) = pile.iter().position(|x| *x == n) {
                return Some(pile[i..].iter().map(|x| x.to_string()).collect());
            }
            pile.push(n);
            if let Some(r) = roles.iter().find(|r| r.nom() == n) {
                for a in r.agrege() {
                    if let RoleAgrege::Meme(c) = a {
                        if let Some(cycle) = visite(c, roles, pile, ok) {
                            return Some(cycle);
                        }
                    }
                }
            }
            pile.pop();
            ok.insert(n);
            None
        }
        let mut ok = std::collections::BTreeSet::new();
        for n in self.noms() {
            if let Some(cycle) = visite(n, &self.client, &mut Vec::new(), &mut ok) {
                return Err(format!(
                    "client {client} : cycle entre rôles agrégés ({} → {})",
                    cycle.join(" → "),
                    cycle[0]
                ));
            }
        }
        Ok(())
    }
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
            if let Some(r) = &c.roles {
                r.valider(&c.client_id)?;
            }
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

    fn avec_roles(roles: &str) -> Result<StackFile, String> {
        StackFile::from_yaml(&format!(
            "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    mode: observe\n    roles:\n      client:\n{roles}"
        ))
    }

    #[test]
    fn les_deux_formes_de_role_coexistent_dans_la_meme_liste() {
        let f = avec_roles(
            "        - viewer\n        - nom: admin\n          description: Administre tout\n          agrege:\n            - viewer\n            - realm: offline_access\n            - { client: account, role: manage-account }\n          attributs:\n            famille: [gestion]\n        - editeur\n",
        )
        .unwrap();
        let r = f.clients[0].roles.as_ref().unwrap();
        assert_eq!(r.noms(), vec!["viewer", "admin", "editeur"]);
        assert!(matches!(r.client[0], RoleDecl::Simple(_)));
        let RoleDecl::Detail(d) = &r.client[1] else {
            panic!()
        };
        assert_eq!(d.description.as_deref(), Some("Administre tout"));
        assert_eq!(
            d.agrege,
            vec![
                RoleAgrege::Meme("viewer".into()),
                RoleAgrege::Realm {
                    realm: "offline_access".into()
                },
                RoleAgrege::Client {
                    client: "account".into(),
                    role: "manage-account".into()
                },
            ]
        );
    }

    #[test]
    fn les_roles_invalides_sont_refuses_avec_un_message_clair() {
        let e = avec_roles("        - admin\n        - nom: admin\n          description: x\n")
            .unwrap_err();
        assert!(e.contains("admin déclaré deux fois"), "{e}");
        let e = avec_roles("        - nom: a\n          agrege: [inconnu]\n").unwrap_err();
        assert!(e.contains("inconnu") && e.contains("realm:"), "{e}");
        let e = avec_roles("        - nom: a\n          agrege: [a]\n").unwrap_err();
        assert!(e.contains("s'agréger lui-même"), "{e}");
        let e = avec_roles("        - nom: a\n          agrege: [b]\n        - nom: b\n          agrege: [c]\n        - nom: c\n          agrege: [a]\n").unwrap_err();
        assert!(e.contains("cycle") && e.contains("a → b → c → a"), "{e}");
        // champ inconnu refusé dans la forme détaillée
        assert!(avec_roles("        - nom: a\n          couleur: bleu\n").is_err());
        // un rôle agrégé externe (realm, autre client) n'a pas à être déclaré ici
        assert!(avec_roles("        - nom: a\n          agrege: [{ realm: x }]\n").is_ok());
    }

    #[test]
    fn roles_compte_service_est_ignore_sans_casser_le_chargement() {
        let f = StackFile::from_yaml("version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n    mode: observe\n    roles_compte_service:\n      - realm-management/view-clients\n").unwrap();
        assert!(f.clients[0].roles_compte_service.is_some());
    }
}
