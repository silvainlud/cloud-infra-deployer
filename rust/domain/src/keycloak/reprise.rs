//! Reprise d'un client Keycloak existant dans une entrée `keycloak.yaml` (lien en `mode: observe`). Fonction **pure** : la
//! représentation complète lue dans Keycloak entre, le texte de l'entrée et un rapport sortent. Le rapport dit, pour chaque morceau,
//! s'il est **déduit** (profil, racine, formes abrégées), **repris** tel quel, ou **non repris** (jamais ignoré en silence).
//! Jamais repris : `secret`, `registrationAccessToken`, identifiants internes, clés et certificats privés, autorisations.

use super::stack_file::{hors_deployer, RoleAgrege, RoleCompteService};
use serde::Serialize;
use serde_json::Value as J;
use serde_yaml::{Mapping, Value as Y};
use std::collections::BTreeMap;

/// Lecture détaillée d'un client (déjà expurgée du secret par l'adaptateur ; la reprise l'écarte de toute façon).
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DetailClient {
    /// `ClientRepresentation` complète.
    pub client: J,
    pub roles: Vec<RoleClient>,
    /// Rôles du compte de service (role mappings de `service-account-user`) : `None` = non lus (ou pas de compte de service).
    pub roles_compte_service: Option<Vec<RoleCompteService>>,
    /// Ce qui n'a pas pu être lu (droits, indisponibilité) : listé « non repris ».
    pub non_lus: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RoleClient {
    pub nom: String,
    pub composite: bool,
    pub description: Option<String>,
    /// Rôles agrégés lus (`None` : le rôle est composite mais sa composition n'a pas pu être lue).
    pub composites: Option<Vec<RoleAgrege>>,
    /// Attributs du rôle (les noms sensibles sont écartés à la reprise).
    pub attributs: BTreeMap<String, Vec<String>>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Origine {
    Repris,
    Deduit,
    NonRepris,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct LigneRapport {
    pub section: String,
    pub origine: Origine,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Reprise {
    pub entree: String,
    pub rapport: Vec<LigneRapport>,
}

fn l(section: &str, origine: Origine, detail: impl Into<String>) -> LigneRapport {
    LigneRapport {
        section: section.into(),
        origine,
        detail: detail.into(),
    }
}

fn s(t: &str) -> Y {
    Y::String(t.into())
}

/// Entrée minimale (identité seule), utilisée quand le détail n'est pas disponible ou que sa reprise ne passerait pas la validation.
pub fn entree_minimale(id: &str, realm: &str, client_id: &str) -> String {
    let mut m = Mapping::new();
    m.insert(s("id"), s(id));
    m.insert(s("realm"), s(realm));
    m.insert(s("client_id"), s(client_id));
    m.insert(s("mode"), s("observe"));
    en_liste(m)
}

/// `- clé: valeur` indenté de deux espaces, comme le reste du fichier.
fn en_liste(m: Mapping) -> String {
    let t = serde_yaml::to_string(&vec![Y::Mapping(m)]).unwrap_or_default();
    indenter_sequences(&t)
        .lines()
        .map(|x| format!("  {x}\n"))
        .collect::<String>()
}

/// serde_yaml écrit les listes au même niveau que leur clé (`clé:\n- a`) ; la convention du dépôt (`.yamllint`, `indent-sequences`) est la
/// liste indentée sous sa clé (`clé:\n  - a`), comme dans les autres keycloak.yaml : un fichier ne doit pas mélanger les deux.
pub(crate) fn indenter_sequences(texte: &str) -> String {
    let lignes: Vec<&str> = texte.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut extra = vec![0usize; lignes.len()];
    for i in 0..lignes.len().saturating_sub(1) {
        let (l, suivante) = (lignes[i], lignes[i + 1]);
        let cle = l.trim_end().ends_with(':') && !l.trim_start().starts_with("- ");
        if !(cle && suivante.trim_start().starts_with("- ") && indent(suivante) == indent(l)) {
            continue;
        }
        let n = indent(suivante);
        for k in (i + 1)..lignes.len() {
            let (ik, lk) = (indent(lignes[k]), lignes[k].trim_start());
            if lk.is_empty() || ik > n || (ik == n && lk.starts_with("- ")) {
                extra[k] += 2;
            } else {
                break;
            }
        }
    }
    lignes
        .iter()
        .zip(extra)
        .map(|(l, e)| format!("{}{l}\n", " ".repeat(e)))
        .collect()
}

/// Noms d'attributs jamais repris (secrets, clés privées, mots de passe).
fn attribut_sensible(nom: &str) -> bool {
    let n = nom.to_ascii_lowercase();
    ["secret", "private", "password", "keystore", "registration"]
        .iter()
        .any(|m| n.contains(m))
}

fn origine_de(u: &str) -> Option<String> {
    let p = url::Url::parse(u).ok()?;
    let h = p.host_str()?;
    if !matches!(p.scheme(), "https" | "http") {
        return None;
    }
    Some(match p.port() {
        Some(port) => format!("{}://{h}:{port}", p.scheme()),
        None => format!("{}://{h}", p.scheme()),
    })
}

fn racine_valide(u: &str) -> Option<String> {
    let p = url::Url::parse(u).ok()?;
    let local = matches!(p.host_str(), Some("localhost" | "127.0.0.1"));
    if !(p.scheme() == "https" || (p.scheme() == "http" && local))
        || p.query().is_some()
        || p.fragment().is_some()
    {
        return None;
    }
    let o = origine_de(u)?;
    let chemin = p.path().trim_end_matches('/');
    Some(format!("{o}{chemin}"))
}

fn liste_chaines(v: Option<&J>) -> Vec<String> {
    v.and_then(J::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

fn agrege_yaml(a: &RoleAgrege) -> Y {
    match a {
        RoleAgrege::Meme(n) => s(n),
        RoleAgrege::Realm { realm } => {
            let mut m = Mapping::new();
            m.insert(s("realm"), s(realm));
            Y::Mapping(m)
        }
        RoleAgrege::Client { client, role } => {
            let mut m = Mapping::new();
            m.insert(s("client"), s(client));
            m.insert(s("role"), s(role));
            Y::Mapping(m)
        }
    }
}

fn seq(v: &[String]) -> Y {
    Y::Sequence(v.iter().map(|x| s(x)).collect())
}

/// Convertit une URL absolue en chemin relatif à `racine` quand elle en dérive.
fn relative(u: &str, racine: &str) -> String {
    match u.strip_prefix(racine) {
        Some(reste) if reste.starts_with('/') => reste.to_string(),
        _ => u.to_string(),
    }
}

fn est_vrai(v: Option<&J>) -> Option<bool> {
    v.and_then(J::as_bool)
}

/// Construit l'entrée complète d'un client existant. `id` : identifiant logique déjà choisi.
pub fn reprendre(id: &str, realm: &str, client_id: &str, d: &DetailClient) -> Reprise {
    let mut rap: Vec<LigneRapport> = vec![];
    let Some(c) = d.client.as_object() else {
        rap.push(l("client", Origine::NonRepris, "représentation illisible"));
        return Reprise {
            entree: entree_minimale(id, realm, client_id),
            rapport: rap,
        };
    };
    let mut e = Mapping::new();
    e.insert(s("id"), s(id));
    e.insert(s("realm"), s(realm));
    e.insert(s("client_id"), s(client_id));
    e.insert(s("mode"), s("observe"));
    let mut rep = Mapping::new(); // `representation` (échappatoire)
    let mut vu: Vec<&str> = vec!["id", "clientId", "secret", "registrationAccessToken"];

    // identité
    if let Some(n) = c
        .get("name")
        .and_then(J::as_str)
        .filter(|n| !n.is_empty() && *n != client_id)
    {
        e.insert(s("nom"), s(n));
        rap.push(l("nom", Origine::Repris, n));
    }
    vu.push("name");
    if c.get("protocol")
        .and_then(J::as_str)
        .unwrap_or("openid-connect")
        != "openid-connect"
    {
        rap.push(l(
            "protocole",
            Origine::NonRepris,
            "client non OpenID Connect : profil, URL, mappers et attributs ne sont pas repris",
        ));
        return Reprise {
            entree: en_liste(e),
            rapport: rap,
        };
    }
    vu.push("protocol");

    // profil
    let public = est_vrai(c.get("publicClient")).unwrap_or(false);
    let bearer = est_vrai(c.get("bearerOnly")).unwrap_or(false);
    let sa = est_vrai(c.get("serviceAccountsEnabled")).unwrap_or(false);
    let standard = est_vrai(c.get("standardFlowEnabled")).unwrap_or(true);
    let (profil, pourquoi) = if bearer {
        ("bearer", "bearerOnly = true")
    } else if public {
        ("spa-public-pkce", "publicClient = true")
    } else if sa && !standard {
        (
            "service",
            "compte de service actif, flux standard désactivé",
        )
    } else {
        ("web-confidentiel", "client confidentiel avec flux standard")
    };
    e.insert(s("profil"), s(profil));
    rap.push(l(
        "profil",
        Origine::Deduit,
        format!("{profil} ({pourquoi})"),
    ));
    vu.extend(["publicClient", "bearerOnly", "serviceAccountsEnabled"]);
    if sa && profil != "service" {
        rap.push(l(
            "serviceAccountsEnabled",
            Origine::NonRepris,
            "compte de service actif en plus d'un autre profil : non exprimable (réservé au profil service)",
        ));
    }

    // flux : seuls les écarts au profil vont dans `representation`
    let defauts: [(&str, bool); 3] = match profil {
        "service" => [
            ("standardFlowEnabled", false),
            ("implicitFlowEnabled", false),
            ("directAccessGrantsEnabled", false),
        ],
        "bearer" => [
            ("standardFlowEnabled", false),
            ("implicitFlowEnabled", false),
            ("directAccessGrantsEnabled", false),
        ],
        _ => [
            ("standardFlowEnabled", true),
            ("implicitFlowEnabled", false),
            ("directAccessGrantsEnabled", false),
        ],
    };
    for (nom, def) in defauts {
        vu.push(nom);
        if let Some(v) = est_vrai(c.get(nom)) {
            if v != def {
                rep.insert(s(nom), Y::Bool(v));
                rap.push(l(
                    nom,
                    Origine::Repris,
                    format!("{v} (différent du profil)"),
                ));
            }
        }
    }

    // URL
    let uris = liste_chaines(c.get("redirectUris"));
    let attributs: BTreeMap<String, String> = c
        .get("attributes")
        .and_then(J::as_object)
        .map(|o| {
            o.iter()
                .filter_map(|(k, v)| match v {
                    J::String(t) => Some((k.clone(), t.clone())),
                    J::Bool(b) => Some((k.clone(), b.to_string())),
                    J::Number(n) => Some((k.clone(), n.to_string())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    vu.extend([
        "rootUrl",
        "baseUrl",
        "adminUrl",
        "redirectUris",
        "webOrigins",
        "attributes",
    ]);
    let root = c.get("rootUrl").and_then(J::as_str).unwrap_or("");
    let base = c.get("baseUrl").and_then(J::as_str).unwrap_or("");
    let admin = c.get("adminUrl").and_then(J::as_str).unwrap_or("");
    let origines_kc = liste_chaines(c.get("webOrigins"));
    let sans_url = profil == "service" || profil == "bearer";
    let racine = if sans_url {
        None
    } else {
        racine_valide(root)
            .or_else(|| racine_valide(base))
            .or_else(|| {
                uris.iter().find_map(|u| {
                    origine_de(u).filter(|_| !u.contains('*') || u.matches('*').count() <= 1)
                })
            })
    };
    if let Some(rac) = &racine {
        let mut urls = Mapping::new();
        urls.insert(s("racine"), s(rac));
        let d_racine = if racine_valide(root).as_deref() == Some(rac) {
            "rootUrl"
        } else if racine_valide(base).as_deref() == Some(rac) {
            "baseUrl"
        } else {
            "origine de la première redirection"
        };
        rap.push(l(
            "urls.racine",
            Origine::Deduit,
            format!("{rac} (depuis {d_racine})"),
        ));
        let mut hotes: Vec<String> = vec![];
        let hote_racine = origine_de(rac).unwrap_or_default();
        let convertir = |u: &String, hotes: &mut Vec<String>| -> String {
            if let Some(o) = origine_de(u) {
                if o != hote_racine {
                    let h = url::Url::parse(u)
                        .ok()
                        .and_then(|p| p.host_str().map(String::from))
                        .unwrap_or_default();
                    if !h.is_empty() && !hotes.contains(&h) {
                        hotes.push(h);
                    }
                }
            }
            relative(u, rac)
        };
        let reds: Vec<String> = uris.iter().map(|u| convertir(u, &mut hotes)).collect();
        if reds.len() == 1 {
            urls.insert(s("redirection"), s(&reds[0]));
        } else if !reds.is_empty() {
            urls.insert(s("redirections"), seq(&reds));
        }
        if !reds.is_empty() {
            rap.push(l("urls.redirections", Origine::Repris, reds.join(", ")));
        }
        if uris.iter().any(|u| u.contains('*')) {
            rap.push(l("urls.redirections", Origine::NonRepris, "joker (*) présent : repris tel quel, la politique d'écriture le refusera à l'application"));
        }
        let deco: Vec<String> = attributs
            .get("post.logout.redirect.uris")
            .map(|t| {
                t.split("##")
                    .filter(|x| !x.is_empty())
                    .map(String::from)
                    .collect()
            })
            .unwrap_or_default();
        if deco.len() == 1 && deco[0] == "+" {
            rap.push(l(
                "urls.deconnexion",
                Origine::Deduit,
                "« + » : mêmes URI que les redirections (valeur par défaut, non écrite)",
            ));
        } else if !deco.is_empty() {
            let v: Vec<String> = deco.iter().map(|u| convertir(u, &mut hotes)).collect();
            if v != vec![String::new()]
                && !(v.len() == 1 && deco[0].trim_end_matches('/') == rac.as_str())
            {
                urls.insert(s("deconnexion"), seq(&v));
                rap.push(l("urls.deconnexion", Origine::Repris, v.join(", ")));
            }
        }
        let origine_defaut = origine_de(rac).unwrap_or_default();
        if !(origines_kc.is_empty() || origines_kc == vec![origine_defaut.clone()]) {
            if origines_kc == vec!["+".to_string()] {
                rep.insert(s("webOrigins"), seq(&origines_kc));
                rap.push(l(
                    "webOrigins",
                    Origine::Repris,
                    "« + » (dérivé des redirections) : dans representation",
                ));
            } else {
                urls.insert(s("origines"), seq(&origines_kc));
                rap.push(l("urls.origines", Origine::Repris, origines_kc.join(", ")));
            }
        }
        for (nom, v) in [("baseUrl", base), ("adminUrl", admin)] {
            if !v.is_empty() && v != rac && v.trim_end_matches('/') != rac {
                rep.insert(s(nom), s(v));
                rap.push(l(nom, Origine::Repris, v));
            }
        }
        if !root.is_empty() && racine_valide(root).as_deref() != Some(rac) {
            rep.insert(s("rootUrl"), s(root));
            rap.push(l("rootUrl", Origine::Repris, root));
        }
        if !hotes.is_empty() {
            urls.insert(s("hotes_supplementaires"), seq(&hotes));
            rap.push(l(
                "urls.hotes_supplementaires",
                Origine::Deduit,
                hotes.join(", "),
            ));
        }
        e.insert(s("urls"), Y::Mapping(urls));
    } else if !sans_url {
        rap.push(l("urls", Origine::NonRepris, "aucune racine https déductible (rootUrl, baseUrl ou redirections) : URL reprises dans representation"));
        for (nom, v) in [("rootUrl", root), ("baseUrl", base), ("adminUrl", admin)] {
            if !v.is_empty() {
                rep.insert(s(nom), s(v));
            }
        }
        if !uris.is_empty() {
            rep.insert(s("redirectUris"), seq(&uris));
        }
        if !origines_kc.is_empty() {
            rep.insert(s("webOrigins"), seq(&origines_kc));
        }
    } else {
        if !uris.is_empty() {
            rep.insert(s("redirectUris"), seq(&uris));
            rap.push(l(
                "redirectUris",
                Origine::Repris,
                format!(
                    "{} URI sur un profil {profil} : dans representation",
                    uris.len()
                ),
            ));
        }
        if !origines_kc.is_empty() {
            rep.insert(s("webOrigins"), seq(&origines_kc));
        }
        for (nom, v) in [("rootUrl", root), ("baseUrl", base), ("adminUrl", admin)] {
            if !v.is_empty() {
                rep.insert(s(nom), s(v));
            }
        }
    }

    // PKCE et attributs
    let mut attrs = Mapping::new();
    let mut ecartes = 0usize;
    for (k, v) in &attributs {
        if k.starts_with("deployer.") || k == "post.logout.redirect.uris" {
            continue;
        }
        if k == "pkce.code.challenge.method" {
            if (profil == "web-confidentiel" || profil == "spa-public-pkce") && v == "S256" {
                rap.push(l(
                    "pkce",
                    Origine::Deduit,
                    "S256 (imposé par le profil, non écrit)",
                ));
                continue;
            }
            if profil == "web-confidentiel" || profil == "spa-public-pkce" {
                rap.push(l(
                    "pkce",
                    Origine::Repris,
                    format!("{v:?} au lieu de S256 : repris dans representation.attributes"),
                ));
            }
        }
        if attribut_sensible(k) {
            ecartes += 1;
            continue;
        }
        attrs.insert(s(k), s(v));
    }
    if (profil == "web-confidentiel" || profil == "spa-public-pkce")
        && !attributs.contains_key("pkce.code.challenge.method")
    {
        rap.push(l("pkce", Origine::NonRepris, "PKCE non exigé dans Keycloak alors que le profil l'exige (S256) : une adoption l'ajouterait"));
    }
    if !attrs.is_empty() {
        rap.push(l(
            "attributs",
            Origine::Repris,
            format!(
                "{} attribut(s) non sensible(s) dans representation.attributes",
                attrs.len()
            ),
        ));
        rep.insert(s("attributes"), Y::Mapping(attrs));
    }
    if ecartes > 0 {
        rap.push(l("attributs", Origine::NonRepris, format!("{ecartes} attribut(s) sensible(s) (secret, clé privée, mot de passe) jamais repris")));
    }

    // champs simples
    for nom in ["description", "clientAuthenticatorType"] {
        vu.push(nom);
        if let Some(t) = c.get(nom).and_then(J::as_str).filter(|t| !t.is_empty()) {
            rep.insert(s(nom), s(t));
            rap.push(l(nom, Origine::Repris, t));
        }
    }
    for nom in [
        "enabled",
        "consentRequired",
        "frontchannelLogout",
        "fullScopeAllowed",
        "alwaysDisplayInConsole",
    ] {
        vu.push(nom);
        if let Some(b) = est_vrai(c.get(nom)) {
            rep.insert(s(nom), Y::Bool(b));
            rap.push(l(nom, Origine::Repris, b.to_string()));
        }
    }
    for nom in ["defaultClientScopes", "optionalClientScopes"] {
        vu.push(nom);
        let v = liste_chaines(c.get(nom));
        if !v.is_empty() {
            rep.insert(s(nom), seq(&v));
            rap.push(l(nom, Origine::Repris, v.join(", ")));
        }
    }

    // mappers
    vu.push("protocolMappers");
    let mut mappers: Vec<Y> = vec![];
    for m in c
        .get("protocolMappers")
        .and_then(J::as_array)
        .into_iter()
        .flatten()
    {
        let nom = m.get("name").and_then(J::as_str).unwrap_or("");
        let (y, abrege) = convertir_mapper(m);
        if let Some(y) = y {
            rap.push(l(
                &format!("mapper {nom}"),
                if abrege {
                    Origine::Deduit
                } else {
                    Origine::Repris
                },
                if abrege {
                    "forme abrégée"
                } else {
                    "forme complète (aucune forme abrégée ne correspond exactement)"
                },
            ));
            mappers.push(y);
        } else {
            rap.push(l(
                &format!("mapper {nom}"),
                Origine::NonRepris,
                "mapper illisible ou non OpenID Connect",
            ));
        }
    }
    if !mappers.is_empty() {
        e.insert(s("mappers"), Y::Sequence(mappers));
    }

    // rôles du client : forme simple par défaut, forme détaillée dès qu'il y a une description, des rôles agrégés ou des attributs
    if !d.roles.is_empty() {
        let mut liste = vec![];
        let noms: Vec<String> = d.roles.iter().map(|r| r.nom.clone()).collect();
        for r in &d.roles {
            let description = r.description.as_deref().filter(|x| !x.trim().is_empty());
            let agreges = r.composites.clone().unwrap_or_default();
            let attributs: BTreeMap<&String, &Vec<String>> = r
                .attributs
                .iter()
                .filter(|(k, v)| !attribut_sensible(k) && !v.is_empty())
                .collect();
            if description.is_none() && agreges.is_empty() && attributs.is_empty() {
                liste.push(s(&r.nom));
            } else {
                let mut m = Mapping::new();
                m.insert(s("nom"), s(&r.nom));
                if let Some(dsc) = description {
                    m.insert(s("description"), s(dsc));
                }
                if !agreges.is_empty() {
                    m.insert(
                        s("agrege"),
                        Y::Sequence(agreges.iter().map(agrege_yaml).collect()),
                    );
                }
                if !attributs.is_empty() {
                    let mut a = Mapping::new();
                    for (k, v) in attributs {
                        a.insert(s(k), seq(v));
                    }
                    m.insert(s("attributs"), Y::Mapping(a));
                }
                liste.push(Y::Mapping(m));
                let mut morceaux = vec![];
                if description.is_some() {
                    morceaux.push("description".to_string());
                }
                if !agreges.is_empty() {
                    morceaux.push(format!("agrège {}", agreges.len()));
                }
                rap.push(l(
                    &format!("roles.{}", r.nom),
                    Origine::Repris,
                    morceaux.join(", "),
                ));
            }
            if r.composite && r.composites.is_none() {
                rap.push(l(
                    &format!("roles.{}", r.nom),
                    Origine::NonRepris,
                    "rôle composite : sa composition n'a pas pu être lue",
                ));
            }
        }
        let mut r = Mapping::new();
        r.insert(s("client"), Y::Sequence(liste));
        e.insert(s("roles"), Y::Mapping(r));
        rap.push(l("roles.client", Origine::Repris, noms.join(", ")));
    }
    // rôles du compte de service : rôles de client repris ; rôles de REALM repris en observation seulement (hors deployer, lecture seule)
    if sa {
        match &d.roles_compte_service {
            Some(liste) if !liste.is_empty() => {
                let mut out = vec![];
                for r in liste {
                    match r {
                        RoleCompteService::Realm(x) => {
                            let mut m = Mapping::new();
                            m.insert(s("realm"), s(&x.realm));
                            out.push(Y::Mapping(m));
                            rap.push(l(
                                &format!("roles_compte_service.realm.{}", x.realm),
                                Origine::Repris,
                                "rôle de realm : hors deployer, lecture seule (jamais écrit)",
                            ));
                        }
                        other => {
                            let Some((client, role)) = other.client_role() else {
                                continue;
                            };
                            let mut m = Mapping::new();
                            m.insert(s("client"), s(&client));
                            m.insert(s("role"), s(&role));
                            out.push(Y::Mapping(m));
                            let detail = if hors_deployer(&client) {
                                "rôle d'un client intégré (realm-management…) : hors deployer, lecture seule (jamais écrit)"
                            } else {
                                "rôle de client du compte de service"
                            };
                            rap.push(l(
                                &format!("roles_compte_service.{client}/{role}"),
                                Origine::Repris,
                                detail,
                            ));
                        }
                    }
                }
                e.insert(s("roles_compte_service"), Y::Sequence(out));
            }
            Some(_) => {}
            None => rap.push(l(
                "roles_compte_service",
                Origine::NonRepris,
                "rôles du compte de service non lus",
            )),
        }
    }
    for n in &d.non_lus {
        rap.push(l("lecture", Origine::NonRepris, n.clone()));
    }

    // tout le reste est listé, jamais ignoré en silence
    if c.get("authorizationServicesEnabled").and_then(J::as_bool) == Some(true) {
        rap.push(l(
            "authorizationServicesEnabled",
            Origine::NonRepris,
            "services d'autorisation actifs : interdits dans le fichier, non repris",
        ));
    }
    let mut inconnus: Vec<&str> = c
        .keys()
        .map(String::as_str)
        .filter(|k| {
            !vu.contains(k)
                && ![
                    "authorizationServicesEnabled",
                    "authorizationSettings",
                    "access",
                    "origin",
                    "nodeReRegistrationTimeout",
                    "surrogateAuthRequired",
                    "notBefore",
                ]
                .contains(k)
        })
        .collect();
    inconnus.sort_unstable();
    if !inconnus.is_empty() {
        rap.push(l("autres champs", Origine::NonRepris, inconnus.join(", ")));
    }
    if !rep.is_empty() {
        e.insert(s("representation"), Y::Mapping(rep));
    }
    Reprise {
        entree: en_liste(e),
        rapport: rap,
    }
}

/// `(mapper, abrégé ?)`. Forme abrégée seulement si **toutes** les clés de configuration se traduisent exactement.
fn convertir_mapper(m: &J) -> (Option<Y>, bool) {
    let nom = m.get("name").and_then(J::as_str);
    let type_ = m.get("protocolMapper").and_then(J::as_str);
    let (Some(nom), Some(type_)) = (nom, type_) else {
        return (None, false);
    };
    if m.get("protocol")
        .and_then(J::as_str)
        .is_some_and(|p| p != "openid-connect")
    {
        return (None, false);
    }
    let cfg: BTreeMap<String, String> = m
        .get("config")
        .and_then(J::as_object)
        .map(|o| {
            o.iter()
                .filter(|(k, _)| !attribut_sensible(k))
                .filter_map(|(k, v)| v.as_str().map(|t| (k.clone(), t.to_string())))
                .collect()
        })
        .unwrap_or_default();
    let complet = || {
        let mut c = Mapping::new();
        c.insert(s("name"), s(nom));
        c.insert(s("protocolMapper"), s(type_));
        let mut conf = Mapping::new();
        for (k, v) in &cfg {
            conf.insert(s(k), s(v));
        }
        c.insert(s("config"), Y::Mapping(conf));
        let mut w = Mapping::new();
        w.insert(s("complet"), Y::Mapping(c));
        Y::Mapping(w)
    };
    let (forme, specifiques): (&str, &[(&str, &str)]) = match type_ {
        "oidc-group-membership-mapper" => ("groupes", &[("full.path", "chemin_complet")]),
        "oidc-usermodel-realm-role-mapper" => (
            "roles-realm",
            &[("usermodel.realmRoleMapping.rolePrefix", "prefixe")],
        ),
        "oidc-usermodel-client-role-mapper" => (
            "roles-client",
            &[
                ("usermodel.clientRoleMapping.clientId", "client_id"),
                ("usermodel.clientRoleMapping.rolePrefix", "prefixe"),
            ],
        ),
        "oidc-usermodel-attribute-mapper" => (
            "attribut",
            &[("user.attribute", "nom"), ("aggregate.attrs", "agreger")],
        ),
        "oidc-audience-mapper" => (
            "audience",
            &[
                ("included.client.audience", "client"),
                ("included.custom.audience", "personnalise"),
            ],
        ),
        _ => return (Some(complet()), false),
    };
    let generiques: &[(&str, &str)] = &[
        ("claim.name", "claim"),
        ("id.token.claim", "id_token"),
        ("access.token.claim", "access_token"),
        ("userinfo.token.claim", "userinfo"),
        ("introspection.token.claim", "introspection"),
        ("lightweight.claim", "lightweight"),
        ("multivalued", "multivalue"),
        ("jsonType.label", "type_json"),
        ("add.to.id.token", "id_token"),
        ("add.to.access.token", "access_token"),
    ];
    let mut corps = Mapping::new();
    corps.insert(s("name"), s(nom));
    for (k, v) in &cfg {
        let Some((_, court)) = generiques
            .iter()
            .chain(specifiques.iter())
            .find(|(long, _)| long == k)
        else {
            return (Some(complet()), false);
        };
        let val = match v.as_str() {
            "true" => Y::Bool(true),
            "false" => Y::Bool(false),
            t => s(t),
        };
        if corps.insert(s(court), val).is_some() {
            return (Some(complet()), false);
        }
    }
    let mut w = Mapping::new();
    w.insert(s(forme), Y::Mapping(corps));
    (Some(Y::Mapping(w)), true)
}

/// Vérificateur minimal de la règle `indent-sequences` du `.yamllint` du dépôt (`consistent`, premier client indenté) : une liste doit être
/// indentée sous sa clé. Ne remplace pas yamllint (non installé ici) : il ne vérifie QUE cette règle et l'indentation de 2 espaces.
pub fn violations_yamllint(texte: &str) -> Vec<String> {
    let lignes: Vec<&str> = texte.lines().collect();
    let indent = |l: &str| l.len() - l.trim_start().len();
    let mut v = vec![];
    for (i, l) in lignes.iter().enumerate() {
        if !l.trim().is_empty() && !l.trim_start().starts_with('#') && indent(l) % 2 != 0 {
            v.push(format!("{}: indentation impaire", i + 1));
        }
        if let Some(n) = lignes.get(i + 1) {
            let cle = l.trim_end().ends_with(':') && !l.trim_start().starts_with("- ");
            if cle && n.trim_start().starts_with("- ") && indent(n) == indent(l) {
                v.push(format!("{}: liste non indentée sous sa clé", i + 2));
            }
        }
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keycloak::{RoleDecl, StackFile};
    use serde_json::json;

    fn detail(c: J, roles: Vec<RoleClient>) -> DetailClient {
        DetailClient {
            client: c,
            roles,
            roles_compte_service: None,
            non_lus: vec![],
        }
    }
    fn valide(r: &Reprise) -> crate::keycloak::ClientDecl {
        let f = StackFile::from_yaml(&format!("version: 1\nclients:\n{}", r.entree))
            .unwrap_or_else(|e| panic!("{e}\n{}", r.entree));
        f.clients[0].clone()
    }

    #[test]
    fn les_listes_sont_indentees_sous_leur_cle_comme_l_exige_yamllint() {
        let r = reprendre(
            "pelican",
            "headScale.silvain.eu",
            "pelican",
            &detail(
                json!({
                    "id": "u", "clientId": "pelican", "name": "Pelican", "enabled": true, "protocol": "openid-connect",
                    "publicClient": false, "standardFlowEnabled": true, "rootUrl": "https://pelican.example.test",
                    "redirectUris": ["https://pelican.example.test/a", "https://pelican.example.test/b"], "webOrigins": ["+"],
                    "attributes": {"access.token.lifespan": "600"},
                    "defaultClientScopes": ["profile", "email"], "optionalClientScopes": ["address", "phone"], "fullScopeAllowed": true
                }),
                vec![RoleClient {
                    nom: "uma_protection".into(),
                    ..Default::default()
                }],
            ),
        );
        assert!(
            violations_yamllint(&r.entree).is_empty(),
            "{:?}\n{}",
            violations_yamllint(&r.entree),
            r.entree
        );
        assert!(
            r.entree
                .contains("      defaultClientScopes:\n        - profile"),
            "{}",
            r.entree
        );
        valide(&r);
    }

    #[test]
    fn un_role_composite_non_lu_est_signale_et_les_attributs_sensibles_sont_ecartes() {
        let r = reprendre(
            "a",
            "R",
            "a",
            &detail(
                json!({"clientId": "a", "enabled": true, "protocol": "openid-connect", "publicClient": false, "rootUrl": "https://a.example.test"}),
                vec![
                    RoleClient {
                        nom: "casse".into(),
                        composite: true,
                        composites: None,
                        ..Default::default()
                    },
                    RoleClient {
                        nom: "doc".into(),
                        description: Some("Documente".into()),
                        attributs: [
                            ("famille".to_string(), vec!["x".to_string()]),
                            ("api.secret".to_string(), vec!["JAMAIS".to_string()]),
                        ]
                        .into(),
                        composites: Some(vec![]),
                        ..Default::default()
                    },
                ],
            ),
        );
        assert!(!r.entree.contains("JAMAIS"), "{}", r.entree);
        assert!(r.entree.contains("famille") && r.entree.contains("Documente"));
        assert!(r.rapport.iter().any(|l| l.section == "roles.casse"
            && l.origine == Origine::NonRepris
            && l.detail.contains("composition")));
        assert!(violations_yamllint(&r.entree).is_empty(), "{}", r.entree);
        valide(&r);
    }

    #[test]
    fn indenter_les_sequences_ne_touche_pas_ce_qui_l_est_deja_ni_les_listes_de_mappings() {
        let deja = "a:\n  - x\n  - y\nb: 1\n";
        assert_eq!(indenter_sequences(deja), deja);
        let brut =
            "- id: a\n  roles:\n  - r1\n  - r2\n  mappers:\n  - name: m\n    type: t\n  z: 1\n";
        assert_eq!(
            indenter_sequences(brut),
            "- id: a\n  roles:\n    - r1\n    - r2\n  mappers:\n    - name: m\n      type: t\n  z: 1\n"
        );
    }

    #[test]
    fn spa_publique_pkce() {
        let r = reprendre(
            "riftbound-tracker",
            "riftbound",
            "riftbound-tracker",
            &detail(
                json!({
                    "id": "u", "clientId": "riftbound-tracker", "name": "Riftbound Tracker", "enabled": true, "protocol": "openid-connect",
                    "publicClient": true, "standardFlowEnabled": true, "implicitFlowEnabled": false, "directAccessGrantsEnabled": false,
                    "rootUrl": "https://riftbound.silvain.eu", "baseUrl": "/", "redirectUris": ["https://riftbound.silvain.eu/*"], "webOrigins": ["https://riftbound.silvain.eu"],
                    "attributes": {"pkce.code.challenge.method": "S256", "post.logout.redirect.uris": "https://riftbound.silvain.eu/*", "access.token.lifespan": "600"},
                    "defaultClientScopes": ["profile", "email"], "optionalClientScopes": ["offline_access"], "fullScopeAllowed": false
                }),
                vec![],
            ),
        );
        let d = valide(&r);
        assert_eq!(d.profil, Some(crate::keycloak::Profil::SpaPublicPkce));
        assert!(d.observe());
        let u = d.urls.unwrap();
        assert_eq!(u.racine, "https://riftbound.silvain.eu");
        assert_eq!(u.redirection.as_deref(), Some("/*"));
        assert!(r.entree.contains("access.token.lifespan") && r.entree.contains("offline_access"));
        assert!(
            !r.entree.contains("pkce.code"),
            "S256 est imposé par le profil : {}",
            r.entree
        );
    }

    #[test]
    fn confidentiel_avec_mappers_roles_et_secret_jamais_repris() {
        let r = reprendre(
            "dozzle",
            "Silvain.Eu",
            "dozzle",
            &detail(
                json!({
                    "id": "u", "clientId": "dozzle", "name": "Dozzle", "protocol": "openid-connect", "publicClient": false,
                    "secret": "SUPER-SECRET-XYZ", "registrationAccessToken": "RAT-123",
                    "rootUrl": "https://dozzle.silvain.eu", "redirectUris": ["https://dozzle.silvain.eu/api/auth/callback", "https://alt.silvain.eu/cb"], "webOrigins": ["+"],
                    "standardFlowEnabled": true, "directAccessGrantsEnabled": true,
                    "attributes": {"pkce.code.challenge.method": "S256", "client.secret.creation.time": "1", "jwt.credential.private.key": "KEY", "frontchannel.logout.url": "https://dozzle.silvain.eu/fl"},
                    "protocolMappers": [
                      {"name": "groupes", "protocol": "openid-connect", "protocolMapper": "oidc-group-membership-mapper", "config": {"claim.name": "groups", "full.path": "false", "id.token.claim": "true", "multivalued": "true"}},
                      {"name": "roles", "protocol": "openid-connect", "protocolMapper": "oidc-usermodel-client-role-mapper", "config": {"claim.name": "resource_access.${client_id}.roles", "multivalued": "true", "id.token.claim": "true"}},
                      {"name": "special", "protocol": "openid-connect", "protocolMapper": "oidc-usermodel-attribute-mapper", "config": {"user.attribute": "foo", "claim.name": "foo", "bizarre.option": "1"}}
                    ],
                    "authenticationFlowBindingOverrides": {"browser": "abc"}
                }),
                vec![
                    RoleClient {
                        nom: "viewer".into(),
                        ..Default::default()
                    },
                    RoleClient {
                        nom: "all".into(),
                        composite: true,
                        description: Some("Tout".into()),
                        composites: Some(vec![RoleAgrege::Meme("viewer".into())]),
                        ..Default::default()
                    },
                ],
            ),
        );
        let d = valide(&r);
        assert_eq!(d.profil, Some(crate::keycloak::Profil::WebConfidentiel));
        assert_eq!(d.mappers.len(), 3);
        assert!(matches!(d.mappers[0], crate::keycloak::Mapper::Groupes(_)));
        assert!(matches!(
            d.mappers[1],
            crate::keycloak::Mapper::RolesClient(_)
        ));
        assert!(
            matches!(d.mappers[2], crate::keycloak::Mapper::Complet(_)),
            "option inconnue : forme complète"
        );
        let roles = d.roles.unwrap();
        assert_eq!(roles.noms(), vec!["viewer", "all"]);
        // « all » porte une description et un rôle agrégé : forme détaillée ; « viewer » reste en forme simple
        assert!(matches!(&roles.client[0], RoleDecl::Simple(_)));
        match &roles.client[1] {
            RoleDecl::Detail(x) => {
                assert_eq!(x.description.as_deref(), Some("Tout"));
                assert_eq!(x.agrege, vec![RoleAgrege::Meme("viewer".into())]);
            }
            autre => panic!("{autre:?}"),
        }
        assert!(violations_yamllint(&r.entree).is_empty(), "{}", r.entree);
        assert_eq!(
            d.urls.unwrap().hotes_supplementaires,
            vec!["alt.silvain.eu"]
        );
        for interdit in [
            "SUPER-SECRET-XYZ",
            "RAT-123",
            "KEY",
            "client.secret",
            "private",
        ] {
            assert!(
                !r.entree.contains(interdit),
                "{interdit} repris : {}",
                r.entree
            );
        }
        let txt = serde_json::to_string(&r.rapport).unwrap();
        assert!(!txt.contains("SUPER-SECRET") && !txt.contains("RAT-123"));
        assert!(
            txt.contains("authenticationFlowBindingOverrides")
                && txt.contains("sensible")
                && txt.contains("agrège")
        );
        assert!(
            r.entree.contains("directAccessGrantsEnabled"),
            "écart au profil conservé"
        );
    }

    #[test]
    fn les_roles_du_compte_de_service_sont_repris_les_roles_de_realm_en_lecture_seule() {
        let mut d = detail(
            json!({"clientId": "backend", "publicClient": false, "serviceAccountsEnabled": true, "standardFlowEnabled": false, "protocol": "openid-connect"}),
            vec![],
        );
        d.roles_compte_service = Some(vec![
            RoleCompteService::Realm(super::super::stack_file::RoleCompteRealm {
                realm: "default-roles-silvain".into(),
            }),
            RoleCompteService::Client(super::super::stack_file::RoleCompteClient {
                client: "realm-management".into(),
                role: "view-clients".into(),
            }),
            RoleCompteService::Client(super::super::stack_file::RoleCompteClient {
                client: "realm-management".into(),
                role: "manage-users".into(),
            }),
        ]);
        let r = reprendre("backend", "Silvain.Eu", "backend", &d);
        let decl = valide(&r);
        assert_eq!(decl.roles_compte_service.len(), 3);
        assert!(decl.roles_compte_service[0].est_realm());
        assert!(violations_yamllint(&r.entree).is_empty(), "{}", r.entree);
        let txt = serde_json::to_string(&r.rapport).unwrap();
        assert!(
            txt.contains("lecture seule") && txt.contains("client intégré"),
            "{txt}"
        );
        // non lus : signalé, jamais ignoré en silence
        d.roles_compte_service = None;
        let r = reprendre("backend", "Silvain.Eu", "backend", &d);
        assert!(r
            .rapport
            .iter()
            .any(|l| l.section == "roles_compte_service" && l.origine == Origine::NonRepris));
    }

    #[test]
    fn service_et_bearer() {
        let s1 = reprendre(
            "backend",
            "Silvain.Eu",
            "backend",
            &detail(
                json!({"clientId": "backend", "publicClient": false, "serviceAccountsEnabled": true, "standardFlowEnabled": false, "protocol": "openid-connect"}),
                vec![],
            ),
        );
        assert_eq!(valide(&s1).profil, Some(crate::keycloak::Profil::Service));
        let b = reprendre(
            "api",
            "Silvain.Eu",
            "api",
            &detail(
                json!({"clientId": "api", "bearerOnly": true, "protocol": "openid-connect", "redirectUris": ["https://x/cb"]}),
                vec![],
            ),
        );
        let d = valide(&b);
        assert_eq!(d.profil, Some(crate::keycloak::Profil::Bearer));
        assert!(b.entree.contains("redirectUris"), "{}", b.entree);
    }

    #[test]
    fn saml_et_illisible_donnent_une_entree_sure() {
        let r = reprendre(
            "x",
            "r",
            "x",
            &detail(json!({"clientId": "x", "protocol": "saml"}), vec![]),
        );
        assert!(r.rapport.iter().any(|l| l.origine == Origine::NonRepris));
        valide(&r);
        let r = reprendre(
            "x",
            "r",
            "x",
            &DetailClient {
                client: json!("pas un objet"),
                ..Default::default()
            },
        );
        assert_eq!(r.entree, entree_minimale("x", "r", "x"));
    }
}
