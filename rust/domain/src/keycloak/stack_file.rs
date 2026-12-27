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
    /// Rôles affectés au COMPTE DE SERVICE du client (profil `service`, ou simple observation). Les rôles de REALM n'y figurent qu'en
    /// observation (`mode: observe`) : le deployer n'affecte, ne modifie ni ne retire jamais un rôle de realm.
    #[serde(default)]
    pub roles_compte_service: Vec<RoleCompteService>,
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

/// Rôle d'un compte de service. Les rôles de realm et des clients intégrés (realm-management…) sont **documentaires** : présents dans le
/// fichier, captés et affichés, jamais synchronisés. Forme simple : `"client_id/rôle"` (rôle de CLIENT). Détaillée : `{ client, role, justification }` ;
/// `{ realm: nom }` = rôle de REALM, **lecture seule** (hors deployer).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(untagged)]
pub enum RoleCompteService {
    Simple(String),
    Client(RoleCompteClient),
    Realm(RoleCompteRealm),
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleCompteClient {
    pub client: String,
    pub role: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoleCompteRealm {
    pub realm: String,
}

/// Clients INTÉGRÉS de Keycloak : leurs rôles (realm-management, broker, account…) sont gérés hors du deployer, comme les rôles de realm.
/// Ils peuvent être lus et affichés (lecture seule), jamais créés, modifiés, supprimés ni affectés.
pub const CLIENTS_HORS_DEPLOYER: [&str; 6] = [
    "realm-management",
    "broker",
    "account",
    "account-console",
    "admin-cli",
    "security-admin-console",
];

pub fn hors_deployer(client: &str) -> bool {
    CLIENTS_HORS_DEPLOYER.contains(&client)
}

/// Affectation de rôle de client applicatif à un compte de service : **seul** type qu'un port d'écriture peut recevoir. Il n'existe aucune
/// variante de rôle de realm, et le constructeur refuse les clients intégrés (realm-management…) : émettre l'écriture d'un tel rôle est
/// impossible par construction.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct AffectationClient {
    client: String,
    role: String,
}

impl AffectationClient {
    pub fn nouvelle(client: &str, role: &str) -> Option<Self> {
        (!client.trim().is_empty() && !role.trim().is_empty() && !hors_deployer(client)).then(
            || Self {
                client: client.to_string(),
                role: role.to_string(),
            },
        )
    }
    pub fn client(&self) -> &str {
        &self.client
    }
    pub fn role(&self) -> &str {
        &self.role
    }
}

impl RoleCompteService {
    /// `(client, rôle)` pour un rôle de client, sous les deux formes.
    pub fn client_role(&self) -> Option<(String, String)> {
        match self {
            RoleCompteService::Simple(t) => t
                .split_once('/')
                .map(|(c, r)| (c.to_string(), r.to_string())),
            RoleCompteService::Client(c) => Some((c.client.clone(), c.role.clone())),
            RoleCompteService::Realm(_) => None,
        }
    }
    pub fn est_realm(&self) -> bool {
        matches!(self, RoleCompteService::Realm(_))
    }
}

impl ClientDecl {
    /// Affectations de rôles de client applicatif à écrire. Jamais de rôle de realm ni de client intégré (realm-management…) : filtrés ici,
    /// et le type de retour ne peut pas les porter.
    pub fn affectations_compte_service(&self) -> Vec<AffectationClient> {
        self.roles_compte_service
            .iter()
            .filter_map(|r| {
                let (client, role) = r.client_role()?;
                AffectationClient::nouvelle(&client, &role)
            })
            .collect()
    }

    /// Rôles déclarés qui relèvent du realm ou d'un client intégré (hors deployer : lecture seule).
    pub fn roles_hors_deployer(&self) -> Vec<String> {
        self.roles_compte_service
            .iter()
            .filter_map(|r| match r {
                RoleCompteService::Realm(x) => Some(format!("realm : {}", x.realm)),
                other => other
                    .client_role()
                    .filter(|(c, _)| hors_deployer(c))
                    .map(|(c, ro)| format!("{c} / {ro}")),
            })
            .collect()
    }

    /// Règles des rôles du compte de service : seulement avec un compte de service (profil `service` ou observation). Les rôles de realm et
    /// des clients intégrés sont acceptés à titre documentaire (jamais synchronisés). Forme simple `client_id/rôle`, pas de doublon.
    pub fn valider_roles_compte_service(&self) -> Result<(), String> {
        if self.roles_compte_service.is_empty() {
            return Ok(());
        }
        let id = &self.client_id;
        if !self.observe() && self.profil != Some(Profil::Service) {
            return Err(format!(
                "client {id} : `roles_compte_service` n'est admis que si le compte de service est activé (profil `service`) ou en `mode: observe`"
            ));
        }
        let mut vus = std::collections::BTreeSet::new();
        for r in &self.roles_compte_service {
            if let RoleCompteService::Realm(x) = r {
                // rôle de realm : documentaire, accepté partout, jamais synchronisé
                if x.realm.trim().is_empty() {
                    return Err(format!("client {id} : rôle de realm sans nom"));
                }
                if !vus.insert(format!("realm:{}", x.realm)) {
                    return Err(format!("client {id} : rôle de realm {} répété", x.realm));
                }
                continue;
            }
            let Some((c, ro)) = r
                .client_role()
                .filter(|(c, ro)| !c.trim().is_empty() && !ro.trim().is_empty())
            else {
                return Err(format!(
                    "client {id} : rôle de compte de service illisible (forme simple : `client_id/rôle`, ex. `mon-client/lecteur`)"
                ));
            };
            if !vus.insert(format!("{c}/{ro}")) {
                return Err(format!(
                    "client {id} : rôle {c}/{ro} répété (formes simple et détaillée confondues)"
                ));
            }
        }
        Ok(())
    }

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
    /// Rôles du client : forme simple (`- admin`) et forme détaillée (`- nom: admin`, description, rôles agrégés) coexistent dans la liste.
    #[serde(default)]
    pub client: Vec<RoleDecl>,
    #[serde(default)]
    pub supprimer_orphelins: bool,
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
            c.valider_roles_compte_service()?;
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

    fn avec_sa(entete: &str, roles: &str) -> Result<StackFile, String> {
        StackFile::from_yaml(&format!(
            "version: 1\nclients:\n  - id: a\n    realm: R\n    client_id: a\n{entete}    roles_compte_service:\n{roles}"
        ))
    }

    #[test]
    fn un_role_de_realm_est_documentaire_accepte_partout_jamais_ecrivable() {
        let f = avec_sa(
            "    profil: service\n",
            "      - realm: admin\n      - mon-api/lecteur\n",
        )
        .unwrap();
        let c = &f.clients[0];
        assert_eq!(c.roles_compte_service.len(), 2);
        assert!(c.roles_compte_service[0].est_realm());
        let w = c.affectations_compte_service();
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].role(), "lecteur");
    }

    #[test]
    fn les_roles_du_compte_de_service_exigent_un_compte_de_service() {
        let e = avec_sa(
            "    profil: web-confidentiel\n    urls: { racine: https://a }\n",
            "      - realm-management/view-clients\n",
        )
        .unwrap_err();
        assert!(e.contains("compte de service est activé"), "{e}");
        assert!(avec_sa(
            "    profil: service\n",
            "      - realm-management/view-clients\n"
        )
        .is_ok());
        // formes simple et détaillée coexistent ; doublon entre les deux refusé
        assert!(avec_sa(
            "    profil: service\n",
            "      - mon-api/lecteur\n      - { client: autre-api, role: view-profile }\n"
        )
        .is_ok());
        let e = avec_sa(
            "    profil: service\n",
            "      - mon-api/lecteur\n      - { client: mon-api, role: lecteur }\n",
        )
        .unwrap_err();
        assert!(e.contains("répété"), "{e}");
        let e = avec_sa("    profil: service\n", "      - vue-clients\n").unwrap_err();
        assert!(e.contains("illisible"), "{e}");
    }

    #[test]
    fn les_roles_realm_management_et_des_clients_integres_sont_documentaires() {
        // acceptés sans erreur, y compris en profil service géré : documentaires, jamais synchronisés
        for r in [
            "realm-management/manage-users",
            "broker/read-token",
            "account/view-profile",
            "admin-cli/x",
        ] {
            let f = avec_sa("    profil: service\n", &format!("      - {r}\n")).unwrap();
            assert_eq!(f.clients[0].roles_hors_deployer().len(), 1, "{r}");
            assert!(f.clients[0].affectations_compte_service().is_empty(), "{r}");
        }
        let f = avec_sa("    profil: service\n", "      - { client: realm-management, role: view-clients }\n      - realm: x\n      - mon-api/lecteur\n").unwrap();
        let c = &f.clients[0];
        assert_eq!(c.roles_hors_deployer().len(), 2);
        // seul le rôle d'un client applicatif est écrivable
        assert_eq!(c.affectations_compte_service().len(), 1);
        // impossible par type : le constructeur refuse les clients intégrés
        assert!(AffectationClient::nouvelle("realm-management", "view-clients").is_none());
        assert!(AffectationClient::nouvelle("mon-api", "lecteur").is_some());
    }
}
