//! Domaines d'exposition lus dans Coolify, associés aux labels Traefik des compose du dépôt, et leur classification d'accès.
//!
//! Remplace la lecture des `endpoint.md` : les domaines viennent de Coolify (équipe, type, UUID, service Compose), les middlewares de la
//! configuration **déclarée** des compose. Tout est pure fonction ; un échec de lecture n'est jamais présenté comme une absence de domaine
//! et une association incertaine donne un accès « inconnu », jamais « public ».

use crate::finding::{Finding, Severity};
use crate::stack::{Catalog, CoolifyKind};
use crate::traefik::exposition::{interpret, Interpretation, Reseau};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashSet};

/// Fichier DNS Headscale dont la section `domaines` est la source des domaines résolus dans le tailnet.
pub const FICHIER_HEADSCALE: &str = "commun/headscale/ips-tailnet.yaml";

// ---------------------------------------------------------------------------------------------------------------------------------
// Domaines Coolify
// ---------------------------------------------------------------------------------------------------------------------------------

/// Hôte DNS comparable : minuscules, sans point final.
pub fn normaliser_hote(h: &str) -> String {
    h.trim().trim_end_matches('.').to_ascii_lowercase()
}

/// Un domaine configuré dans Coolify, décomposé. Le port est celui **indiqué dans la configuration Coolify** (port interne du
/// conteneur) : un port d'accès public n'est jamais déduit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Exposition {
    /// `schéma://hôte[/chemin]`, sans port, hôte normalisé.
    pub url: String,
    pub schema: String,
    pub hote: String,
    /// Chemin (`/admin`) ou chaîne vide.
    pub chemin: String,
    pub port_interne: Option<String>,
}

/// `https://a.eu/admin:3000`, `https://a.eu:2283`, `https://a.eu:80/x` → exposition ; `Err` si l'adresse n'est pas exploitable.
pub fn lire_exposition(brut: &str) -> Result<Exposition, String> {
    let brut = brut.trim().trim_matches('`').trim();
    let (schema, reste) = brut
        .split_once("://")
        .ok_or_else(|| "domaine sans schéma (http:// ou https://)".to_string())?;
    let schema = schema.to_ascii_lowercase();
    if schema != "http" && schema != "https" {
        return Err(format!("schéma « {schema} » non pris en charge"));
    }
    let (hote_port, chemin) = match reste.find('/') {
        Some(i) => (&reste[..i], &reste[i..]),
        None => (reste, ""),
    };
    let (hote, mut port) = match hote_port.rsplit_once(':') {
        Some((h, p)) if !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()) => {
            (h, Some(p.to_string()))
        }
        Some(_) => return Err("port invalide dans le domaine".into()),
        None => (hote_port, None),
    };
    let mut chemin = chemin.to_string();
    // Forme Coolify `hôte/chemin:port`.
    if let Some((c, p)) = chemin.rsplit_once(':') {
        if !p.is_empty() && p.chars().all(|ch| ch.is_ascii_digit()) {
            if port.is_none() {
                port = Some(p.to_string());
            }
            chemin = c.to_string();
        }
    }
    let hote = normaliser_hote(hote);
    if hote.is_empty() || hote.contains(['<', '>', ' ', '$']) {
        return Err("hôte du domaine vide ou non résolu".into());
    }
    let chemin = chemin.trim_end_matches('/').to_string();
    Ok(Exposition {
        url: format!("{schema}://{hote}{chemin}"),
        schema,
        hote,
        chemin,
        port_interne: port,
    })
}

/// Résultat de la lecture des domaines d'une ressource. Seul `Complete` autorise « aucun domaine configuré » quand la liste est vide.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "etat", content = "cause", rename_all = "snake_case")]
pub enum Lecture {
    Complete,
    NonVerifiable(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DomaineCoolify {
    /// Service Compose portant le domaine, seulement s'il est identifié avec certitude par Coolify.
    pub service: Option<String>,
    pub exposition: Exposition,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RessourceDomaines {
    pub team: String,
    pub uuid: String,
    pub name: String,
    pub kind: CoolifyKind,
    pub lecture: Lecture,
    pub domaines: Vec<DomaineCoolify>,
}

/// Lecture Coolify des domaines, par équipe : une équipe illisible n'efface pas les autres.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InventaireDomaines {
    pub ressources: Vec<RessourceDomaines>,
    /// Équipe → cause (réseau, HTTP 403, non configurée…).
    pub equipes_indisponibles: BTreeMap<String, String>,
    /// Instant (RFC 3339) de la lecture Coolify.
    pub lu_a: String,
}

// ---------------------------------------------------------------------------------------------------------------------------------
// Labels des compose
// ---------------------------------------------------------------------------------------------------------------------------------

/// Valeur d'un label après interpolation `${VAR:-défaut}` : `None` si une variable sans défaut reste à résoudre.
type Valeur = Option<String>;

fn interpoler(v: &str) -> Valeur {
    let mut out = String::new();
    let mut it = v.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c != '$' {
            out.push(c);
            continue;
        }
        match v[i + 1..].chars().next() {
            Some('$') => {
                out.push('$');
                it.next();
            }
            Some('{') => {
                let fin = v[i..].find('}')? + i;
                let corps = &v[i + 2..fin];
                let defaut = corps
                    .split_once(":-")
                    .or_else(|| corps.split_once('-'))
                    .map(|(_, d)| d);
                out.push_str(defaut?);
                while it.peek().is_some_and(|(j, _)| *j <= fin) {
                    it.next();
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Routeur {
    pub nom: String,
    /// Règle `Host(...)`/`PathPrefix(...)` (vide si absente) ; `None` si elle contient une variable non résolue.
    pub regle: Option<String>,
    /// Middlewares du routeur (vide si le label est absent) ; `None` si le label existe mais n'est pas résolvable.
    pub middlewares: Option<Vec<String>>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ServiceRoutage {
    pub routeurs: Vec<Routeur>,
    /// Label `coolify.traefik.middlewares` : `Some(None)` s'il est présent mais non résolvable.
    pub middlewares_coolify: Option<Option<Vec<String>>>,
}

/// Configuration de routage **déclarée** par le compose d'une stack (pas l'état déployé).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RoutageCompose {
    /// Dossier de la stack, relatif à `src/`.
    pub stack: String,
    /// Chemin du fichier lu, relatif au dépôt (`src/…/compose.yaml`).
    pub fichier: String,
    /// `Some(cause)` si le compose est illisible : aucun service n'est alors connu.
    pub erreur: Option<String>,
    pub services: BTreeMap<String, ServiceRoutage>,
    /// Middlewares de type `forwardAuth` déclarés par labels (noms en minuscules, sans fournisseur).
    pub forward_auth: BTreeSet<String>,
}

fn labels_de(def: &serde_yaml::Value) -> Vec<(String, String)> {
    let mut out = vec![];
    match def.get("labels") {
        Some(serde_yaml::Value::Sequence(l)) => {
            for e in l {
                if let Some((k, v)) = e.as_str().and_then(|s| s.split_once('=')) {
                    out.push((k.trim().to_string(), v.trim().to_string()));
                }
            }
        }
        Some(serde_yaml::Value::Mapping(m)) => {
            for (k, v) in m {
                let Some(k) = k.as_str() else { continue };
                let v = match v {
                    serde_yaml::Value::String(s) => s.clone(),
                    serde_yaml::Value::Bool(b) => b.to_string(),
                    serde_yaml::Value::Number(n) => n.to_string(),
                    _ => continue,
                };
                out.push((k.to_string(), v));
            }
        }
        _ => {}
    }
    out
}

fn liste(v: &str) -> Option<Vec<String>> {
    let v = interpoler(v)?;
    Some(
        v.split(',')
            .map(str::trim)
            .filter(|m| !m.is_empty())
            .map(String::from)
            .collect(),
    )
}

/// Lit les labels de routage d'un compose. Ne lit que `labels` (jamais l'environnement ni les secrets).
pub fn lire_routage_compose(stack: &str, fichier: &str, texte: &str) -> RoutageCompose {
    let mut r = RoutageCompose {
        stack: stack.into(),
        fichier: fichier.into(),
        ..Default::default()
    };
    let y: serde_yaml::Value = match serde_yaml::from_str(texte) {
        Ok(y) => y,
        Err(_) => {
            r.erreur = Some("compose illisible (YAML invalide)".into());
            return r;
        }
    };
    let Some(services) = y.get("services").and_then(serde_yaml::Value::as_mapping) else {
        r.erreur = Some("compose sans section services".into());
        return r;
    };
    for (nom, def) in services {
        let Some(nom) = nom.as_str() else { continue };
        let mut s = ServiceRoutage::default();
        let mut routeurs: BTreeMap<String, Routeur> = BTreeMap::new();
        for (k, v) in labels_de(def) {
            if k == "coolify.traefik.middlewares" {
                s.middlewares_coolify = Some(liste(&v));
            } else if let Some(rest) = k.strip_prefix("traefik.http.routers.") {
                let Some((rn, champ)) = rest.split_once('.') else {
                    continue;
                };
                let e = routeurs.entry(rn.to_string()).or_insert_with(|| Routeur {
                    nom: rn.to_string(),
                    regle: Some(String::new()),
                    middlewares: Some(vec![]),
                });
                match champ {
                    "rule" => e.regle = interpoler(&v),
                    "middlewares" => e.middlewares = liste(&v),
                    _ => {}
                }
            } else if let Some(rest) = k.strip_prefix("traefik.http.middlewares.") {
                if let Some((mn, champ)) = rest.split_once('.') {
                    if champ.to_ascii_lowercase().starts_with("forwardauth") {
                        r.forward_auth.insert(mn.to_ascii_lowercase());
                    }
                }
            }
        }
        s.routeurs = routeurs.into_values().collect();
        r.services.insert(nom.to_string(), s);
    }
    r
}

/// Hôtes (et chemins) d'une règle Traefik : `Host(`a`, `b`) && PathPrefix(`/x`)`.
fn hotes_regle(regle: &str) -> (Vec<String>, Vec<String>) {
    let (mut hotes, mut chemins) = (vec![], vec![]);
    let mut reste = regle;
    while let Some(i) = reste.find('(') {
        let fonction = reste[..i]
            .rsplit(|c: char| !c.is_ascii_alphanumeric())
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        let Some(j) = reste[i..].find(')') else { break };
        let args = &reste[i + 1..i + j];
        let valeurs = args
            .split(',')
            .map(|a| a.trim().trim_matches(['`', '"', '\'']).to_string())
            .filter(|a| !a.is_empty());
        match fonction.as_str() {
            "host" => hotes.extend(valeurs.map(|h| normaliser_hote(&h))),
            "path" | "pathprefix" => chemins.extend(valeurs),
            _ => {}
        }
        reste = &reste[i + j + 1..];
    }
    (hotes, chemins)
}

// ---------------------------------------------------------------------------------------------------------------------------------
// Routes : exposition + accès
// ---------------------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "etat", rename_all = "snake_case")]
pub enum Acces {
    /// Middlewares applicables établis à partir du compose déclaré.
    Connu {
        routeur: Option<String>,
        middlewares: Vec<String>,
    },
    Inconnu {
        cause: String,
    },
}

impl Acces {
    pub fn middlewares(&self) -> &[String] {
        match self {
            Acces::Connu { middlewares, .. } => middlewares,
            Acces::Inconnu { .. } => &[],
        }
    }
    pub fn est_restreint_vpn(&self) -> bool {
        matches!(self, Acces::Connu { middlewares, .. }
            if interpret(middlewares, &HashSet::new(), false).reseau == Reseau::RestreintVpn)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub team: String,
    pub uuid: String,
    pub ressource: String,
    pub kind: CoolifyKind,
    /// Dossier de la stack rattachée (liaisons `.coolify.yaml`), `None` si la ressource n'est pas liée ou si la liaison est ambiguë.
    pub stack: Option<String>,
    pub service: Option<String>,
    pub exposition: Exposition,
    pub acces: Acces,
    /// Compose consulté pour l'accès (configuration déclarée).
    pub fichier: Option<String>,
}

impl Route {
    pub fn interpretation(
        &self,
        forward_auth: &HashSet<String>,
        oidc_flux: bool,
    ) -> Interpretation {
        interpret(self.acces.middlewares(), forward_auth, oidc_flux)
    }
}

/// État de lecture d'une ressource Coolify et de son rattachement, sans ses routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EtatRessource {
    pub team: String,
    pub uuid: String,
    pub nom: String,
    pub kind: CoolifyKind,
    pub stack: Option<String>,
    pub lecture: Lecture,
    pub nb_domaines: usize,
    /// Liaison absente, ambiguë ou invalide : la ressource n'est rattachée à aucune stack.
    pub non_liee: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VueDomaines {
    pub routes: Vec<Route>,
    pub ressources: Vec<EtatRessource>,
    pub equipes_indisponibles: BTreeMap<String, String>,
    pub lu_a: String,
    /// Révision du dépôt dont viennent les compose (configuration déclarée, non déployée).
    pub revision: Option<String>,
    /// Middlewares `forwardAuth` déclarés dans les labels des compose.
    pub forward_auth: BTreeSet<String>,
    /// Compose de stacks illisibles (stack → cause).
    pub composes_illisibles: BTreeMap<String, String>,
}

fn classer(
    expo: &DomaineCoolify,
    stack: Option<&str>,
    composes: &BTreeMap<String, RoutageCompose>,
    cause_stack: Option<&str>,
) -> (Acces, Option<String>) {
    let inconnu = |c: String| (Acces::Inconnu { cause: c }, None);
    let Some(stack) = stack else {
        return inconnu(
            cause_stack
                .unwrap_or("ressource non liée à une stack du dépôt")
                .to_string(),
        );
    };
    let Some(service) = &expo.service else {
        return inconnu("service Compose du domaine non identifié par Coolify".into());
    };
    let Some(compose) = composes.get(stack) else {
        return inconnu(format!("compose de la stack {stack} absent du dépôt"));
    };
    let fichier = Some(compose.fichier.clone());
    let inc = |c: String| (Acces::Inconnu { cause: c }, fichier.clone());
    if let Some(e) = &compose.erreur {
        return inc(format!("{} : {e}", compose.fichier));
    }
    let Some(svc) = compose.services.get(service) else {
        return inc(format!(
            "service « {service} » absent de {}",
            compose.fichier
        ));
    };
    // Routeurs explicites du service dont la règle vise cet hôte (et ce chemin si la règle en porte un).
    let mut candidats = vec![];
    for r in &svc.routeurs {
        let Some(regle) = &r.regle else {
            return inc(format!(
                "règle du routeur « {} » non résolvable (variable sans valeur par défaut)",
                r.nom
            ));
        };
        let (hotes, chemins) = hotes_regle(regle);
        if !hotes.contains(&expo.exposition.hote) {
            continue;
        }
        if !chemins.is_empty() {
            let chemin = expo.exposition.chemin.as_str();
            let vise = chemins.iter().any(|c| {
                let c = c.trim_end_matches('/');
                !chemin.is_empty() && (c == chemin || chemin.starts_with(&format!("{c}/")))
            });
            // Règle limitée à un chemin qui n'est pas celui du domaine : route distincte, non retenue.
            if !vise {
                continue;
            }
        }
        candidats.push(r);
    }
    if !candidats.is_empty() {
        let mut ensembles: Vec<(&str, Vec<String>)> = vec![];
        for r in &candidats {
            match &r.middlewares {
                Some(m) => ensembles.push((r.nom.as_str(), m.clone())),
                None => {
                    return inc(format!(
                        "middlewares du routeur « {} » non résolvables",
                        r.nom
                    ))
                }
            }
        }
        let premier = &ensembles[0].1;
        if ensembles.iter().any(|(_, m)| m != premier) {
            let noms: Vec<_> = ensembles.iter().map(|(n, _)| *n).collect();
            return inc(format!(
                "plusieurs routeurs ({}) visent ce domaine avec des middlewares différents",
                noms.join(", ")
            ));
        }
        return (
            Acces::Connu {
                routeur: Some(ensembles[0].0.to_string()),
                middlewares: premier.clone(),
            },
            fichier,
        );
    }
    // Routeur généré par Coolify pour le domaine : middlewares du label `coolify.traefik.middlewares`, sinon aucun.
    match &svc.middlewares_coolify {
        Some(Some(m)) => (
            Acces::Connu {
                routeur: None,
                middlewares: m.clone(),
            },
            fichier,
        ),
        Some(None) => inc(
            "label coolify.traefik.middlewares non résolvable (variable sans valeur par défaut)"
                .into(),
        ),
        None => (
            Acces::Connu {
                routeur: None,
                middlewares: vec![],
            },
            fichier,
        ),
    }
}

/// Construit les routes de toutes les ressources lues, rattachées aux stacks par les liaisons `.coolify.yaml` (équipe, UUID).
pub fn construire_vue(
    catalog: &Catalog,
    inv: &InventaireDomaines,
    composes: &[RoutageCompose],
) -> VueDomaines {
    let par_stack: BTreeMap<String, RoutageCompose> = composes
        .iter()
        .map(|c| (c.stack.clone(), c.clone()))
        .collect();
    // (équipe, uuid) → dossiers qui la déclarent : plus d'un dossier = liaison ambiguë, aucune correspondance supposée.
    let mut liens: BTreeMap<(&str, &str), BTreeSet<&str>> = BTreeMap::new();
    for n in catalog.nodes.values() {
        if let Some(l) = &n.link {
            liens
                .entry((l.coolify.as_str(), l.uuid.as_str()))
                .or_default()
                .insert(n.path.as_str());
        }
    }
    let mut v = VueDomaines {
        equipes_indisponibles: inv.equipes_indisponibles.clone(),
        lu_a: inv.lu_a.clone(),
        revision: catalog.revision.clone(),
        forward_auth: composes
            .iter()
            .flat_map(|c| c.forward_auth.iter().cloned())
            .collect(),
        composes_illisibles: composes
            .iter()
            .filter_map(|c| c.erreur.clone().map(|e| (c.stack.clone(), e)))
            .collect(),
        ..Default::default()
    };
    for r in &inv.ressources {
        let (stack, non_liee) = match liens.get(&(r.team.as_str(), r.uuid.as_str())) {
            None => (
                None,
                Some("aucune liaison .coolify.yaml pour cette ressource".to_string()),
            ),
            Some(s) if s.len() == 1 => (s.iter().next().map(|p| p.to_string()), None),
            Some(s) => (
                None,
                Some(format!(
                    "liaison ambiguë : la ressource est déclarée par {}",
                    s.iter().copied().collect::<Vec<_>>().join(", ")
                )),
            ),
        };
        v.ressources.push(EtatRessource {
            team: r.team.clone(),
            uuid: r.uuid.clone(),
            nom: r.name.clone(),
            kind: r.kind,
            stack: stack.clone(),
            lecture: r.lecture.clone(),
            nb_domaines: r.domaines.len(),
            non_liee: non_liee.clone(),
        });
        let mut vus: BTreeSet<(Option<String>, String, String, Option<String>)> = BTreeSet::new();
        for d in &r.domaines {
            // Doublon réel : même service, même URL, même port dans la même ressource.
            let cle = (
                d.service.clone(),
                d.exposition.url.clone(),
                d.exposition.schema.clone(),
                d.exposition.port_interne.clone(),
            );
            if !vus.insert(cle) {
                continue;
            }
            let (acces, fichier) = classer(d, stack.as_deref(), &par_stack, non_liee.as_deref());
            v.routes.push(Route {
                team: r.team.clone(),
                uuid: r.uuid.clone(),
                ressource: r.name.clone(),
                kind: r.kind,
                stack: stack.clone(),
                service: d.service.clone(),
                exposition: d.exposition.clone(),
                acces,
                fichier,
            });
        }
    }
    v
}

// ---------------------------------------------------------------------------------------------------------------------------------
// Headscale et contrôle de cohérence
// ---------------------------------------------------------------------------------------------------------------------------------

/// Contenu de la section `domaines` du fichier DNS Headscale.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Headscale {
    /// Liste valide (éventuellement vide), hôtes normalisés.
    Domaines(HashSet<String>),
    NonVerifiable(String),
}

pub fn lire_headscale(texte: Option<&str>) -> Headscale {
    let Some(texte) = texte else {
        return Headscale::NonVerifiable(format!("{FICHIER_HEADSCALE} absent ou illisible"));
    };
    let Ok(y) = serde_yaml::from_str::<serde_yaml::Value>(texte) else {
        return Headscale::NonVerifiable(format!("{FICHIER_HEADSCALE} : YAML invalide"));
    };
    let Some(m) = y.get("domaines").and_then(serde_yaml::Value::as_mapping) else {
        return Headscale::NonVerifiable(format!(
            "{FICHIER_HEADSCALE} : section « domaines » absente ou invalide"
        ));
    };
    let mut out = HashSet::new();
    for (serveur, l) in m {
        let Some(l) = l.as_sequence() else {
            return Headscale::NonVerifiable(format!(
                "{FICHIER_HEADSCALE} : domaines.{} n'est pas une liste",
                serveur.as_str().unwrap_or("?")
            ));
        };
        for d in l {
            let Some(d) = d.as_str() else {
                return Headscale::NonVerifiable(format!(
                    "{FICHIER_HEADSCALE} : une entrée de domaines.{} n'est pas une chaîne",
                    serveur.as_str().unwrap_or("?")
                ));
            };
            out.insert(normaliser_hote(d));
        }
    }
    Headscale::Domaines(out)
}

/// Constats `vpn-dns-headscale-manquant` (erreur) et `vpn-dns-non-verifiable` (avertissement). Ne corrige rien.
pub fn verifier_vpn_dns(vue: &VueDomaines, hs: &Headscale) -> Vec<Finding> {
    let mut out = vec![];
    let sujet = |r: &Route| {
        r.stack
            .clone()
            .unwrap_or_else(|| format!("{}/{}", r.team, r.ressource))
    };
    for (team, cause) in &vue.equipes_indisponibles {
        out.push(Finding::new(
            "vpn-dns-non-verifiable",
            Severity::Warning,
            team,
            format!("équipe Coolify « {team} » non lue ({cause}) : accès VPN et DNS Headscale non vérifiés pour ses domaines"),
        ));
    }
    for e in &vue.ressources {
        if let Lecture::NonVerifiable(c) = &e.lecture {
            out.push(Finding::new(
                "vpn-dns-non-verifiable",
                Severity::Warning,
                e.stack
                    .clone()
                    .unwrap_or_else(|| format!("{}/{}", e.team, e.nom)),
                format!(
                    "domaines de la ressource « {} » non vérifiables : {c}",
                    e.nom
                ),
            ));
        }
    }
    let mut vus = BTreeSet::new();
    let mut fichier_signale = false;
    for r in &vue.routes {
        match &r.acces {
            Acces::Inconnu { cause } => {
                if vus.insert((sujet(r), r.service.clone(), r.exposition.hote.clone(), "i")) {
                    out.push(Finding::new(
                        "vpn-dns-non-verifiable",
                        Severity::Warning,
                        sujet(r),
                        format!(
                            "accès de {} (ressource « {} »{}) non vérifiable : {cause}",
                            r.exposition.url,
                            r.ressource,
                            r.service
                                .as_ref()
                                .map(|s| format!(", service {s}"))
                                .unwrap_or_default()
                        ),
                    ));
                }
            }
            Acces::Connu { routeur, .. } if r.acces.est_restreint_vpn() => match hs {
                Headscale::NonVerifiable(c) => {
                    if !fichier_signale {
                        fichier_signale = true;
                        out.push(Finding::new(
                            "vpn-dns-non-verifiable",
                            Severity::Warning,
                            FICHIER_HEADSCALE,
                            format!("DNS Headscale non vérifiable : {c}"),
                        ));
                    }
                }
                Headscale::Domaines(set) => {
                    if !set.contains(&r.exposition.hote)
                        && vus.insert((sujet(r), r.service.clone(), r.exposition.hote.clone(), "m"))
                    {
                        let mut ctx = format!("ressource « {} »", r.ressource);
                        if let Some(s) = &r.service {
                            ctx.push_str(&format!(", service {s}"));
                        }
                        if let Some(rt) = routeur {
                            ctx.push_str(&format!(", routeur {rt}"));
                        }
                        out.push(Finding::new(
                            "vpn-dns-headscale-manquant",
                            Severity::Error,
                            sujet(r),
                            format!(
                                "{} est restreint au VPN (private-app) mais « {} » ne figure pas dans la section domaines de {FICHIER_HEADSCALE} ({ctx}) : à ajouter dans ce fichier, puis `make dns`",
                                r.exposition.url, r.exposition.hote
                            ),
                        ));
                    }
                }
            },
            _ => {}
        }
    }
    out
}

// ---------------------------------------------------------------------------------------------------------------------------------
// URL de service (sauvegardes)
// ---------------------------------------------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UrlService {
    Trouvee(String),
    Ambigue(Vec<String>),
    Introuvable,
    NonVerifiable(String),
}

/// Source des URL de service (sauvegardes) : implémentée par la vue des domaines Coolify.
pub trait SourceUrls {
    fn url_du_service(&self, stack: &str, service: &str) -> UrlService;
}

impl SourceUrls for VueDomaines {
    fn url_du_service(&self, stack: &str, service: &str) -> UrlService {
        VueDomaines::url_du_service(self, stack, service)
    }
}

impl VueDomaines {
    /// Origine `schéma://hôte` du service `service` de la stack `stack`, d'après les domaines Coolify rattachés sans ambiguïté.
    pub fn url_du_service(&self, stack: &str, service: &str) -> UrlService {
        if let Some(c) = self.composes_illisibles.get(stack) {
            return UrlService::NonVerifiable(format!("compose de {stack} illisible : {c}"));
        }
        let ressources: Vec<&EtatRessource> = self
            .ressources
            .iter()
            .filter(|e| e.stack.as_deref() == Some(stack))
            .collect();
        if let Some(e) = ressources
            .iter()
            .find(|e| matches!(e.lecture, Lecture::NonVerifiable(_)))
        {
            if let Lecture::NonVerifiable(c) = &e.lecture {
                return UrlService::NonVerifiable(c.clone());
            }
        }
        let mut urls: BTreeSet<String> = self
            .routes
            .iter()
            .filter(|r| r.stack.as_deref() == Some(stack) && r.service.as_deref() == Some(service))
            .map(|r| format!("{}://{}", r.exposition.schema, r.exposition.hote))
            .collect();
        if urls.is_empty() {
            // Une équipe indisponible peut cacher la ressource : pas de « introuvable » certain.
            if !self.equipes_indisponibles.is_empty() && ressources.is_empty() {
                return UrlService::NonVerifiable(format!(
                    "équipe(s) Coolify illisible(s) : {}",
                    self.equipes_indisponibles
                        .keys()
                        .cloned()
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            return UrlService::Introuvable;
        }
        if urls.len() == 1 {
            return UrlService::Trouvee(urls.pop_first().unwrap_or_default());
        }
        UrlService::Ambigue(urls.into_iter().collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::stack::{CoolifyLinkEntry, Node};

    fn expo(url: &str) -> Exposition {
        lire_exposition(url).unwrap()
    }

    #[test]
    fn parses_domains_with_internal_ports_and_normalizes_the_host() {
        let e = expo("https://Immich.Silvain.EU.:2283");
        assert_eq!(
            (e.hote.as_str(), e.port_interne.as_deref()),
            ("immich.silvain.eu", Some("2283"))
        );
        let e = expo("https://a.eu/admin:3000");
        assert_eq!(
            (e.chemin.as_str(), e.port_interne.as_deref(), e.url.as_str()),
            ("/admin", Some("3000"), "https://a.eu/admin")
        );
        let e = expo("https://a.eu:80/x/");
        assert_eq!(
            (e.chemin.as_str(), e.port_interne.as_deref()),
            ("/x", Some("80"))
        );
        assert!(lire_exposition("a.eu").is_err());
        assert!(lire_exposition("https://<domaine>").is_err());
    }

    fn compose(stack: &str, yaml: &str) -> RoutageCompose {
        lire_routage_compose(stack, &format!("src/{stack}/compose.yaml"), yaml)
    }

    fn vue_avec(domaines: Vec<(Option<&str>, &str)>, yaml: &str) -> VueDomaines {
        let mut cat = Catalog::default();
        cat.nodes.insert(
            "data2/app".into(),
            Node {
                path: "data2/app".into(),
                server: "data2".into(),
                has_compose: true,
                own_services: Default::default(),
                all_services: Default::default(),
                link: Some(CoolifyLinkEntry {
                    coolify: "data2".into(),
                    server: "data2".into(),
                    uuid: "u1".into(),
                    kind: "service".into(),
                    name: "app".into(),
                }),
            },
        );
        let inv = InventaireDomaines {
            ressources: vec![RessourceDomaines {
                team: "data2".into(),
                uuid: "u1".into(),
                name: "app".into(),
                kind: CoolifyKind::Service,
                lecture: Lecture::Complete,
                domaines: domaines
                    .into_iter()
                    .map(|(s, u)| DomaineCoolify {
                        service: s.map(String::from),
                        exposition: expo(u),
                    })
                    .collect(),
            }],
            ..Default::default()
        };
        construire_vue(&cat, &inv, &[compose("data2/app", yaml)])
    }

    #[test]
    fn private_app_with_provider_suffix_is_vpn_and_checked_against_headscale() {
        let v = vue_avec(
            vec![(Some("ui"), "https://ui.silvain.eu:8080")],
            "services:\n  ui:\n    labels:\n      - coolify.traefik.middlewares=private-app@file\n",
        );
        assert!(v.routes[0].acces.est_restreint_vpn());
        let ok = Headscale::Domaines(["ui.silvain.eu".to_string()].into());
        assert!(verifier_vpn_dns(&v, &ok).is_empty());
        let ko = Headscale::Domaines(["autre.ui.silvain.eu".to_string()].into());
        let f = verifier_vpn_dns(&v, &ko);
        assert_eq!(f.len(), 1);
        assert_eq!(
            (f[0].code.as_str(), f[0].severity),
            ("vpn-dns-headscale-manquant", Severity::Error)
        );
        assert!(f[0].message.contains("ui.silvain.eu") && f[0].message.contains(FICHIER_HEADSCALE));
        assert_eq!(f[0].subject, "data2/app");
        // liste valide mais vide ≠ liste illisible
        let vide = Headscale::Domaines(HashSet::new());
        assert_eq!(
            verifier_vpn_dns(&v, &vide)[0].code,
            "vpn-dns-headscale-manquant"
        );
        let illisible = lire_headscale(Some("domaines: 3"));
        let f = verifier_vpn_dns(&v, &illisible);
        assert_eq!(f.len(), 1);
        assert_eq!(f[0].code, "vpn-dns-non-verifiable");
        assert_eq!(
            lire_headscale(Some("domaines: {}\n")),
            Headscale::Domaines(HashSet::new())
        );
        assert!(matches!(lire_headscale(None), Headscale::NonVerifiable(_)));
    }

    #[test]
    fn host_comparison_ignores_case_trailing_dot_path_and_port() {
        let v = vue_avec(
            vec![(Some("ui"), "https://UI.Silvain.eu/app:8080")],
            "services:\n  ui:\n    labels:\n      coolify.traefik.middlewares: private-app\n",
        );
        let hs = lire_headscale(Some("domaines:\n  data2:\n    - Ui.Silvain.eu.\n"));
        assert!(verifier_vpn_dns(&v, &hs).is_empty());
        let autre = lire_headscale(Some("domaines:\n  data2:\n    - x.ui.silvain.eu\n"));
        assert_eq!(verifier_vpn_dns(&v, &autre).len(), 1);
    }

    #[test]
    fn two_routers_of_one_service_are_classified_separately() {
        let v = vue_avec(
            vec![
                (Some("web"), "https://pub.silvain.eu"),
                (Some("web"), "https://priv.silvain.eu"),
            ],
            "services:\n  web:\n    labels:\n      - traefik.http.routers.pub.rule=Host(`pub.silvain.eu`)\n      - traefik.http.routers.priv.rule=Host(`priv.silvain.eu`)\n      - traefik.http.routers.priv.middlewares=private-app@file\n",
        );
        let get = |h: &str| v.routes.iter().find(|r| r.exposition.hote == h).unwrap();
        assert!(!get("pub.silvain.eu").acces.est_restreint_vpn());
        assert!(matches!(get("pub.silvain.eu").acces, Acces::Connu { .. }));
        assert!(get("priv.silvain.eu").acces.est_restreint_vpn());
        let f = verifier_vpn_dns(&v, &Headscale::Domaines(HashSet::new()));
        assert_eq!(f.len(), 1);
        assert!(f[0].message.contains("priv.silvain.eu") && f[0].message.contains("routeur priv"));
    }

    #[test]
    fn vpn_and_forward_auth_coexist_on_one_route() {
        let v = vue_avec(
            vec![(Some("ui"), "https://ui.silvain.eu")],
            "services:\n  ui:\n    labels:\n      - coolify.traefik.middlewares=private-app@file,ui-forward-auth\n      - traefik.http.middlewares.ui-forward-auth.forwardauth.address=http://x:4181\n",
        );
        let r = &v.routes[0];
        assert!(r.acces.est_restreint_vpn());
        let i = r.interpretation(&v.forward_auth.iter().cloned().collect(), false);
        assert_eq!(i.reseau, Reseau::RestreintVpn);
        assert_eq!(i.auth, crate::traefik::exposition::Auth::OidcForwardAuth);
        assert_eq!(
            verifier_vpn_dns(&v, &Headscale::Domaines(HashSet::new())).len(),
            1
        );
    }

    #[test]
    fn uncertain_associations_are_unknown_never_public_nor_a_dns_error() {
        // service non identifié par Coolify
        let v = vue_avec(
            vec![(None, "https://a.silvain.eu")],
            "services:\n  ui: {}\n",
        );
        assert!(matches!(v.routes[0].acces, Acces::Inconnu { .. }));
        // variable sans défaut dans le label
        let v = vue_avec(
            vec![(Some("ui"), "https://a.silvain.eu")],
            "services:\n  ui:\n    labels:\n      - coolify.traefik.middlewares=${MW}\n",
        );
        assert!(matches!(v.routes[0].acces, Acces::Inconnu { .. }));
        // défaut résolu
        let v = vue_avec(
            vec![(Some("ui"), "https://a.silvain.eu")],
            "services:\n  ui:\n    labels:\n      - coolify.traefik.middlewares=${MW:-private-app@file}\n",
        );
        assert!(v.routes[0].acces.est_restreint_vpn());
        // service absent du compose, compose illisible
        let v = vue_avec(
            vec![(Some("zz"), "https://a.silvain.eu")],
            "services:\n  ui: {}\n",
        );
        assert!(matches!(v.routes[0].acces, Acces::Inconnu { .. }));
        let v = vue_avec(vec![(Some("ui"), "https://a.silvain.eu")], "services: [");
        assert!(matches!(v.routes[0].acces, Acces::Inconnu { .. }));
        let f = verifier_vpn_dns(&v, &Headscale::Domaines(HashSet::new()));
        assert!(f.iter().all(|x| x.code == "vpn-dns-non-verifiable"));
        // deux routeurs aux middlewares différents sur le même hôte
        let v = vue_avec(
            vec![(Some("ui"), "https://a.silvain.eu")],
            "services:\n  ui:\n    labels:\n      - traefik.http.routers.r1.rule=Host(`a.silvain.eu`)\n      - traefik.http.routers.r2.rule=Host(`a.silvain.eu`)\n      - traefik.http.routers.r2.middlewares=private-app@file\n",
        );
        assert!(matches!(v.routes[0].acces, Acces::Inconnu { .. }));
    }

    #[test]
    fn routes_without_known_middlewares_label_are_public_and_unlinked_resources_unknown() {
        let v = vue_avec(
            vec![(Some("ui"), "https://a.silvain.eu")],
            "services:\n  ui: {}\n",
        );
        assert!(
            matches!(&v.routes[0].acces, Acces::Connu { middlewares, .. } if middlewares.is_empty())
        );
        assert!(verifier_vpn_dns(&v, &lire_headscale(None)).is_empty());
        // ressource non liée
        let inv = InventaireDomaines {
            ressources: vec![RessourceDomaines {
                team: "data2".into(),
                uuid: "zzz".into(),
                name: "x".into(),
                kind: CoolifyKind::Application,
                lecture: Lecture::Complete,
                domaines: vec![DomaineCoolify {
                    service: None,
                    exposition: expo("https://x.eu"),
                }],
            }],
            ..Default::default()
        };
        let v = construire_vue(&Catalog::default(), &inv, &[]);
        assert!(v.ressources[0].non_liee.is_some());
        assert!(matches!(v.routes[0].acces, Acces::Inconnu { .. }));
    }

    #[test]
    fn complete_without_domain_differs_from_unverifiable_and_a_down_team_does_not_hide_others() {
        let inv = InventaireDomaines {
            ressources: vec![
                RessourceDomaines {
                    team: "a".into(),
                    uuid: "1".into(),
                    name: "vide".into(),
                    kind: CoolifyKind::Database,
                    lecture: Lecture::Complete,
                    domaines: vec![],
                },
                RessourceDomaines {
                    team: "a".into(),
                    uuid: "2".into(),
                    name: "partiel".into(),
                    kind: CoolifyKind::Service,
                    lecture: Lecture::NonVerifiable("HTTP 500".into()),
                    domaines: vec![],
                },
            ],
            equipes_indisponibles: [("b".to_string(), "réseau".to_string())].into(),
            ..Default::default()
        };
        let v = construire_vue(&Catalog::default(), &inv, &[]);
        let f = verifier_vpn_dns(&v, &Headscale::Domaines(HashSet::new()));
        assert_eq!(f.len(), 2);
        assert!(
            f.iter().any(|x| x.subject == "b") && f.iter().any(|x| x.message.contains("partiel"))
        );
        assert!(!f.iter().any(|x| x.message.contains("vide")));
    }

    #[test]
    fn service_url_is_exact_or_explicitly_ambiguous() {
        let v = vue_avec(
            vec![
                (Some("ui"), "https://a.silvain.eu/x"),
                (Some("ui"), "https://a.silvain.eu/y"),
                (Some("api"), "https://b.silvain.eu"),
                (Some("api"), "https://c.silvain.eu"),
            ],
            "services:\n  ui: {}\n  api: {}\n",
        );
        assert_eq!(
            v.url_du_service("data2/app", "ui"),
            UrlService::Trouvee("https://a.silvain.eu".into())
        );
        assert!(
            matches!(v.url_du_service("data2/app", "api"), UrlService::Ambigue(l) if l.len() == 2)
        );
        assert_eq!(v.url_du_service("data2/app", "zz"), UrlService::Introuvable);
    }

    #[test]
    fn host_rule_with_path_does_not_match_a_pathless_domain() {
        let v = vue_avec(
            vec![(Some("ui"), "https://a.silvain.eu/api")],
            "services:\n  ui:\n    labels:\n      - traefik.http.routers.api.rule=Host(`a.silvain.eu`) && PathPrefix(`/api`)\n      - traefik.http.routers.api.middlewares=private-app@file\n",
        );
        assert!(v.routes[0].acces.est_restreint_vpn());
        assert!(matches!(&v.routes[0].acces, Acces::Connu { routeur: Some(r), .. } if r == "api"));
    }
}
