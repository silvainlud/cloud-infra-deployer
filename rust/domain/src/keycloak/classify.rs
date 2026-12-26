//! Classification des clients : fonction **pure**, évaluée à chaque lecture et de nouveau juste avant chaque écriture (relecture du
//! client vivant : parade au TOCTOU). Ordre fixe : système, puis attribut `deployer.managed`, puis déclaration (`keycloak.yaml`).
//! **Système gagne toujours**, même si le client porte l'attribut de propriété.

use super::central::CentralConfig;
use super::observed::{ClientObserve, ATTR_GERE, ATTR_ID, ATTR_SYSTEME};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};

/// Clients intégrés de chaque realm : jamais modifiables par le deployer, aucun fichier n'en retire un.
pub const BUILTIN_CLIENTS: &[&str] = &[
    "account",
    "account-console",
    "admin-cli",
    "broker",
    "realm-management",
    "security-admin-console",
];

/// Client OIDC de connexion à l'interface du deployer : le deployer ne doit jamais pouvoir se couper l'accès.
pub const DEPLOYER_UI_CLIENT: &str = "deployer";

/// Le realm `master` n'est ni couvert ni écrit.
pub const REALM_MASTER: &str = "master";

/// Pourquoi un client est protégé (affiché pour chaque ligne de l'onglet Système).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum RaisonSysteme {
    Integre,
    ClientDeRealm,
    BearerOnly,
    AccesDeployer,
    InterfaceDeployer,
    RealmMaster,
    FichierCentral,
    MarquageManuel,
    CompteDeServiceAdmin,
    RedirigeVersKeycloak,
}

impl RaisonSysteme {
    pub fn libelle(self) -> &'static str {
        match self {
            RaisonSysteme::Integre => "client intégré de Keycloak",
            RaisonSysteme::ClientDeRealm => "client de realm (…-realm)",
            RaisonSysteme::BearerOnly => "client bearer-only natif",
            RaisonSysteme::AccesDeployer => "client d'accès du deployer",
            RaisonSysteme::InterfaceDeployer => "client de connexion à l'interface du deployer",
            RaisonSysteme::RealmMaster => "realm master (non couvert)",
            RaisonSysteme::FichierCentral => "protégé par le fichier central",
            RaisonSysteme::MarquageManuel => "marqué deployer.systeme dans Keycloak",
            RaisonSysteme::CompteDeServiceAdmin => {
                "compte de service avec un rôle realm-management"
            }
            RaisonSysteme::RedirigeVersKeycloak => "redirige vers Keycloak lui-même",
        }
    }
}

/// Client géré : ne se construit **que** par [`classify`] (constructeur privé à ce module). Le port d'écriture n'accepte que ce type :
/// écrire sur un client système, non lié ou à examiner ne compile pas.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ClientGere {
    realm: String,
    id: String,
    client_id: String,
    uuid: String,
    ressource: Option<String>,
}

impl ClientGere {
    fn new(c: &ClientObserve, id: &str, ressource: Option<String>) -> Self {
        ClientGere {
            realm: c.realm.clone(),
            id: id.to_string(),
            client_id: c.client_id.clone(),
            uuid: c.uuid.clone(),
            ressource,
        }
    }
    pub fn realm(&self) -> &str {
        &self.realm
    }
    /// Identifiant logique (attribut `deployer.id`).
    pub fn id(&self) -> &str {
        &self.id
    }
    pub fn client_id(&self) -> &str {
        &self.client_id
    }
    pub fn uuid(&self) -> &str {
        &self.uuid
    }
    pub fn ressource(&self) -> Option<&str> {
        self.ressource.as_deref()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "classe", rename_all = "snake_case")]
pub enum Classe {
    Systeme { raison: RaisonSysteme },
    Gere(ClientGere),
    NonLie,
    AExaminer { raison: String },
}

impl Classe {
    /// Nom stable (valeur de `classe` dans l'API).
    pub fn nom(&self) -> &'static str {
        match self {
            Classe::Systeme { .. } => "systeme",
            Classe::Gere(_) => "gere",
            Classe::NonLie => "non_lie",
            Classe::AExaminer { .. } => "a_examiner",
        }
    }
    pub fn est_systeme(&self) -> bool {
        matches!(self, Classe::Systeme { .. })
    }
    pub fn raison(&self) -> Option<String> {
        match self {
            Classe::Systeme { raison } => Some(raison.libelle().to_string()),
            Classe::AExaminer { raison } => Some(raison.clone()),
            _ => None,
        }
    }
}

/// Protections propres à la configuration : elles **s'ajoutent** aux protections intégrées au code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Protections {
    /// `client_id` des clients d'accès du deployer (dans chaque realm couvert).
    pub acces: BTreeSet<String>,
    pub interface: String,
    /// Motifs du fichier central (`client_id` exacts ou avec `*`).
    pub motifs: Vec<String>,
    /// Hôtes de Keycloak (minuscules, sans point final) : une URL du client qui y pointe le rend système. Vide : règle inactive.
    pub hotes_keycloak: Vec<String>,
}

impl Default for Protections {
    fn default() -> Self {
        Protections {
            acces: BTreeSet::from([super::ACCES_CLIENT_ID_PAR_DEFAUT.to_string()]),
            interface: DEPLOYER_UI_CLIENT.to_string(),
            motifs: vec![],
            hotes_keycloak: vec![],
        }
    }
}

impl Protections {
    pub fn from_central(
        c: &CentralConfig,
        acces_supplementaires: impl IntoIterator<Item = String>,
    ) -> Self {
        let mut acces: BTreeSet<String> = c
            .realms
            .iter()
            .map(|r| r.client_acces().to_string())
            .collect();
        acces.insert(super::ACCES_CLIENT_ID_PAR_DEFAUT.to_string());
        acces.extend(acces_supplementaires);
        Protections {
            acces,
            interface: DEPLOYER_UI_CLIENT.to_string(),
            motifs: c.systeme.clone(),
            hotes_keycloak: vec![],
        }
    }
    /// Ajoute l'hôte de `KEYCLOAK_BASE_URL` (paramètre pur : le domaine ne lit jamais l'environnement). Adresse illisible : sans effet.
    pub fn avec_url_keycloak(mut self, url: &str) -> Self {
        if let Some(h) = hote_http(url) {
            if !self.hotes_keycloak.contains(&h) {
                self.hotes_keycloak.push(h);
            }
        }
        self
    }
}

/// Hôte d'une URL http(s), comparable : minuscules, sans point final. Autre schéma ou URL relative : `None`.
fn hote_http(u: &str) -> Option<String> {
    let p = url::Url::parse(u.trim()).ok()?;
    if !matches!(p.scheme(), "http" | "https") {
        return None;
    }
    Some(p.host_str()?.trim_end_matches('.').to_ascii_lowercase())
}

fn pointe_vers_keycloak(c: &ClientObserve, p: &Protections) -> bool {
    !p.hotes_keycloak.is_empty()
        && c.redirections
            .iter()
            .chain(c.autres_urls.iter())
            .filter_map(|u| hote_http(u))
            .any(|h| p.hotes_keycloak.contains(&h))
}

/// Un client déclaré dans un `keycloak.yaml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Declare {
    pub realm: String,
    pub id: String,
    pub client_id: String,
    /// Ressource du catalogue qu'indique la déclaration (`ressource:` ou première cible d'injection).
    pub ressource: Option<String>,
}

/// Déclarations du dépôt lu, plus les `deployer.id` en double observés dans Keycloak.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Declarations {
    declares: Vec<Declare>,
    doubles: BTreeSet<(String, String)>,
}

impl Declarations {
    pub fn new(declares: Vec<Declare>) -> Self {
        Declarations {
            declares,
            doubles: BTreeSet::new(),
        }
    }
    /// Relève les `deployer.id` portés par plusieurs clients d'un même realm.
    pub fn avec_observes(mut self, clients: &[ClientObserve]) -> Self {
        let mut vus: BTreeMap<(String, String), u32> = BTreeMap::new();
        for c in clients {
            if let Some(id) = c.attribut(ATTR_ID) {
                *vus.entry((c.realm.clone(), id.to_string())).or_default() += 1;
            }
        }
        self.doubles = vus
            .into_iter()
            .filter(|(_, n)| *n > 1)
            .map(|(k, _)| k)
            .collect();
        self
    }
    pub fn declares(&self) -> &[Declare] {
        &self.declares
    }
}

fn motif_correspond(motif: &str, texte: &str) -> bool {
    let (m, t) = (motif.to_ascii_lowercase(), texte.to_ascii_lowercase());
    if !m.contains('*') {
        return m == t;
    }
    let morceaux: Vec<&str> = m.split('*').collect();
    let (premier, dernier) = (morceaux[0], morceaux[morceaux.len() - 1]);
    if !t.starts_with(premier) || !t.ends_with(dernier) || t.len() < premier.len() + dernier.len() {
        return false;
    }
    let mut pos = premier.len();
    let fin = t.len() - dernier.len();
    for mid in &morceaux[1..morceaux.len() - 1] {
        match t[pos..fin].find(mid) {
            Some(i) => pos += i + mid.len(),
            None => return false,
        }
    }
    true
}

fn raison_systeme(c: &ClientObserve, p: &Protections) -> Option<RaisonSysteme> {
    let id = c.client_id.as_str();
    if BUILTIN_CLIENTS.iter().any(|b| b.eq_ignore_ascii_case(id)) {
        return Some(RaisonSysteme::Integre);
    }
    if id.to_ascii_lowercase().ends_with("-realm") {
        return Some(RaisonSysteme::ClientDeRealm);
    }
    // Prudence : un client bearer-only est protégé (les natifs le sont tous). Voir la note du compte rendu : le profil `bearer`
    // d'un `keycloak.yaml` ne pourra être géré que si cette règle est assouplie à l'étape 3.
    if c.bearer_only {
        return Some(RaisonSysteme::BearerOnly);
    }
    if p.acces.iter().any(|a| a.eq_ignore_ascii_case(id)) {
        return Some(RaisonSysteme::AccesDeployer);
    }
    if p.interface.eq_ignore_ascii_case(id) {
        return Some(RaisonSysteme::InterfaceDeployer);
    }
    if c.realm.eq_ignore_ascii_case(REALM_MASTER) {
        return Some(RaisonSysteme::RealmMaster);
    }
    if p.motifs.iter().any(|m| motif_correspond(m, id)) {
        return Some(RaisonSysteme::FichierCentral);
    }
    if pointe_vers_keycloak(c, p) {
        return Some(RaisonSysteme::RedirigeVersKeycloak);
    }
    if c.attribut_vrai(ATTR_SYSTEME) {
        return Some(RaisonSysteme::MarquageManuel);
    }
    if c.service_realm_management == Some(true) {
        return Some(RaisonSysteme::CompteDeServiceAdmin);
    }
    None
}

fn a_examiner(raison: &str) -> Classe {
    Classe::AExaminer {
        raison: raison.to_string(),
    }
}

/// Classe d'un client. Fonction pure ; l'ordre d'évaluation est fixe (système, attribut, déclaration).
pub fn classify(
    client: &ClientObserve,
    declarations: &Declarations,
    protections: &Protections,
) -> Classe {
    if let Some(raison) = raison_systeme(client, protections) {
        return Classe::Systeme { raison };
    }
    if !client.attribut_vrai(ATTR_GERE) {
        return Classe::NonLie;
    }
    let Some(id) = client.attribut(ATTR_ID).filter(|i| !i.is_empty()) else {
        return a_examiner("attribut deployer.managed sans deployer.id");
    };
    if declarations
        .doubles
        .contains(&(client.realm.clone(), id.to_string()))
    {
        return a_examiner("deployer.id en double dans le realm");
    }
    let memes: Vec<&Declare> = declarations
        .declares
        .iter()
        .filter(|d| d.id == id)
        .collect();
    match memes.as_slice() {
        [] => a_examiner("client marqué géré mais absent de tout keycloak.yaml"),
        [d] => {
            if d.realm != client.realm {
                a_examiner("déclaré dans un autre realm")
            } else if d.client_id != client.client_id {
                a_examiner("client_id différent de la déclaration")
            } else {
                Classe::Gere(ClientGere::new(client, id, d.ressource.clone()))
            }
        }
        _ => a_examiner("identifiant logique déclaré plusieurs fois"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycloak::StackFile;

    fn client(realm: &str, client_id: &str) -> ClientObserve {
        ClientObserve {
            realm: realm.into(),
            uuid: format!("uuid-{client_id}"),
            client_id: client_id.into(),
            actif: true,
            protocole: "openid-connect".into(),
            ..Default::default()
        }
    }
    fn marque(mut c: ClientObserve, id: Option<&str>) -> ClientObserve {
        c.attributs.insert(ATTR_GERE.into(), "true".into());
        if let Some(i) = id {
            c.attributs.insert(ATTR_ID.into(), i.into());
        }
        c
    }
    fn decl(realm: &str, id: &str, client_id: &str) -> Declare {
        Declare {
            realm: realm.into(),
            id: id.into(),
            client_id: client_id.into(),
            ressource: Some("data2/dozzle".into()),
        }
    }

    #[test]
    fn tout_client_integre_est_systeme_meme_avec_l_attribut_et_une_declaration() {
        for realm in ["Silvain.Eu", "headScale.silvain.eu", "riftbound", "master"] {
            for b in BUILTIN_CLIENTS {
                let decls = Declarations::new(vec![decl(realm, "x", b)]);
                let c = marque(client(realm, b), Some("x"));
                let nu = client(realm, b);
                for cl in [&c, &nu] {
                    let classe = classify(cl, &decls, &Protections::default());
                    assert!(classe.est_systeme(), "{realm}/{b} -> {classe:?}");
                }
                // casse différente : toujours protégé
                let maj = marque(client(realm, &b.to_uppercase()), Some("x"));
                assert!(classify(&maj, &decls, &Protections::default()).est_systeme());
            }
        }
    }

    #[test]
    fn systeme_pour_clients_de_realm_acces_interface_master_motifs_et_marquage() {
        let p = Protections {
            motifs: vec!["authentik-*".into(), "*-legacy".into(), "a*b*c".into()],
            ..Default::default()
        };
        let d = Declarations::default();
        for (realm, id, attendu) in [
            ("Silvain.Eu", "mon-realm", RaisonSysteme::ClientDeRealm),
            ("Silvain.Eu", "deployer-acces", RaisonSysteme::AccesDeployer),
            ("Silvain.Eu", "deployer", RaisonSysteme::InterfaceDeployer),
            ("master", "quelconque", RaisonSysteme::RealmMaster),
            (
                "Silvain.Eu",
                "authentik-prod",
                RaisonSysteme::FichierCentral,
            ),
            ("Silvain.Eu", "vieux-legacy", RaisonSysteme::FichierCentral),
            ("Silvain.Eu", "aXXbYYc", RaisonSysteme::FichierCentral),
        ] {
            assert_eq!(
                classify(&marque(client(realm, id), Some("x")), &d, &p),
                Classe::Systeme { raison: attendu },
                "{realm}/{id}"
            );
        }
        let mut m = client("Silvain.Eu", "x");
        m.attributs.insert(ATTR_SYSTEME.into(), "true".into());
        assert!(classify(&m, &d, &p).est_systeme());
        let mut s = client("Silvain.Eu", "svc");
        s.service_realm_management = Some(true);
        assert!(classify(&s, &d, &p).est_systeme());
        let mut b = client("Silvain.Eu", "api");
        b.bearer_only = true;
        assert!(classify(&b, &d, &p).est_systeme());
        assert_eq!(
            classify(&client("Silvain.Eu", "autre"), &d, &p),
            Classe::NonLie
        );
        assert!(!motif_correspond("a*b*c", "ab"));
        assert!(!motif_correspond("authentik-*", "authentik"));
    }

    #[test]
    fn gere_exige_attribut_et_declaration_concordante() {
        let decls = Declarations::new(vec![decl("Silvain.Eu", "dozzle", "dozzle")]);
        let p = Protections::default();
        let ok = marque(client("Silvain.Eu", "dozzle"), Some("dozzle"));
        match classify(&ok, &decls, &p) {
            Classe::Gere(g) => {
                assert_eq!(
                    (g.realm(), g.id(), g.client_id()),
                    ("Silvain.Eu", "dozzle", "dozzle")
                );
                assert_eq!(g.ressource(), Some("data2/dozzle"));
            }
            autre => panic!("{autre:?}"),
        }
        // déclaré mais sans attribut : non lié (candidat à l'adoption)
        assert_eq!(
            classify(&client("Silvain.Eu", "dozzle"), &decls, &p),
            Classe::NonLie
        );
        // attribut à une autre valeur que true : non lié
        let mut faux = client("Silvain.Eu", "dozzle");
        faux.attributs.insert(ATTR_GERE.into(), "false".into());
        assert_eq!(classify(&faux, &decls, &p), Classe::NonLie);
    }

    #[test]
    fn a_examiner_dans_tous_les_cas_ambigus() {
        let p = Protections::default();
        let decls = Declarations::new(vec![decl("Silvain.Eu", "dozzle", "dozzle")]);
        let cas = [
            marque(client("Silvain.Eu", "dozzle"), None),
            marque(client("Silvain.Eu", "inconnu"), Some("inconnu")),
            marque(client("riftbound", "dozzle"), Some("dozzle")),
            marque(client("Silvain.Eu", "autre-nom"), Some("dozzle")),
        ];
        for c in &cas {
            assert_eq!(classify(c, &decls, &p).nom(), "a_examiner", "{c:?}");
        }
        // déclaration en double
        let deux = Declarations::new(vec![
            decl("Silvain.Eu", "d", "d"),
            decl("riftbound", "d", "d"),
        ]);
        assert_eq!(
            classify(&marque(client("Silvain.Eu", "d"), Some("d")), &deux, &p).nom(),
            "a_examiner"
        );
        // deployer.id en double dans Keycloak
        let a = marque(client("Silvain.Eu", "dozzle"), Some("dozzle"));
        let b = marque(client("Silvain.Eu", "dozzle-bis"), Some("dozzle"));
        let avec = decls.clone().avec_observes(&[a.clone(), b]);
        assert_eq!(classify(&a, &avec, &p).nom(), "a_examiner");
        assert_eq!(
            classify(&a, &decls.avec_observes(std::slice::from_ref(&a)), &p).nom(),
            "gere"
        );
    }

    fn vers(urls: &[&str], autres: &[&str]) -> ClientObserve {
        let mut c = client("Silvain.Eu", "app");
        c.redirections = urls.iter().map(|u| u.to_string()).collect();
        c.autres_urls = autres.iter().map(|u| u.to_string()).collect();
        c
    }
    fn prot_kc() -> Protections {
        Protections::default().avec_url_keycloak("https://auth.silvain.eu")
    }

    #[test]
    fn une_url_vers_l_hote_de_keycloak_rend_le_client_systeme() {
        let p = prot_kc();
        let d = Declarations::default();
        for ok in [
            "https://auth.silvain.eu",
            "https://auth.silvain.eu/realms/x/account",
            "https://auth.silvain.eu:443/cb",
            "https://auth.silvain.eu:8443/cb",
            "http://auth.silvain.eu/cb",
            "https://AUTH.Silvain.EU/cb",
            "https://auth.silvain.eu./cb",
            "https://auth.silvain.eu/*",
        ] {
            let c = vers(&[ok], &[]);
            match classify(&c, &d, &p) {
                Classe::Systeme { raison } => {
                    assert_eq!(raison, RaisonSysteme::RedirigeVersKeycloak, "{ok}")
                }
                x => panic!("{ok} : {x:?}"),
            }
        }
        // les autres URL du client comptent aussi (rootUrl, baseUrl, adminUrl, déconnexion)
        assert!(classify(&vers(&[], &["https://auth.silvain.eu/admin"]), &d, &p).est_systeme());
    }

    #[test]
    fn hote_voisin_sous_domaine_piege_relatif_et_autre_schema_ne_correspondent_pas() {
        let p = prot_kc();
        let d = Declarations::default();
        for ko in [
            "https://auth.silvain.eu.evil.com/cb",
            "https://evil.com/auth.silvain.eu",
            "https://evil.com/?u=https://auth.silvain.eu",
            "https://sub.auth.silvain.eu/cb",
            "https://xauth.silvain.eu/cb",
            "https://auth.silvain.eu@evil.com/cb",
            "/cb",
            "auth.silvain.eu/cb",
            "app://auth.silvain.eu/cb",
            "javascript://auth.silvain.eu/%0aalert(1)",
            "",
        ] {
            let c = vers(&[ko], &[]);
            assert_eq!(classify(&c, &d, &p), Classe::NonLie, "{ko}");
        }
    }

    #[test]
    fn la_regle_est_inactive_sans_adresse_de_keycloak_et_ignore_une_adresse_illisible() {
        let d = Declarations::default();
        let c = vers(&["https://auth.silvain.eu/cb"], &[]);
        assert_eq!(classify(&c, &d, &Protections::default()), Classe::NonLie);
        let p = Protections::default().avec_url_keycloak("pas une url");
        assert_eq!(classify(&c, &d, &p), Classe::NonLie);
    }

    #[test]
    fn un_client_declare_et_marque_qui_redirige_vers_keycloak_reste_systeme() {
        let p = prot_kc();
        let decls = Declarations::new(vec![decl("Silvain.Eu", "app", "app")]);
        let mut c = marque(client("Silvain.Eu", "app"), Some("app"));
        c.redirections = vec!["https://auth.silvain.eu/cb".into()];
        assert!(classify(&c, &decls, &p).est_systeme());
        // les écritures (création/adoption/suppression) sont donc refusées par les gardes existantes
        let d = StackFile::from_yaml("version: 1\nclients:\n  - {id: app, realm: Silvain.Eu, client_id: app, profil: web-confidentiel, urls: {racine: 'https://app.silvain.eu'}}\n").unwrap().clients.remove(0);
        assert!(crate::keycloak::a_adopter(&d, &c, &p).is_err());
        assert!(crate::keycloak::a_supprimer(&c, &decls, &p, "app").is_err());
    }
}
