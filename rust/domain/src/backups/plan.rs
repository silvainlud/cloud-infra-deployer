//! Plan résolu des sauvegardes. Les noms Rust sont anglais ; le JSON garde les clés françaises du plan Go
//! (sérialisation identique, y compris les clés `Horaires`… de la rétention).

use super::{is_tailnet_host, lazy_re, validate_cron};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

pub const MAX_JOBS: usize = 200;
pub const MAX_NAMESPACES: usize = 50;
/// Version du plan envoyé à la gateway (2 : `fichiers`, `volumes`, `nom`).
pub const PLAN_VERSION: u32 = 2;
/// Marque des objets Zerobyte créés par le deployer : seuls ceux-là peuvent être supprimés par lui.
pub const MANAGED_PREFIX: &str = "cloud-infra/";
/// Premier port de redirection attribué sur une passerelle.
pub const GATEWAY_PORT_MIN: u16 = 5440;

lazy_re!(re_host, r"^[A-Za-z0-9]([A-Za-z0-9._-]{0,251}[A-Za-z0-9])?$");
lazy_re!(re_base, r"^[A-Za-z0-9_.$-]{0,128}$");
lazy_re!(re_text, r"^[^\x00-\x1f]{0,255}$");
lazy_re!(re_sha, r"^[0-9a-f]{64}$");
lazy_re!(re_key, r"^[a-z0-9]([a-z0-9-]{0,62}[a-z0-9])?$");
lazy_re!(re_slug, r"^[a-z0-9_-]{1,100}$");
lazy_re!(
    re_uuid,
    r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
);
lazy_re!(re_channel_type, r"^[a-z0-9_]{1,30}$");
lazy_re!(re_coolify_var, r"^[A-Z_][A-Z0-9_]{0,99}$");
lazy_re!(re_link_uuid, r"^[A-Za-z0-9-]{8,64}$");
lazy_re!(re_link_server, r"^[a-z0-9-]{1,32}$");
lazy_re!(re_timezone, r"^(UTC|[A-Za-z]+(/[A-Za-z_+-]+){1,2})$");
lazy_re!(re_machine, r"^[A-Za-z0-9][A-Za-z0-9 ._-]{0,63}$");
lazy_re!(re_root_id, r"^[a-zA-Z0-9][a-zA-Z0-9._-]{0,63}$");

fn is_false(b: &bool) -> bool {
    !*b
}
fn is_zero(n: &u16) -> bool {
    *n == 0
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Retention {
    #[serde(rename = "Horaires", alias = "horaires", default)]
    pub hourly: i32,
    #[serde(rename = "Quotidiennes", alias = "quotidiennes", default)]
    pub daily: i32,
    #[serde(rename = "Hebdomadaires", alias = "hebdomadaires", default)]
    pub weekly: i32,
    #[serde(rename = "Mensuelles", alias = "mensuelles", default)]
    pub monthly: i32,
    #[serde(rename = "Annuelles", alias = "annuelles", default)]
    pub yearly: i32,
}

impl Retention {
    pub fn is_empty(&self) -> bool {
        self.hourly <= 0
            && self.daily <= 0
            && self.weekly <= 0
            && self.monthly <= 0
            && self.yearly <= 0
    }
    pub fn has_negative(&self) -> bool {
        self.hourly < 0 || self.daily < 0 || self.weekly < 0 || self.monthly < 0 || self.yearly < 0
    }
}

/// Intégration Healthchecks (canal d'alerte), appariée par identifiant ou par nom exact et type.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlertChannel {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub id: String,
    #[serde(rename = "nom", default)]
    pub name: String,
    #[serde(rename = "type", default)]
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct NamespacePlan {
    #[serde(rename = "cle")]
    pub key: String,
    #[serde(rename = "nom")]
    pub name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub description: String,
    /// Workspace Databasus (défaut : le nom).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub workspace: String,
    #[serde(
        rename = "projet_healthchecks_id",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub healthchecks_project_id: String,
    /// Documentation seulement.
    #[serde(
        rename = "projet_healthchecks",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub healthchecks_project: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoragePlan {
    #[serde(rename = "cle")]
    pub key: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub endpoint: String,
    pub region: String,
    /// Bucket de Databasus.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bucket: String,
    /// Bucket de Zerobyte (jamais le même).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bucket_files: String,
    pub prefix: String,
    pub path_style: bool,
    /// Compression du dépôt restic de Zerobyte (off, auto, max).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub compression: String,
}

/// Ressource Coolify d'une stack, telle que transmise à la gateway (uuid issu de `.coolify.yaml`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ResourceLink {
    pub stack: String,
    #[serde(rename = "serveur")]
    pub server: String,
    #[serde(rename = "type")]
    pub kind: String,
    pub uuid: String,
}

/// Noms de variables candidats (jamais de valeur) pour lire le compte administrateur dans la ressource Coolify de la source.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CredentialsPlan {
    #[serde(rename = "utilisateur", default)]
    pub user: Vec<String>,
    #[serde(rename = "mot_de_passe", default)]
    pub password: Vec<String>,
    /// Utilisateur écrit en clair dans le dépôt (non secret), utilisé si aucune variable candidate n'existe.
    #[serde(
        rename = "utilisateur_declare",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub declared_user: String,
    #[serde(rename = "ressources", default)]
    pub resources: Vec<ResourceLink>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobPlan {
    #[serde(rename = "cle")]
    pub key: String,
    /// Libellé : nom du job Databasus et du check Healthchecks.
    #[serde(rename = "nom", default)]
    pub name: String,
    pub namespace: String,
    #[serde(rename = "stockage")]
    pub storage: String,
    pub slug: String,
    /// `postgres` ou `mongodb`.
    #[serde(rename = "type")]
    pub kind: String,
    pub source: String,
    /// `reseau`, `passerelle` ou `direct`.
    #[serde(rename = "chemin")]
    pub path: String,
    #[serde(
        rename = "passerelle",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub gateway: String,
    #[serde(rename = "hote", default)]
    pub host: String,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub port: u16,
    #[serde(rename = "base", default)]
    pub database: String,
    /// MongoDB : authSource (défaut admin).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub auth_database: String,
    #[serde(
        rename = "connexion_directe",
        default,
        skip_serializing_if = "is_false"
    )]
    pub direct_connection: bool,
    /// Cron lu par Databasus.
    pub cron: String,
    /// Cron tel qu'écrit, dans le fuseau (lu par Healthchecks).
    #[serde(rename = "cron_local", default)]
    pub local_cron: String,
    #[serde(rename = "fuseau")]
    pub timezone: String,
    #[serde(rename = "grace_secondes", default)]
    pub grace_secs: u32,
    #[serde(rename = "identifiants", default)]
    pub credentials: CredentialsPlan,
    /// La clé « canaux » est présente (job ou namespace). Absente : les canaux d'un check existant ne sont pas touchés ; présente et
    /// vide : ils sont retirés.
    #[serde(rename = "canaux_definis", default)]
    pub channels_defined: bool,
    #[serde(rename = "canaux", default)]
    pub channels: Vec<AlertChannel>,
    #[serde(rename = "retention", default)]
    pub retention: Retention,
    /// `creer`, `utiliser_existant` ou `aucun` (ancien nom de `utiliser_existant`).
    #[serde(rename = "compte_lecture_seule", default)]
    pub readonly_account: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Redirection {
    pub port: u16,
    /// `alias:port` dans le réseau de la passerelle.
    #[serde(rename = "cible")]
    pub target: String,
    #[serde(rename = "job")]
    pub job: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GatewayPlan {
    #[serde(rename = "cle")]
    pub key: String,
    #[serde(rename = "serveur")]
    pub server: String,
    #[serde(rename = "hote")]
    pub host: String,
    /// Chemin relatif au dépôt.
    #[serde(
        rename = "fichier_serve",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub serve_file: String,
    #[serde(rename = "redirections", default)]
    pub redirections: Vec<Redirection>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileSource {
    /// `<serveur>/<stack>#<service>:<chemin dans le conteneur>`.
    #[serde(rename = "source")]
    pub declared: String,
    #[serde(rename = "chemin_hote")]
    pub host_path: String,
    /// Chemin vu par Zerobyte (ou par l'agent).
    #[serde(rename = "chemin_zerobyte")]
    pub seen_path: String,
    /// `includePath` : relatif à la racine du volume.
    #[serde(rename = "relatif")]
    pub relative: String,
}

/// Un volume Zerobyte, un par machine et racine de disque.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct VolumePlan {
    /// `cloud-infra/<machine|local>/<racine>`.
    #[serde(rename = "nom")]
    pub name: String,
    /// Vide = agent local de data2.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub machine: String,
    #[serde(rename = "racine")]
    pub root: String,
    #[serde(rename = "racine_id")]
    pub root_id: String,
}

/// Un job `files` résolu.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FilesPlan {
    #[serde(rename = "cle")]
    pub key: String,
    #[serde(rename = "nom", default)]
    pub name: String,
    /// Nom du planning Zerobyte : le nom du job (sans namespace).
    #[serde(rename = "planning", default)]
    pub schedule: String,
    pub namespace: String,
    #[serde(rename = "stockage")]
    pub storage: String,
    pub slug: String,
    #[serde(rename = "volume")]
    pub volume: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub machine: String,
    #[serde(default)]
    pub sources: Vec<FileSource>,
    #[serde(default)]
    pub include_paths: Vec<String>,
    #[serde(rename = "exclure", default, skip_serializing_if = "Vec::is_empty")]
    pub exclude: Vec<String>,
    /// Lu par Zerobyte dans le fuseau de son conteneur : jamais converti en UTC.
    pub cron: String,
    #[serde(rename = "fuseau")]
    pub timezone: String,
    #[serde(rename = "grace_secondes", default)]
    pub grace_secs: u32,
    #[serde(rename = "canaux_definis", default)]
    pub channels_defined: bool,
    #[serde(rename = "canaux", default)]
    pub channels: Vec<AlertChannel>,
    #[serde(rename = "retention", default)]
    pub retention: Retention,
    #[serde(rename = "a_chaud", default, skip_serializing_if = "is_false")]
    pub hot: bool,
    /// `sqlite` ou `garage-meta` : préparation avant sauvegarde.
    #[serde(rename = "avant", default, skip_serializing_if = "String::is_empty")]
    pub before: String,
    /// Ping Healthchecks `/start` par une destination de notification Zerobyte.
    #[serde(rename = "ping_debut", default, skip_serializing_if = "is_false")]
    pub start_ping: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Plan {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub sha256: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub databasus_url: String,
    #[serde(
        rename = "healthchecks_url",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub healthchecks_url: String,
    #[serde(
        rename = "healthchecks_ping_url",
        default,
        skip_serializing_if = "String::is_empty"
    )]
    pub healthchecks_ping_url: String,
    /// Interface web de Healthchecks (liens du rapport) : jamais lue de la requête.
    #[serde(skip)]
    pub healthchecks_site_url: String,
    /// URL de l'API Zerobyte ; la gateway la remplace par sa propre configuration.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub zerobyte_url: String,
    #[serde(default)]
    pub namespaces: Vec<NamespacePlan>,
    #[serde(rename = "stockages", default)]
    pub storages: Vec<StoragePlan>,
    #[serde(rename = "passerelles", default, skip_serializing_if = "Vec::is_empty")]
    pub gateways: Vec<GatewayPlan>,
    /// Jobs `database` (Databasus).
    #[serde(default)]
    pub jobs: Vec<JobPlan>,
    /// Jobs `files` (Zerobyte), actifs seulement.
    #[serde(rename = "fichiers", default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<FilesPlan>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub volumes: Vec<VolumePlan>,
}

/// Plan refusé : liste des motifs, séparés par ` ; `.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanError(pub Vec<String>);

impl std::fmt::Display for PlanError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "plan invalide : {}", self.0.join(" ; "))
    }
}
impl std::error::Error for PlanError {}

/// Équivalent de `path.Clean` de Go (chemins séparés par `/`).
pub fn clean_path(p: &str) -> String {
    if p.is_empty() {
        return ".".into();
    }
    let rooted = p.starts_with('/');
    let mut out: Vec<&str> = vec![];
    for seg in p.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                if out.last().is_some_and(|l| *l != "..") {
                    out.pop();
                } else if !rooted {
                    out.push("..");
                }
            }
            s => out.push(s),
        }
    }
    let joined = out.join("/");
    match (rooted, joined.is_empty()) {
        (true, _) => format!("/{joined}"),
        (false, true) => ".".into(),
        (false, false) => joined,
    }
}

fn timezone_ok(z: &str) -> bool {
    re_timezone().is_match(z) && z.parse::<chrono_tz::Tz>().is_ok()
}

fn text_ok(s: &str) -> bool {
    re_text().is_match(s)
}

fn check_channels(errs: &mut Vec<String>, job: &str, channels: &[AlertChannel], defined: bool) {
    if channels.len() > 20 || (!channels.is_empty() && !defined) {
        errs.push(format!("{job} : canaux (0 à 20) attendus"));
    }
    for c in channels {
        let ok = if !c.id.is_empty() {
            re_uuid().is_match(&c.id) && re_channel_type().is_match(&c.kind)
        } else {
            !c.name.trim().is_empty()
                && !c.name.contains(',')
                && text_ok(&c.name)
                && re_channel_type().is_match(&c.kind)
        };
        if !ok {
            errs.push(format!("{job} : canal invalide"));
        }
    }
}

impl Plan {
    /// Vérifie la forme d'un plan reçu d'un appelant non fiable : bornes, jeux de caractères, valeurs énumérées. Les noms servent à
    /// fabriquer des noms de variables d'environnement (secrets) : ils sont très contraints. Les URL du plan ne sont pas contrôlées
    /// ici : la gateway les remplace par sa propre configuration.
    pub fn check(&self) -> Result<(), PlanError> {
        let mut e: Vec<String> = vec![];
        if self.version != PLAN_VERSION {
            e.push(format!("version de plan {} inconnue", self.version));
        }
        if !self.sha256.is_empty() && !re_sha().is_match(&self.sha256) {
            e.push("sha256 invalide".into());
        }
        if self.jobs.len() + self.files.len() == 0
            || self.jobs.len() > MAX_JOBS
            || self.files.len() > MAX_JOBS
            || self.namespaces.len() > MAX_NAMESPACES
            || self.volumes.len() > MAX_JOBS
        {
            e.push(format!(
                "nombre de jobs (1 à {MAX_JOBS} par type) ou de namespaces (≤ {MAX_NAMESPACES}) hors bornes"
            ));
            return Err(PlanError(e));
        }
        let mut ns: HashSet<&str> = HashSet::new();
        for n in &self.namespaces {
            if !re_key().is_match(&n.key)
                || n.name.trim().is_empty()
                || !text_ok(&n.name)
                || !text_ok(&n.description)
                || !text_ok(&n.workspace)
                || !text_ok(&n.healthchecks_project)
                || (!n.healthchecks_project_id.is_empty()
                    && !re_uuid().is_match(&n.healthchecks_project_id))
            {
                e.push(format!("namespace {:?} invalide", n.key));
            }
            ns.insert(&n.key);
        }
        for j in &self.jobs {
            let c = &j.credentials;
            if c.resources.is_empty() || c.resources.len() > 6 {
                e.push(format!(
                    "job {:?} : ressources Coolify (coolify.yaml) obligatoires",
                    j.key
                ));
            }
            for rl in &c.resources {
                if !re_link_server().is_match(&rl.server)
                    || !re_link_uuid().is_match(&rl.uuid)
                    || !matches!(rl.kind.as_str(), "application" | "service" | "database")
                {
                    e.push(format!("job {:?} : ressource Coolify invalide", j.key));
                }
            }
            if c.user.len() > 12 || c.password.len() > 12 || !text_ok(&c.declared_user) {
                e.push(format!("job {:?} : identifiants invalides", j.key));
            }
            for n in c.user.iter().chain(c.password.iter()) {
                if !re_coolify_var().is_match(n) {
                    e.push(format!(
                        "job {:?} : nom de variable d'identifiants invalide",
                        j.key
                    ));
                }
            }
            check_channels(
                &mut e,
                &format!("job {}", j.key),
                &j.channels,
                j.channels_defined,
            );
        }
        let mut st: HashSet<&str> = HashSet::new();
        let mut buckets: HashMap<&str, &StoragePlan> = HashMap::new();
        for s in &self.storages {
            if !matches!(s.compression.as_str(), "" | "off" | "auto" | "max") {
                e.push(format!("stockage {:?} : compression invalide", s.key));
            }
            if !re_key().is_match(&s.key)
                || s.kind != "s3"
                || !text_ok(&s.endpoint)
                || !text_ok(&s.bucket)
                || !text_ok(&s.bucket_files)
                || !text_ok(&s.region)
                || !text_ok(&s.prefix)
            {
                e.push(format!("stockage {:?} invalide", s.key));
            }
            if !s.bucket.is_empty() && s.bucket == s.bucket_files {
                e.push(format!(
                    "stockage {:?} : Databasus et Zerobyte doivent avoir chacun leur bucket",
                    s.key
                ));
            }
            buckets.insert(&s.key, s);
            st.insert(&s.key);
        }
        for j in &self.jobs {
            if buckets
                .get(j.storage.as_str())
                .is_some_and(|s| s.bucket.is_empty())
            {
                e.push(format!(
                    "job {:?} : le stockage {:?} n'a pas de bucket Databasus",
                    j.key, j.storage
                ));
            }
        }
        for fp in &self.files {
            if buckets
                .get(fp.storage.as_str())
                .is_some_and(|s| s.bucket_files.is_empty())
            {
                e.push(format!(
                    "job files {:?} : le stockage {:?} n'a pas de bucket Zerobyte (buckets.files)",
                    fp.key, fp.storage
                ));
            }
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let mut slugs: HashSet<&str> = HashSet::new();
        for j in &self.jobs {
            let l = format!("job {} : ", j.key);
            let msg: Option<String> = if !re_key().is_match(&j.key) || seen.contains(j.key.as_str())
            {
                Some("nom invalide ou en double".into())
            } else if j.name.trim().is_empty() || !text_ok(&j.name) || j.name.chars().count() > 100
            {
                Some("libellé (nom) invalide".into())
            } else if !ns.contains(j.namespace.as_str()) {
                Some(format!("namespace {:?} absent du plan", j.namespace))
            } else if !st.contains(j.storage.as_str()) {
                Some(format!("stockage {:?} absent du plan", j.storage))
            } else if !re_slug().is_match(&j.slug) || slugs.contains(j.slug.as_str()) {
                Some("slug invalide ou en double".into())
            } else if j.kind != "postgres" && j.kind != "mongodb" {
                Some(format!("type {:?} inconnu", j.kind))
            } else if !re_host().is_match(&j.host) {
                Some("hôte invalide".into())
            } else if j.path == "passerelle" && !is_tailnet_host(&j.host) {
                Some(
                    "hôte de passerelle : une IP tailnet (100.64.0.0/10) est exigée, pas un nom"
                        .into(),
                )
            } else if j.port < 1 {
                Some("port invalide".into())
            } else if !re_base().is_match(&j.database) {
                Some("nom de base invalide".into())
            } else if validate_cron(&j.cron).is_err()
                || (!j.local_cron.is_empty() && validate_cron(&j.local_cron).is_err())
            {
                Some("cron invalide".into())
            } else if !timezone_ok(&j.timezone) {
                Some("fuseau invalide".into())
            } else if j.grace_secs < 60 || j.grace_secs > 31_536_000 {
                Some("grâce hors bornes".into())
            } else if j.retention.is_empty() || j.retention.has_negative() {
                Some("rétention vide".into())
            } else if !matches!(
                j.readonly_account.as_str(),
                "creer" | "aucun" | "utiliser_existant"
            ) {
                Some("compte_lecture_seule invalide".into())
            } else {
                None
            };
            if let Some(m) = msg {
                e.push(format!("{l}{m}"));
            }
            seen.insert(&j.key);
            slugs.insert(&j.slug);
        }
        self.check_files(&mut e, &ns, &st, &mut slugs);
        if e.is_empty() {
            Ok(())
        } else {
            Err(PlanError(e))
        }
    }

    /// Forme des jobs `files` et des volumes. Les chemins n'ont jamais de `..` ni de `/` initial : ils sont relatifs à la racine d'un
    /// volume.
    fn check_files<'a>(
        &'a self,
        e: &mut Vec<String>,
        ns: &HashSet<&str>,
        st: &HashSet<&str>,
        slugs: &mut HashSet<&'a str>,
    ) {
        let mut vols: HashSet<&str> = HashSet::new();
        for v in &self.volumes {
            let l = format!("volume {} : ", v.name);
            let msg = if !v.name.starts_with(MANAGED_PREFIX)
                || !text_ok(&v.name)
                || v.name.len() > 128
                || vols.contains(v.name.as_str())
            {
                Some(format!(
                    "nom invalide ou en double (préfixe {MANAGED_PREFIX})"
                ))
            } else if !v.machine.is_empty() && !re_machine().is_match(&v.machine) {
                Some("machine invalide".to_string())
            } else if !v.root.starts_with('/')
                || clean_path(&v.root) != v.root
                || v.root == "/"
                || !text_ok(&v.root)
                || v.root.contains("..")
            {
                Some("racine invalide".to_string())
            } else if !re_root_id().is_match(&v.root_id) {
                Some("identifiant de racine invalide".to_string())
            } else {
                None
            };
            if let Some(m) = msg {
                e.push(format!("{l}{m}"));
            }
            vols.insert(&v.name);
        }
        let mut seen: HashSet<&str> = HashSet::new();
        let mut names: HashSet<&str> = HashSet::new();
        for j in &self.files {
            let l = format!("fichiers {} : ", j.key);
            let msg: Option<String> = if !re_key().is_match(&j.key) || seen.contains(j.key.as_str())
            {
                Some("nom invalide ou en double".into())
            } else if j.name.trim().is_empty() || !text_ok(&j.name) || j.name.chars().count() > 100
            {
                Some("libellé (nom) invalide".into())
            } else if !ns.contains(j.namespace.as_str()) {
                Some(format!("namespace {:?} absent du plan", j.namespace))
            } else if j.schedule != j.name
                || j.schedule.chars().count() > 128
                || names.contains(j.schedule.as_str())
            {
                Some("nom de planning invalide ou en double".into())
            } else if !st.contains(j.storage.as_str()) {
                Some(format!("stockage {:?} absent du plan", j.storage))
            } else if !re_slug().is_match(&j.slug) || slugs.contains(j.slug.as_str()) {
                Some("slug invalide ou en double".into())
            } else if !vols.contains(j.volume.as_str()) {
                Some(format!("volume {:?} absent du plan", j.volume))
            } else if !j.machine.is_empty() && !re_machine().is_match(&j.machine) {
                Some("machine invalide".into())
            } else if j.include_paths.is_empty()
                || j.include_paths.len() > 100
                || j.sources.len() > 100
            {
                Some("bornes des sources hors limites".into())
            } else if validate_cron(&j.cron).is_err() {
                Some("cron invalide".into())
            } else if !timezone_ok(&j.timezone) {
                Some("fuseau invalide".into())
            } else if j.grace_secs < 60 || j.grace_secs > 31_536_000 {
                Some("grâce hors bornes".into())
            } else if j.retention.is_empty() || j.retention.has_negative() {
                Some("rétention vide".into())
            } else if !matches!(j.before.as_str(), "" | "sqlite" | "garage-meta") {
                Some("avant invalide".into())
            } else if j.exclude.len() > 100 {
                Some("bornes des exclusions hors limites".into())
            } else {
                None
            };
            if let Some(m) = msg {
                e.push(format!("{l}{m}"));
            }
            if j.include_paths.iter().any(|c| {
                c.is_empty()
                    || c.starts_with('/')
                    || c.contains('\0')
                    || !text_ok(c)
                    || clean_path(c) != *c
                    || c == ".."
                    || c.starts_with("../")
            }) {
                e.push(format!("{l}chemin à inclure invalide"));
            }
            if j.exclude.iter().any(|x| x.trim().is_empty() || !text_ok(x)) {
                e.push(format!("{l}motif d'exclusion invalide"));
            }
            check_channels(
                e,
                &format!("fichiers {}", j.key),
                &j.channels,
                j.channels_defined,
            );
            seen.insert(&j.key);
            names.insert(&j.schedule);
            slugs.insert(&j.slug);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn valid() -> Plan {
        Plan {
            version: PLAN_VERSION,
            sha256: "a".repeat(64),
            namespaces: vec![NamespacePlan {
                key: "infra".into(),
                name: "Infra".into(),
                healthchecks_project_id: "00000000-0000-0000-0000-000000000001".into(),
                ..Default::default()
            }],
            storages: vec![StoragePlan {
                key: "s3-exemple".into(),
                kind: "s3".into(),
                endpoint: "https://s3.exemple.test".into(),
                region: "us-east-1".into(),
                bucket: "databasus".into(),
                bucket_files: "zerobyte".into(),
                path_style: true,
                ..Default::default()
            }],
            jobs: vec![JobPlan {
                key: "keycloak-primary".into(),
                name: "Keycloak primaire".into(),
                namespace: "infra".into(),
                storage: "s3-exemple".into(),
                slug: "db-keycloak-primary".into(),
                kind: "postgres".into(),
                source: "data2/keycloak/database#postgres".into(),
                path: "reseau".into(),
                host: "keycloak-postgres".into(),
                port: 5432,
                database: "keycloak".into(),
                cron: "0 2 * * *".into(),
                local_cron: "0 2 * * *".into(),
                timezone: "Europe/Paris".into(),
                grace_secs: 1800,
                credentials: CredentialsPlan {
                    user: vec!["POSTGRES_USER".into()],
                    password: vec!["POSTGRES_PASSWORD".into()],
                    resources: vec![ResourceLink {
                        stack: "keycloak".into(),
                        server: "data2".into(),
                        kind: "service".into(),
                        uuid: "abcdef1234".into(),
                    }],
                    ..Default::default()
                },
                channels_defined: true,
                channels: vec![AlertChannel {
                    id: "5dff4735-f074-4b4d-857e-acf758def289".into(),
                    kind: "email".into(),
                    ..Default::default()
                }],
                retention: Retention {
                    daily: 7,
                    ..Default::default()
                },
                readonly_account: "creer".into(),
                ..Default::default()
            }],
            files: vec![FilesPlan {
                key: "immich-library".into(),
                name: "Immich bibliothèque".into(),
                schedule: "Immich bibliothèque".into(),
                namespace: "infra".into(),
                storage: "s3-exemple".into(),
                slug: "files-immich".into(),
                volume: "cloud-infra/local/data".into(),
                include_paths: vec!["immich/library".into()],
                cron: "0 3 * * *".into(),
                timezone: "UTC".into(),
                grace_secs: 3600,
                retention: Retention {
                    daily: 7,
                    ..Default::default()
                },
                ..Default::default()
            }],
            volumes: vec![VolumePlan {
                name: "cloud-infra/local/data".into(),
                root: "/data".into(),
                root_id: "data".into(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn rejected(f: impl FnOnce(&mut Plan), needle: &str) {
        let mut p = valid();
        f(&mut p);
        let err = p.check().expect_err(needle).to_string();
        assert!(err.contains(needle), "{needle:?} absent de {err:?}");
    }

    #[test]
    fn a_well_formed_plan_is_accepted() {
        valid().check().unwrap();
    }

    #[test]
    fn bounds_and_versions() {
        rejected(|p| p.version = 1, "version de plan 1 inconnue");
        rejected(|p| p.sha256 = "xyz".into(), "sha256 invalide");
        rejected(
            |p| {
                p.jobs.clear();
                p.files.clear();
            },
            "hors bornes",
        );
    }

    #[test]
    fn database_jobs_are_checked() {
        rejected(
            |p| p.jobs[0].key = "Bad Key".into(),
            "nom invalide ou en double",
        );
        rejected(
            |p| p.jobs[0].namespace = "autre".into(),
            "namespace \"autre\" absent du plan",
        );
        rejected(
            |p| p.jobs[0].storage = "autre".into(),
            "stockage \"autre\" absent du plan",
        );
        rejected(
            |p| p.jobs[0].kind = "mysql".into(),
            "type \"mysql\" inconnu",
        );
        rejected(|p| p.jobs[0].port = 0, "port invalide");
        rejected(|p| p.jobs[0].cron = "60 2 * * *".into(), "cron invalide");
        rejected(
            |p| p.jobs[0].timezone = "Mars/Olympus".into(),
            "fuseau invalide",
        );
        rejected(|p| p.jobs[0].grace_secs = 10, "grâce hors bornes");
        rejected(
            |p| p.jobs[0].retention = Retention::default(),
            "rétention vide",
        );
        rejected(
            |p| p.jobs[0].readonly_account = "oui".into(),
            "compte_lecture_seule invalide",
        );
        rejected(
            |p| p.jobs[0].credentials.resources.clear(),
            "ressources Coolify",
        );
        rejected(
            |p| p.jobs[0].credentials.user = vec!["bad name".into()],
            "variable d'identifiants",
        );
        rejected(|p| p.jobs[0].channels_defined = false, "canaux");
    }

    #[test]
    fn gateway_hosts_must_be_tailnet_ips() {
        rejected(
            |p| {
                p.jobs[0].path = "passerelle".into();
                p.jobs[0].host = "git-db".into();
            },
            "IP tailnet",
        );
        let mut p = valid();
        p.jobs[0].path = "passerelle".into();
        p.jobs[0].host = "100.64.0.42".into();
        p.check().unwrap();
    }

    #[test]
    fn storages_keep_their_buckets_apart() {
        rejected(
            |p| p.storages[0].bucket_files = "databasus".into(),
            "chacun leur bucket",
        );
        rejected(|p| p.storages[0].bucket.clear(), "pas de bucket Databasus");
        rejected(
            |p| p.storages[0].bucket_files.clear(),
            "pas de bucket Zerobyte",
        );
        rejected(
            |p| p.storages[0].compression = "zstd".into(),
            "compression invalide",
        );
    }

    #[test]
    fn duplicated_slugs_are_refused_across_job_types() {
        rejected(
            |p| p.files[0].slug = "db-keycloak-primary".into(),
            "slug invalide ou en double",
        );
    }

    #[test]
    fn files_jobs_and_volumes_are_checked() {
        rejected(
            |p| p.files[0].include_paths = vec!["../etc".into()],
            "chemin à inclure invalide",
        );
        rejected(
            |p| p.files[0].include_paths = vec!["/etc".into()],
            "chemin à inclure invalide",
        );
        rejected(
            |p| p.files[0].include_paths = vec!["a/../b".into()],
            "chemin à inclure invalide",
        );
        rejected(|p| p.files[0].schedule = "autre".into(), "nom de planning");
        rejected(
            |p| p.files[0].volume = "cloud-infra/x".into(),
            "volume \"cloud-infra/x\" absent",
        );
        rejected(|p| p.files[0].before = "rm".into(), "avant invalide");
        rejected(
            |p| p.volumes[0].name = "perso/x".into(),
            "préfixe cloud-infra/",
        );
        rejected(
            |p| p.volumes[0].root = "/data/../etc".into(),
            "racine invalide",
        );
        rejected(|p| p.volumes[0].root = "/".into(), "racine invalide");
        rejected(
            |p| p.volumes[0].root_id = "-x".into(),
            "identifiant de racine invalide",
        );
        rejected(
            |p| p.files[0].exclude = vec!["  ".into()],
            "motif d'exclusion invalide",
        );
    }

    #[test]
    fn go_clean_path_is_reproduced() {
        for (i, o) in [
            ("a/b/../c", "a/c"),
            ("/a//b/./c", "/a/b/c"),
            ("../x", "../x"),
            ("a/..", "."),
            ("/..", "/"),
            ("", "."),
        ] {
            assert_eq!(clean_path(i), o, "{i}");
        }
    }

    #[test]
    fn plan_json_keeps_the_go_wire_format() {
        let p = valid();
        let v: serde_json::Value = serde_json::to_value(&p).unwrap();
        assert_eq!(v["jobs"][0]["retention"]["Quotidiennes"], 7);
        assert_eq!(
            v["jobs"][0]["identifiants"]["mot_de_passe"][0],
            "POSTGRES_PASSWORD"
        );
        assert_eq!(v["stockages"][0]["bucket_files"], "zerobyte");
        assert!(v.get("healthchecks_site_url").is_none());
        let back: Plan = serde_json::from_value(v).unwrap();
        assert_eq!(back.jobs, p.jobs);
        back.check().unwrap();
    }
}
