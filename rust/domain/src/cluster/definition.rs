//! Définition déclarative d'un cluster (`config/clusters/<nom>.yaml`, version 1) : schéma strict, validation pure.
//! Aucune commande libre : uniquement des types de contrôle prédéfinis (spec `docs/rust/CLUSTERS-REDEMARRAGE.md` §6 et §7).

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::net::Ipv4Addr;

/// Plancher du deployer : une définition ne peut pas relever le seuil quotidien au-delà de cette valeur.
pub const OPERATIONS_PAR_JOUR_MAX: u32 = 3;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Service,
    Donnees,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Impact {
    Ecriture,
    Service,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ressource {
    /// `serveur/stack[/sous-stack]`, résolue en uuid par les `.coolify.yaml` ; jamais d'uuid dans la définition.
    pub stack: String,
    pub role: Role,
    /// Groupe optionnel (clé de `groupes_optionnels`) : la ressource n'est touchée que si l'opérateur inclut ce groupe. Absent : toujours touchée.
    #[serde(default)]
    pub groupe: Option<String>,
    #[serde(default)]
    pub impact: Option<Impact>,
}

/// Groupe de ressources optionnelles (une base de données, un cache…) : exclu par défaut, inclus explicitement depuis l'interface du deployer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GroupeOptionnel {
    pub titre: String,
    #[serde(default)]
    pub description: Option<String>,
}

/// Liste blanche des workflows GitHub qui peuvent lancer le redémarrage de ce cluster (l'Action `actions/cluster`). Absente : aucun accès GitHub.
/// Chaque revendication du jeton OIDC doit correspondre : dépôt, ref, environnement GitHub et workflow exact (`.github/workflows/x.yml@refs/heads/main`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AccesGithub {
    pub depots: Vec<String>,
    pub refs: Vec<String>,
    pub environnements: Vec<String>,
    pub workflows: Vec<String>,
}

impl AccesGithub {
    /// La raison du refus n'est destinée qu'au journal d'audit.
    pub fn autoriser(&self, cl: &crate::deploy::Claims) -> Result<(), String> {
        let a = |l: &[String], v: &str| l.iter().any(|x| x == v);
        if !a(&self.depots, &cl.repository) {
            return Err(format!("dépôt non autorisé : {}", cl.repository));
        }
        if !a(&self.refs, &cl.git_ref) {
            return Err(format!("ref non autorisée : {}", cl.git_ref));
        }
        if !a(&self.environnements, &cl.environment) {
            return Err(format!("environnement non autorisé : {}", cl.environment));
        }
        let prefixe = format!("{}/", cl.repository.to_lowercase());
        let Some(suffixe) = cl
            .job_workflow_ref
            .to_lowercase()
            .strip_prefix(&prefixe)
            .map(String::from)
        else {
            return Err(format!(
                "job_workflow_ref d'un autre dépôt : {}",
                cl.job_workflow_ref
            ));
        };
        if self.workflows.iter().any(|w| w.to_lowercase() == suffixe) {
            Ok(())
        } else {
            Err(format!("workflow non autorisé : {}", cl.job_workflow_ref))
        }
    }

    fn problemes(&self) -> Vec<String> {
        let mut p = vec![];
        for (nom, l) in [
            ("depots", &self.depots),
            ("refs", &self.refs),
            ("environnements", &self.environnements),
            ("workflows", &self.workflows),
        ] {
            if l.is_empty() {
                p.push(format!(
                    "github.{nom} : au moins une valeur (liste blanche exacte)"
                ));
            }
            for v in l {
                if v.is_empty()
                    || v.contains('*')
                    || v.chars().any(|c| c.is_whitespace() || c.is_control())
                {
                    p.push(format!(
                        "github.{nom} : valeur non admise ({v:?}), pas de joker"
                    ));
                }
            }
        }
        for r in &self.refs {
            if !r.starts_with("refs/") {
                p.push(format!("github.refs : « refs/… » attendu ({r})"));
            }
        }
        for w in &self.workflows {
            if !w.starts_with(".github/workflows/") || !w.contains("@refs/") {
                p.push(format!(
                    "github.workflows : « .github/workflows/x.yml@refs/heads/main » attendu ({w})"
                ));
            }
        }
        p
    }
}

/// Contrôle typé (liste fermée, §7) ; GET seulement.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Controle {
    CoolifySante {
        #[serde(default)]
        ressource: Option<String>,
        #[serde(default = "attendu_defaut")]
        attendu: String,
    },
    Http {
        url: String,
        #[serde(default = "statut_defaut")]
        statut: u16,
        /// Chemin pointé → valeur attendue (texte), facultatif.
        #[serde(default)]
        json: Option<JsonAttendu>,
    },
    Metrique {
        url: String,
        nom: String,
        /// Un nombre (égalité), ou `taille_groupe` (au moins le nombre de membres).
        valeur: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct JsonAttendu {
    pub chemin: String,
    pub valeur: String,
}

fn attendu_defaut() -> String {
    "running:healthy".into()
}
fn statut_defaut() -> u16 {
    200
}

impl Controle {
    pub fn url(&self) -> Option<&str> {
        match self {
            Self::Http { url, .. } | Self::Metrique { url, .. } => Some(url),
            Self::CoolifySante { .. } => None,
        }
    }
    /// Libellé court et sans secret, affiché dans les cartes.
    pub fn libelle(&self) -> String {
        match self {
            Self::CoolifySante { attendu, .. } => format!("Coolify : {attendu}"),
            Self::Http { url, statut, .. } => format!("HTTP {statut} {url}"),
            Self::Metrique { nom, valeur, .. } => format!("métrique {nom} = {valeur}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Membre {
    pub titre: String,
    /// Hôte du membre (tailnet), substitué à `{hote}` dans les contrôles de `groupe`.
    #[serde(default)]
    pub hote: Option<String>,
    pub ressources: Vec<Ressource>,
    #[serde(default)]
    pub controles: Vec<Controle>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Droits {
    #[serde(default)]
    pub lancer: Vec<String>,
    #[serde(default)]
    pub lire: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Groupe {
    pub controle: Controle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delais {
    #[serde(default = "d_coolify")]
    pub coolify: u64,
    #[serde(default = "d_sante")]
    pub sante: u64,
    #[serde(default = "d_convergence")]
    pub convergence: u64,
    #[serde(default = "d_stabilisation")]
    pub stabilisation: u64,
    #[serde(default = "d_total")]
    pub total: u64,
}
fn d_coolify() -> u64 {
    600
}
fn d_sante() -> u64 {
    600
}
fn d_convergence() -> u64 {
    300
}
fn d_stabilisation() -> u64 {
    30
}
fn d_total() -> u64 {
    3600
}
impl Default for Delais {
    fn default() -> Self {
        Self {
            coolify: d_coolify(),
            sante: d_sante(),
            convergence: d_convergence(),
            stabilisation: d_stabilisation(),
            total: d_total(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Seuils {
    #[serde(default = "seuil_defaut")]
    pub operations_par_jour: u32,
}
fn seuil_defaut() -> u32 {
    OPERATIONS_PAR_JOUR_MAX
}
impl Default for Seuils {
    fn default() -> Self {
        Self {
            operations_par_jour: seuil_defaut(),
        }
    }
}

/// Surveillance après un redémarrage ou un redéploiement réussi : relecture seule de l'état, à intervalle fixe, pendant une durée
/// bornée. `duree_min: 0` la désactive. Jamais d'écriture ni de redémarrage automatique.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Surveillance {
    #[serde(default = "surv_intervalle")]
    pub intervalle_min: u64,
    #[serde(default = "surv_duree")]
    pub duree_min: u64,
}
fn surv_intervalle() -> u64 {
    15
}
fn surv_duree() -> u64 {
    120
}
impl Default for Surveillance {
    fn default() -> Self {
        Self {
            intervalle_min: surv_intervalle(),
            duree_min: surv_duree(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Compatibilite {
    #[serde(rename = "type")]
    pub kind: String,
    /// Chemin de lecture de la version en marche (contrôle `http` + chemin JSON).
    pub source: String,
    pub regle: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Cluster {
    pub version: u32,
    pub cluster: String,
    pub titre: String,
    #[serde(default = "strategie_defaut")]
    pub strategie: String,
    #[serde(default = "un")]
    pub max_indisponibles: usize,
    #[serde(default = "droits_vides")]
    pub droits: Droits,
    #[serde(default)]
    pub dependance_du_deployer: bool,
    #[serde(default)]
    pub exclusions: Vec<String>,
    pub membres: BTreeMap<String, Membre>,
    /// Groupes optionnels nommés : leurs ressources (champ `groupe` des ressources) sont exclues par défaut.
    #[serde(default)]
    pub groupes_optionnels: BTreeMap<String, GroupeOptionnel>,
    /// Ordre unique des membres : une seule action (redémarrer), donc un seul ordre.
    pub ordre: Vec<String>,
    #[serde(default)]
    pub groupe: Option<Groupe>,
    #[serde(default)]
    pub delais: Delais,
    #[serde(default)]
    pub seuils: Seuils,
    #[serde(default)]
    pub surveillance: Surveillance,
    #[serde(default)]
    pub compatibilite: Option<Compatibilite>,
    /// Workflows GitHub autorisés à lancer le redémarrage (Action) ; absent : interface seulement.
    #[serde(default)]
    pub github: Option<AccesGithub>,
}
fn strategie_defaut() -> String {
    "glissante".into()
}
fn un() -> usize {
    1
}
fn droits_vides() -> Droits {
    Droits {
        lancer: vec![],
        lire: vec![],
    }
}

/// Nom de cluster (= nom du fichier) admissible.
pub fn nom_valide(n: &str) -> bool {
    !n.is_empty()
        && n.len() <= 40
        && n.chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

fn identifiant_valide(n: &str) -> bool {
    nom_valide(n)
}

/// Stack du catalogue : `serveur/stack[/sous-stack]`, segments en minuscules.
fn stack_valide(s: &str) -> bool {
    let p: Vec<&str> = s.split('/').collect();
    (2..=3).contains(&p.len()) && p.iter().all(|x| nom_valide(x))
}

/// L'hôte est dans le tailnet (`100.64.0.0/10`) ou dans la liste déclarée côté Coolify.
pub fn hote_sonde_admis(hote: &str, autorises: &[String]) -> bool {
    if autorises.iter().any(|h| h.eq_ignore_ascii_case(hote)) {
        return true;
    }
    hote.parse::<Ipv4Addr>()
        .map(|ip| {
            let o = ip.octets();
            o[0] == 100 && (o[1] & 0xC0) == 0x40
        })
        .unwrap_or(false)
}

/// URL de sonde acceptable : schéma http(s), hôte borné, sans identifiants. `{hote}` est remplacé avant l'appel (voir `avec_hote`).
pub fn url_sonde_valide(url: &str, autorises: &[String]) -> Result<(), String> {
    let u = url::Url::parse(&url.replace("{hote}", "127.0.0.1"))
        .map_err(|_| format!("url illisible : {url}"))?;
    if !matches!(u.scheme(), "http" | "https") {
        return Err(format!("url : schéma http(s) attendu ({url})"));
    }
    if !u.username().is_empty() || u.password().is_some() {
        return Err("url : aucun identifiant dans l'adresse".into());
    }
    let Some(h) = u.host_str() else {
        return Err("url sans hôte".into());
    };
    // `{hote}` : l'hôte réel est celui du membre, contrôlé à part.
    if url.contains("{hote}") {
        return Ok(());
    }
    if !hote_sonde_admis(h, autorises) {
        return Err(format!(
            "url : hôte {h} hors du tailnet (100.64.0.0/10) et de DEPLOYER_CLUSTER_SONDES_HOTES"
        ));
    }
    Ok(())
}

/// Contrôle d'un membre avec `{hote}` substitué.
pub fn avec_hote(c: &Controle, hote: Option<&str>) -> Controle {
    let sub = |u: &str| match hote {
        Some(h) => u.replace("{hote}", h),
        None => u.to_string(),
    };
    match c {
        Controle::Http { url, statut, json } => Controle::Http {
            url: sub(url),
            statut: *statut,
            json: json.clone(),
        },
        Controle::Metrique { url, nom, valeur } => Controle::Metrique {
            url: sub(url),
            nom: nom.clone(),
            valeur: valeur.clone(),
        },
        autre => autre.clone(),
    }
}

impl Cluster {
    /// Lit et valide une définition. `fichier` est le nom du fichier sans extension (= nom du cluster). Une phrase par problème.
    pub fn depuis_yaml(
        fichier: &str,
        texte: &str,
        hotes_autorises: &[String],
    ) -> Result<Self, Vec<String>> {
        let c: Cluster =
            serde_yaml::from_str(texte).map_err(|e| vec![format!("définition illisible : {e}")])?;
        let p = c.problemes(fichier, hotes_autorises);
        if p.is_empty() {
            Ok(c)
        } else {
            Err(p)
        }
    }

    pub fn problemes(&self, fichier: &str, hotes: &[String]) -> Vec<String> {
        let mut p = vec![];
        if self.version != 1 {
            p.push(format!("version : 1 attendue, {} trouvée", self.version));
        }
        if !nom_valide(&self.cluster) {
            p.push(format!("cluster : nom non admis ({})", self.cluster));
        }
        if self.cluster != fichier {
            p.push(format!(
                "cluster : le nom ({}) doit être celui du fichier ({fichier})",
                self.cluster
            ));
        }
        if self.titre.trim().is_empty() || self.titre.chars().any(|c| c.is_control()) {
            p.push("titre : libellé requis, sans caractère de contrôle".into());
        }
        if self.strategie != "glissante" {
            p.push(format!(
                "strategie : « glissante » seule admise en version 1 ({})",
                self.strategie
            ));
        }
        if let Some(g) = &self.github {
            p.extend(g.problemes());
        }
        let n = self.membres.len();
        if n < 2 {
            p.push(
                "membres : au moins deux membres (un cluster à un membre n'a rien à faire glisser)"
                    .into(),
            );
        }
        if self.max_indisponibles < 1 || self.max_indisponibles >= n.max(1) {
            p.push(format!(
                "max_indisponibles : entre 1 et {} (nombre de membres moins un)",
                n.saturating_sub(1)
            ));
        }
        if self.seuils.operations_par_jour == 0
            || self.seuils.operations_par_jour > OPERATIONS_PAR_JOUR_MAX
        {
            p.push(format!(
                "seuils.operations_par_jour : entre 1 et {OPERATIONS_PAR_JOUR_MAX} (une définition abaisse le seuil, jamais ne le relève)"
            ));
        }
        for (nom, v) in [
            ("coolify", self.delais.coolify),
            ("sante", self.delais.sante),
            ("convergence", self.delais.convergence),
            ("total", self.delais.total),
        ] {
            if v == 0 || v > 24 * 3600 {
                p.push(format!("delais.{nom} : entre 1 s et 86400 s"));
            }
        }
        if self.surveillance.intervalle_min == 0 || self.surveillance.intervalle_min > 1440 {
            p.push("surveillance.intervalle_min : entre 1 et 1440 minutes".into());
        }
        if self.surveillance.duree_min > 1440 {
            p.push(
                "surveillance.duree_min : 1440 minutes au plus (0 = pas de surveillance)".into(),
            );
        }
        if self.surveillance.duree_min > 0
            && self.surveillance.duree_min < self.surveillance.intervalle_min
        {
            p.push("surveillance.duree_min : au moins un intervalle (ou 0 pour désactiver)".into());
        }
        if self.delais.stabilisation > 3600 {
            p.push("delais.stabilisation : 3600 s au plus".into());
        }
        if self.droits.lancer.is_empty() {
            p.push(
                "droits.lancer : au moins un groupe (le lancement n'est jamais ouvert à tous)"
                    .into(),
            );
        }
        for g in self.droits.lancer.iter().chain(&self.droits.lire) {
            if g.trim().is_empty() || g.chars().any(|c| c.is_control() || c.is_whitespace()) {
                p.push(format!("droits : nom de groupe non admis ({g:?})"));
            }
        }
        for e in &self.exclusions {
            if !identifiant_valide(e) {
                p.push(format!("exclusions : famille non admise ({e})"));
            }
        }
        for (g, d) in &self.groupes_optionnels {
            if !identifiant_valide(g) {
                p.push(format!("groupes_optionnels.{g} : identifiant non admis"));
            }
            if d.titre.trim().is_empty()
                || d.titre.chars().count() > 80
                || d.titre.chars().any(|c| c.is_control())
            {
                p.push(format!(
                    "groupes_optionnels.{g}.titre : libellé requis (80 caractères au plus, sans caractère de contrôle)"
                ));
            }
            if d.description
                .as_deref()
                .is_some_and(|t| t.chars().count() > 300 || t.chars().any(|c| c.is_control()))
            {
                p.push(format!(
                    "groupes_optionnels.{g}.description : 300 caractères au plus, sans caractère de contrôle"
                ));
            }
            if !self
                .membres
                .values()
                .flat_map(|m| &m.ressources)
                .any(|r| r.groupe.as_deref() == Some(g.as_str()))
            {
                p.push(format!(
                    "groupes_optionnels.{g} : aucune ressource n'y appartient (groupe vide)"
                ));
            }
        }
        let mut stacks = BTreeSet::new();
        for (id, m) in &self.membres {
            if !identifiant_valide(id) {
                p.push(format!("membres.{id} : identifiant non admis"));
            }
            if m.titre.trim().is_empty() {
                p.push(format!("membres.{id}.titre : requis"));
            }
            if m.ressources.is_empty() {
                p.push(format!("membres.{id} : au moins une ressource"));
            } else if m.ressources.iter().all(|r| r.groupe.is_some()) {
                p.push(format!(
                    "membres.{id} : au moins une ressource hors groupe optionnel"
                ));
            }
            if let Some(h) = &m.hote {
                if !hote_sonde_admis(h, hotes) {
                    p.push(format!("membres.{id}.hote : {h} hors du tailnet et de DEPLOYER_CLUSTER_SONDES_HOTES"));
                }
            }
            for r in &m.ressources {
                if !stack_valide(&r.stack) {
                    p.push(format!(
                        "membres.{id} : stack {:?} non admise (serveur/stack[/sous-stack], aucun uuid)",
                        r.stack
                    ));
                } else if !stacks.insert(r.stack.clone()) {
                    p.push(format!(
                        "membres.{id} : la stack {} est déjà portée par un autre membre ou une autre ligne",
                        r.stack
                    ));
                }
                match &r.groupe {
                    None if r.impact.is_some() => p.push(format!(
                        "membres.{id} : {} déclare un impact sans groupe optionnel (une ressource à impact ne se touche jamais par défaut)",
                        r.stack
                    )),
                    Some(g) if !self.groupes_optionnels.contains_key(g) => p.push(format!(
                        "membres.{id} : {} : groupe optionnel inconnu ({g}) ; à déclarer dans `groupes_optionnels`",
                        r.stack
                    )),
                    _ => {}
                }
            }
            for c in &m.controles {
                self.controle_ok(c, &format!("membres.{id}.controles"), hotes, &mut p);
                if let Controle::CoolifySante {
                    ressource: Some(r), ..
                } = c
                {
                    if !m.ressources.iter().any(|x| &x.stack == r) {
                        p.push(format!(
                            "membres.{id}.controles : ressource {r} n'est pas une ressource du membre"
                        ));
                    }
                }
            }
        }
        {
            let ordre = &self.ordre;
            let vus: BTreeSet<&String> = ordre.iter().collect();
            if vus.len() != ordre.len() {
                p.push("ordre : un membre apparaît deux fois".into());
            }
            for m in ordre {
                if !self.membres.contains_key(m) {
                    p.push(format!("ordre : membre inconnu ({m})"));
                }
            }
            for m in self.membres.keys() {
                if !vus.contains(m) {
                    p.push(format!(
                        "ordre : le membre {m} manque (l'ordre est complet)"
                    ));
                }
            }
        }
        if let Some(g) = &self.groupe {
            self.controle_ok(&g.controle, "groupe.controle", hotes, &mut p);
            if matches!(g.controle, Controle::CoolifySante { .. }) {
                p.push("groupe.controle : un contrôle de convergence interroge le cluster (http ou metrique)".into());
            }
            if let Some(u) = g.controle.url() {
                if u.contains("{hote}") {
                    for (id, m) in &self.membres {
                        if m.hote.is_none() {
                            p.push(format!(
                                "membres.{id}.hote : requis, le contrôle de groupe utilise {{hote}}"
                            ));
                        }
                    }
                }
            }
        }
        if let Some(c) = &self.compatibilite {
            if c.kind != "version" {
                p.push("compatibilite.type : « version » seule admise".into());
            }
            if c.regle != "meme_mineure" {
                p.push("compatibilite.regle : « meme_mineure » seule admise".into());
            }
            if !c.source.starts_with('/') {
                p.push(
                    "compatibilite.source : chemin absolu attendu (ex. /admin/serverinfo)".into(),
                );
            }
        }
        p
    }

    fn controle_ok(&self, c: &Controle, ou: &str, hotes: &[String], p: &mut Vec<String>) {
        if let Some(u) = c.url() {
            if let Err(e) = url_sonde_valide(u, hotes) {
                p.push(format!("{ou} : {e}"));
            }
        }
        match c {
            Controle::Http { statut, json, .. } => {
                if !(100..600).contains(statut) {
                    p.push(format!("{ou} : statut HTTP hors bornes ({statut})"));
                }
                if let Some(j) = json {
                    if j.chemin.is_empty() || j.chemin.len() > 100 {
                        p.push(format!("{ou} : chemin JSON non admis"));
                    }
                }
            }
            Controle::Metrique { nom, valeur, .. } => {
                if nom.is_empty()
                    || !nom
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | ':'))
                {
                    p.push(format!("{ou} : nom de métrique non admis ({nom})"));
                }
                if valeur != "taille_groupe" && valeur.parse::<f64>().is_err() {
                    p.push(format!(
                        "{ou} : valeur attendue = un nombre ou taille_groupe ({valeur})"
                    ));
                }
            }
            Controle::CoolifySante { attendu, .. } => {
                if attendu.is_empty() || attendu.len() > 40 {
                    p.push(format!("{ou} : état Coolify attendu non admis"));
                }
            }
        }
    }

    /// Une ressource d'un groupe optionnel porte-t-elle un impact (écriture ou service coupé) ?
    pub fn groupes_a_impact(&self, groupes: &[String]) -> bool {
        self.membres.values().flat_map(|m| &m.ressources).any(|r| {
            r.impact.is_some()
                && r.groupe
                    .as_deref()
                    .is_some_and(|g| groupes.iter().any(|x| x == g))
        })
    }

    pub fn ordre(&self) -> &[String] {
        &self.ordre
    }

    /// Le groupe qui peut lancer ce cluster **ne peut pas être plus large** que ce que le deployer reconnaît : voir
    /// [`Cluster::groupes_lancer_reconnus`].
    pub fn groupes_lancer_reconnus<'a>(&'a self, reconnus: &[String]) -> Vec<&'a String> {
        self.droits
            .lancer
            .iter()
            .filter(|g| {
                reconnus
                    .iter()
                    .any(|r| r.trim_start_matches('/') == g.trim_start_matches('/'))
            })
            .collect()
    }
}
