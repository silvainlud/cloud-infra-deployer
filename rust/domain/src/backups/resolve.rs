//! Résolution de `jobs.yaml` contre le dépôt cloud-infra : alias réseau, port par défaut du moteur, passerelle Tailscale, identifiants
//! candidats, sources `files` regroupées par volume. Produit le plan envoyé à la gateway (aucun secret), le verrou des ports de
//! passerelle et des diagnostics. Aucun accès disque : le dépôt est lu par le port `Depot`.

use super::compose::{self, Compose, Service, BACKUP_NETWORK};
use super::depot::{dir_of, join, stack_dir, stacks_root, Depot};
use super::env as envv;
use super::jobs::*;
use super::lazy_re;
use super::lien::read_link_of;
use super::plan::{
    re_channel_type, re_coolify_var, re_key, re_root_id, re_slug, re_text, AlertChannel,
    CredentialsPlan, FileSource, FilesPlan, GatewayPlan, JobPlan, NamespacePlan, Plan, Redirection,
    Retention, StoragePlan, VolumePlan, GATEWAY_PORT_MIN, MANAGED_PREFIX, PLAN_VERSION,
};
use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

lazy_re!(
    re_uuid,
    r"^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$"
);

pub const TAILNET_IPS_FILE: &str = "commun/headscale/ips-tailnet.yaml";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Level {
    Error,
    Warning,
    Info,
}

impl Level {
    pub fn label(self) -> &'static str {
        match self {
            Level::Error => "erreur",
            Level::Warning => "avertissement",
            Level::Info => "info",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub level: Level,
    pub job: String,
    pub message: String,
}

impl std::fmt::Display for Diagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.level.label())?;
        if !self.job.is_empty() {
            write!(f, " [{}]", self.job)?;
        }
        write!(f, " : {}", self.message)
    }
}

/// Ports de passerelle attribués (`jobs.lock.yaml`), conservés d'une exécution à l'autre : passerelle → job → port.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Lock {
    #[serde(default)]
    pub version: u32,
    #[serde(rename = "passerelles", default)]
    pub gateways: BTreeMap<String, BTreeMap<String, u16>>,
}

impl Lock {
    pub fn new() -> Self {
        Self {
            version: 1,
            gateways: BTreeMap::new(),
        }
    }
}

pub type EnvLookup<'a> = &'a dyn Fn(&str) -> Option<String>;

pub struct Options<'a> {
    pub depot: &'a dyn Depot,
    pub lock: Option<Lock>,
    pub env: EnvLookup<'a>,
    /// Exige la présence des variables d'environnement secrètes.
    pub verify_secrets: bool,
    /// Domaines Coolify, pour déduire l'URL de Databasus et de Zerobyte quand elle n'est pas explicite ; `None` hors ligne.
    pub urls: Option<&'a dyn crate::domaines::SourceUrls>,
}

pub struct Analysis {
    pub plan: Plan,
    pub lock: Lock,
    pub diagnostics: Vec<Diagnostic>,
}

impl Analysis {
    pub fn errors(&self) -> Vec<&Diagnostic> {
        self.diagnostics
            .iter()
            .filter(|d| d.level == Level::Error)
            .collect()
    }
    pub fn ok(&self) -> bool {
        self.errors().is_empty()
    }
    pub fn has(&self, level: Level, needle: &str) -> bool {
        self.diagnostics
            .iter()
            .any(|d| d.level == level && d.message.contains(needle))
    }
    fn add(&mut self, level: Level, job: &str, message: impl Into<String>) {
        self.diagnostics.push(Diagnostic {
            level,
            job: job.into(),
            message: message.into(),
        });
    }
    fn err(&mut self, job: &str, m: impl Into<String>) {
        self.add(Level::Error, job, m)
    }
    fn warn(&mut self, job: &str, m: impl Into<String>) {
        self.add(Level::Warning, job, m)
    }
    fn info(&mut self, job: &str, m: impl Into<String>) {
        self.add(Level::Info, job, m)
    }
}

/// Durée au format de Go (`30s`, `10m0s`, `1h0m0s`).
pub fn go_duration(d: Duration) -> String {
    let s = d.as_secs();
    let (h, m, sec) = (s / 3600, (s % 3600) / 60, s % 60);
    if h > 0 {
        format!("{h}h{m}m{sec}s")
    } else if m > 0 {
        format!("{m}m{sec}s")
    } else {
        format!("{sec}s")
    }
}

fn first_non_empty<'a>(a: &'a str, b: &'a str) -> &'a str {
    if a.is_empty() {
        b
    } else {
        a
    }
}

fn origin(u: &str) -> String {
    match u.find("://") {
        None => u.to_string(),
        Some(i) => {
            let rest = &u[i + 3..];
            let rest = rest.split('/').next().unwrap_or("");
            format!("{}{rest}", &u[..i + 3])
        }
    }
}

/// URL (origine `schéma://hôte`) d'un service d'après les domaines Coolify rattachés sans ambiguïté à ce service de cette stack.
/// Jamais d'URL inventée : introuvable, ambiguë ou non vérifiable donnent une chaîne vide et un diagnostic qui en dit la cause ;
/// sans source (parcours local/offline), la configuration explicite (`url`, variables d'environnement) reste le seul chemin.
fn deduce_url(
    a: &mut Analysis,
    urls: Option<&dyn crate::domaines::SourceUrls>,
    stack_path: &str,
    service: &str,
    outil: &str,
) -> String {
    use crate::domaines::UrlService;
    let Some(urls) = urls else {
        a.info("", format!("{outil} : URL non déduite (aucune lecture Coolify dans ce mode) : renseignez l'URL explicitement"));
        return String::new();
    };
    match urls.url_du_service(stack_path, service) {
        UrlService::Trouvee(u) => u,
        UrlService::Ambigue(l) => {
            a.warn("", format!("{outil} : plusieurs domaines Coolify pour le service {service} de {stack_path} ({}) : choisissez l'URL explicitement", l.join(", ")));
            String::new()
        }
        UrlService::Introuvable => {
            a.warn("", format!("{outil} : aucun domaine Coolify rattaché au service {service} de {stack_path} : renseignez l'URL explicitement"));
            String::new()
        }
        UrlService::NonVerifiable(c) => {
            a.warn("", format!("{outil} : URL non vérifiable pour le service {service} de {stack_path} ({c}) : renseignez l'URL explicitement"));
            String::new()
        }
    }
}

fn load_service(
    d: &dyn Depot,
    server: &str,
    stack: &str,
    service: &str,
) -> Result<(Compose, Service), String> {
    let c = Compose::read(d, &stack_dir(d, server, stack))?;
    match c.services.get(service) {
        Some(s) => {
            let s = s.clone();
            Ok((c, s))
        }
        None => Err(format!("service {service:?} absent de {}", c.path)),
    }
}

/// Réglages du check Healthchecks d'un job (communs aux jobs `database` et `files`).
struct CheckResolved {
    slug: String,
    grace_secs: u32,
    channels: Vec<AlertChannel>,
    defined: bool,
}

struct Shared {
    slugs: BTreeMap<String, String>,
    channel_ns: BTreeMap<String, String>,
    names: BTreeMap<String, String>,
}

fn resolve_check(
    a: &mut Analysis,
    f: &JobsFile,
    key: &str,
    ns: &str,
    c: &CheckJob,
    default: &Option<CheckDefault>,
    sh: &mut Shared,
) -> CheckResolved {
    let slug = c.slug.clone();
    if !re_slug().is_match(&slug) {
        a.err(
            key,
            format!("check.slug {slug:?} invalide (^[a-z0-9_-]{{1,100}}$)"),
        );
    } else if let Some(other) = sh.slugs.get(&slug) {
        a.err(
            key,
            format!("check.slug {slug:?} déjà utilisé par le job {other}"),
        );
    } else {
        sh.slugs.insert(slug.clone(), key.into());
    }
    let grace = c
        .grace
        .map(|g| g.0)
        .or_else(|| default.as_ref().map(|d| d.grace.0))
        .unwrap_or_default();
    let ns_hc = f
        .namespaces
        .get(ns)
        .and_then(|n| n.healthchecks.channels.clone());
    let (mut channels, defined) = match &c.channels {
        Some(l) => (l.clone(), true),
        None => (ns_hc.clone().unwrap_or_default(), ns_hc.is_some()),
    };
    if channels.is_empty() {
        let how = if defined {
            "liste vide : les canaux du check seront retirés"
        } else {
            "clé absente : les canaux d'un check existant ne sont pas modifiés"
        };
        a.warn(key, format!("aucun canal d'alerte : les échecs ne seront pas notifiés (healthchecks.canaux du namespace {ns:?} ou check.canaux ; {how})"));
    }
    for ch in channels.iter_mut() {
        ch.name = ch.name.trim().into();
        ch.kind = ch.kind.trim().to_lowercase();
        if ch.kind.is_empty() {
            ch.kind = "email".into();
        }
        ch.id = ch.id.trim().to_lowercase();
        if !ch.id.is_empty() {
            match sh.channel_ns.get(&ch.id) {
                Some(other) if other != ns => a.err(key, format!("canal {} déjà utilisé par le namespace {other:?} : un canal Healthchecks appartient à un seul projet (clé d'API du mauvais projet ?)", ch.id)),
                _ => {
                    sh.channel_ns.insert(ch.id.clone(), ns.into());
                }
            }
        }
        if !ch.id.is_empty() && !re_uuid().is_match(&ch.id) {
            a.err(
                key,
                format!(
                    "canal id {:?} : UUID attendu (champ « id » de GET /api/v3/channels/)",
                    ch.id
                ),
            );
        } else if !ch.id.is_empty() && !re_channel_type().is_match(&ch.kind) {
            a.err(
                key,
                format!("canal {} : type {:?} invalide (ex. email)", ch.id, ch.kind),
            );
        } else if !ch.id.is_empty() {
            // identifié par id : le nom est facultatif
        } else if ch.name.contains("A_FOURNIR") {
            a.err(key, "canal : nom exact de l'intégration à fournir (A_FOURNIR) : page Integrations du projet Healthchecks");
        } else if ch.name.is_empty() || ch.name.contains(',') {
            a.err(
                key,
                format!(
                    "canal : nom d'intégration vide ou contenant une virgule ({:?})",
                    ch.name
                ),
            );
        } else if !re_channel_type().is_match(&ch.kind) {
            a.err(
                key,
                format!(
                    "canal {:?} : type {:?} invalide (ex. email)",
                    ch.name, ch.kind
                ),
            );
        }
    }
    if grace < Duration::from_secs(60) {
        a.err(
            key,
            "grâce absente ou inférieure à 1 minute (minimum de Healthchecks.io)",
        );
    } else if grace < Duration::from_secs(15 * 60) {
        a.warn(key, format!("grâce de {} : courte pour une sauvegarde (une durée de dump plus longue déclenchera une fausse alerte)", go_duration(grace)));
    }
    CheckResolved {
        slug,
        grace_secs: grace.as_secs() as u32,
        channels: channels
            .into_iter()
            .map(|c| AlertChannel {
                id: c.id,
                name: c.name,
                kind: c.kind,
            })
            .collect(),
        defined,
    }
}

/// `nom` obligatoire (libellé lisible), sans caractère de contrôle, unique par namespace dans tout le fichier.
fn check_name(
    a: &mut Analysis,
    key: &str,
    section: &str,
    name: &str,
    ns: &str,
    seen: &mut BTreeMap<String, String>,
) {
    if name.is_empty() {
        a.err(key, "nom: obligatoire (libellé lisible du job : nom du job Databasus, du planning Zerobyte et du check Healthchecks)");
        return;
    }
    if !re_text().is_match(name) || name.chars().count() > 100 {
        a.err(
            key,
            format!("nom {name:?} invalide (100 caractères au plus, sans caractère de contrôle)"),
        );
        return;
    }
    let k = format!("{ns}\0{name}");
    if let Some(other) = seen.get(&k) {
        a.err(key, format!("nom {name:?} déjà utilisé dans le namespace {ns:?} par le job {other} : les libellés sont uniques"));
        return;
    }
    seen.insert(k, format!("{section}/{key}"));
}

fn deduce_database(env: &BTreeMap<String, String>, kind: &str) -> (String, bool) {
    let get = |k: &str| env.get(k).cloned().unwrap_or_default();
    match kind {
        "postgres" => {
            if !get("POSTGRES_DB").is_empty() {
                (get("POSTGRES_DB"), true)
            } else if !get("POSTGRES_USER").is_empty() {
                (get("POSTGRES_USER"), false)
            } else {
                ("postgres".into(), false)
            }
        }
        "mongodb" => (get("MONGO_INITDB_DATABASE"), true),
        _ => (String::new(), true),
    }
}

/// Plan, verrou et diagnostics pour un `jobs.yaml` décodé.
pub fn analyze(f: &JobsFile, o: &Options) -> Analysis {
    let mut a = Analysis {
        plan: Plan {
            version: PLAN_VERSION,
            sha256: f.sha256.clone(),
            ..Default::default()
        },
        lock: Lock::new(),
        diagnostics: vec![],
    };
    let d = o.depot;
    let env = o.env;
    let timezone = if f.defaults.timezone.is_empty() {
        "UTC".to_string()
    } else {
        f.defaults.timezone.clone()
    };

    // Databasus lit ses cron en UTC, quel que soit le `TZ` de son conteneur : jamais de fuseau local pour les jobs `database`.
    let db_timezone = if f.defaults.database.timezone.is_empty() {
        "UTC".to_string()
    } else {
        f.defaults.database.timezone.clone()
    };
    if db_timezone != "UTC" {
        a.err(
            "",
            format!("defauts.database.fuseau {db_timezone:?} refusé : Databasus lit ses cron en UTC (seule valeur acceptée), écrivez les cron des jobs `database` en UTC"),
        );
    }

    // ---- sections globales ----
    for (k, n) in &f.namespaces {
        if !re_key().is_match(k) {
            a.err(
                "",
                format!("namespace {k:?} : identifiant invalide (minuscules, chiffres, tirets)"),
            );
        }
        if n.name.trim().is_empty() {
            a.err("", format!("namespace {k:?} : nom affiché manquant"));
        }
        let ws = n.databasus.workspace.trim();
        let ws = if ws.is_empty() {
            n.name.clone()
        } else {
            ws.to_string()
        };
        let pid = n.healthchecks.project_id.trim();
        if !pid.is_empty() && !re_uuid().is_match(pid) {
            a.err(k, format!("healthchecks.projet_id {pid:?} : UUID attendu (identifiant du projet dans l'URL /projects/<uuid>/)"));
        }
        a.plan.namespaces.push(NamespacePlan {
            key: k.clone(),
            name: n.name.clone(),
            description: n.description.clone(),
            workspace: ws,
            healthchecks_project: n.healthchecks.project.trim().into(),
            healthchecks_project_id: pid.into(),
        });
    }
    check_gateway_variables(&mut a, f, o);
    let mut uses_db = BTreeSet::new();
    let mut uses_files = BTreeSet::new();
    for j in f.jobs.database.values() {
        uses_db.insert(first_non_empty(&j.storage, &f.defaults.storage).to_string());
    }
    for j in f.jobs.files.values().filter(|j| j.is_active()) {
        uses_files.insert(first_non_empty(&j.storage, &f.defaults.storage).to_string());
    }
    for (k, s) in &f.storages {
        if s.kind != "s3" {
            a.err(
                "",
                format!("stockage {k:?} : seul le type s3 est pris en charge"),
            );
        }
        if s.endpoint.is_empty() {
            a.err("", format!("stockage {k:?} : endpoint obligatoire"));
        }
        if uses_db.contains(k) && s.buckets.database.is_empty() {
            a.err(
                "",
                format!("stockage {k:?} : buckets.database obligatoire (bucket de Databasus)"),
            );
        }
        if uses_files.contains(k) && s.buckets.files.is_empty() {
            a.err("", format!("stockage {k:?} : buckets.files obligatoire (bucket propre à Zerobyte) : aucun dépôt Zerobyte n'est créé tant qu'il n'est pas défini"));
        }
        if !s.buckets.database.is_empty() && s.buckets.database == s.buckets.files {
            a.err("", format!("stockage {k:?} : Databasus et Zerobyte doivent avoir chacun leur bucket ({:?} est donné aux deux ; Zerobyte n'a pas de préfixe S3 et occupe la racine du sien)", s.buckets.files));
        }
        for (nom, v) in [
            ("buckets.database", &s.buckets.database),
            ("buckets.files", &s.buckets.files),
        ] {
            if v.contains("A_FOURNIR") || v.contains("A_CONFIRMER") {
                a.err(
                    "",
                    format!(
                        "stockage {k:?} : {nom} = {v:?} : valeur à fournir (nom réel du bucket)"
                    ),
                );
            }
        }
        let c = s.zerobyte_compression();
        if !["off", "auto", "max"].contains(&c.as_str()) {
            a.err(
                "",
                format!(
                    "stockage {k:?} : compression {:?} invalide (off, auto ou max)",
                    s.compression
                ),
            );
        }
        for v in [&s.endpoint, &s.region] {
            if v.contains("A_FOURNIR") {
                a.err("", format!("stockage {k:?} : valeur à fournir (A_FOURNIR)"));
            }
        }
        a.plan.storages.push(StoragePlan {
            key: k.clone(),
            kind: s.kind.clone(),
            endpoint: s.endpoint.clone(),
            region: s.region.clone(),
            bucket: s.buckets.database.clone(),
            bucket_files: s.buckets.files.clone(),
            prefix: s.prefix.trim_matches('/').into(),
            path_style: s.path_style(),
            compression: c,
        });
    }
    if !f.defaults.storage.is_empty() && !f.storages.contains_key(&f.defaults.storage) {
        a.err(
            "",
            format!(
                "defauts.stockage {:?} non défini dans stockages",
                f.defaults.storage
            ),
        );
    }
    if timezone.parse::<chrono_tz::Tz>().is_err() {
        a.err("", format!("defauts.fuseau {timezone:?} inconnu"));
    }
    match f.defaults.database.mode.as_str() {
        "" | "logique" => {}
        m => a.err(
            "",
            format!("defauts.database.mode {m:?} non pris en charge (seul « logique » l'est)"),
        ),
    }
    let mut account = f.defaults.database.readonly_account.clone();
    match account.as_str() {
        "" => account = "creer".into(),
        "creer" => {}
        "utiliser_existant" | "aucun" => account = "utiliser_existant".into(),
        c => a.err("", format!("defauts.database.compte_lecture_seule {c:?} : « creer » ou « utiliser_existant » attendu")),
    }
    if f.defaults
        .database
        .retention
        .as_ref()
        .is_some_and(|r| r.is_invalid())
    {
        a.err(
            "",
            "defauts.database.retention : au moins un niveau positif est obligatoire",
        );
    }

    // ---- outils ----
    let mut db_srv = String::new();
    match parse_stack(&f.databasus.stack) {
        Err(e) => a.err("", format!("databasus.stack : {e}")),
        Ok((s, st)) => {
            db_srv = s;
            let db_stack = st;
            match load_service(d, &db_srv, &db_stack, &f.databasus.service) {
                Err(e) => a.err("", format!("databasus : {e}")),
                Ok((_, svc)) => {
                    if !svc.networks.contains_key(BACKUP_NETWORK) {
                        a.err("", format!("databasus : le service {} n'est pas sur le réseau {BACKUP_NETWORK}", f.databasus.service));
                    }
                }
            }
            a.plan.databasus_url = f.databasus.url.clone();
            if a.plan.databasus_url.is_empty() {
                a.plan.databasus_url = deduce_url(
                    &mut a,
                    o.urls,
                    &format!("{db_srv}/{db_stack}"),
                    &f.databasus.service,
                    "databasus",
                );
            }
        }
    }
    match parse_stack(&f.healthchecks.stack) {
        Err(e) => a.err("", format!("healthchecks.stack : {e}")),
        Ok((s, st)) => match load_service(d, &s, &st, &f.healthchecks.service) {
            Err(e) => a.err("", format!("healthchecks : {e}")),
            Ok((c, svc)) => {
                let mut ping = f.healthchecks.ping_url.clone();
                if ping.is_empty() {
                    ping = c
                        .env(d, &svc)
                        .get("PING_ENDPOINT")
                        .cloned()
                        .unwrap_or_default();
                }
                if ping.is_empty() {
                    a.err("", "healthchecks : URL de ping introuvable (PING_ENDPOINT absent du compose et healthchecks.ping_url non défini)");
                }
                a.plan.healthchecks_ping_url = ping.trim_end_matches('/').into();
                a.plan.healthchecks_url = f.healthchecks.url.clone();
                if a.plan.healthchecks_url.is_empty() && !ping.is_empty() {
                    a.plan.healthchecks_url = origin(&ping);
                }
            }
        },
    }

    // ---- passerelles ----
    struct GatewayRes {
        server: String,
        compose: Option<Compose>,
        svc: Option<Service>,
        host: String,
        ok: bool,
    }
    let mut gws: BTreeMap<String, GatewayRes> = BTreeMap::new();
    for (k, p) in &f.gateways {
        let mut res = GatewayRes {
            server: p.server.clone(),
            compose: None,
            svc: None,
            host: String::new(),
            ok: false,
        };
        let (srv, stack) = match parse_stack(&p.stack) {
            Ok(x) => x,
            Err(e) => {
                a.err("", format!("passerelle {k:?} : {e}"));
                gws.insert(k.clone(), res);
                continue;
            }
        };
        if p.server != srv {
            a.err(
                "",
                format!(
                    "passerelle {k:?} : serveur {:?} différent de celui de la stack ({srv})",
                    p.server
                ),
            );
            gws.insert(k.clone(), res);
            continue;
        }
        let (c, svc) = match load_service(d, &srv, &stack, &p.service) {
            Ok(x) => x,
            Err(e) => {
                a.err("", format!("passerelle {k:?} : {e}"));
                gws.insert(k.clone(), res);
                continue;
            }
        };
        if !svc.image.to_lowercase().contains("tailscale/tailscale") {
            a.err(
                "",
                format!(
                    "passerelle {k:?} : le service {} n'est pas un nœud Tailscale (image {:?})",
                    p.service, svc.image
                ),
            );
            gws.insert(k.clone(), res);
            continue;
        }
        res.host = if p.host.is_empty() {
            svc.hostname.clone()
        } else {
            p.host.clone()
        };
        res.ok = true;
        if res.host.is_empty() {
            a.err("", format!("passerelle {k:?} : aucun nom d'hôte (hostname du service ou passerelles.{k}.hote)"));
        }
        if !p.ip_key.is_empty() {
            match tailnet_ip(d, &p.ip_key) {
                Err(e) => {
                    a.err("", format!("passerelle {k:?} : {e}"));
                    res.ok = false;
                    res.compose = Some(c);
                    res.svc = Some(svc);
                    gws.insert(k.clone(), res);
                    continue;
                }
                Ok(ip) => {
                    res.host = ip.clone();
                    a.info("", format!("passerelle {k:?} : Databasus joint le nœud {} par son IP tailnet {ip} (commun/headscale/ips-tailnet.yaml)", svc.hostname));
                }
            }
        } else {
            a.warn("", format!("passerelle {k:?} : sans ip_cle, Databasus joint le nœud par son nom {:?}, que le DNS Docker ne résout pas (database_connection_failed) : déclarez le nœud dans commun/headscale/ips-tailnet.yaml (noeuds) et ip_cle", res.host));
        }
        res.compose = Some(c);
        res.svc = Some(svc);
        gws.insert(k.clone(), res);
    }

    // ---- jobs database ----
    let mut sh = Shared {
        slugs: BTreeMap::new(),
        channel_ns: BTreeMap::new(),
        names: BTreeMap::new(),
    };
    struct Forward {
        job: String,
        target: String,
    }
    let mut forwards: BTreeMap<String, Vec<Forward>> = BTreeMap::new();
    for (key, j) in &f.jobs.database {
        let mut jp = JobPlan {
            key: key.clone(),
            name: j.name.trim().into(),
            namespace: j.namespace.clone(),
            kind: j.kind.clone(),
            source: j.source.clone(),
            cron: j.cron.clone(),
            local_cron: j.cron.clone(),
            timezone: "UTC".into(),
            readonly_account: account.clone(),
            ..Default::default()
        };
        match j.readonly_account.as_str() {
            "" => {}
            "creer" => jp.readonly_account = "creer".into(),
            "utiliser_existant" | "aucun" => jp.readonly_account = "utiliser_existant".into(),
            c => a.err(
                key,
                format!("compte_lecture_seule {c:?} : « creer » ou « utiliser_existant » attendu"),
            ),
        }
        if jp.readonly_account == "utiliser_existant" {
            a.warn(key, "compte_lecture_seule: utiliser_existant : les identifiants lus dans Coolify (privilèges plus larges que nécessaire, mot de passe réutilisé) sont enregistrés tels quels dans Databasus ; à réserver aux bases où un compte en lecture seule ne peut pas être créé (réplique)");
        }
        if !re_key().is_match(key) {
            a.err(key, "nom de job invalide (minuscules, chiffres, tirets)");
        }
        check_name(
            &mut a,
            key,
            "database",
            &jp.name,
            &j.namespace,
            &mut sh.names,
        );
        if !f.namespaces.contains_key(&j.namespace) {
            a.err(key, format!("namespace {:?} non défini", j.namespace));
        }
        jp.storage = first_non_empty(&j.storage, &f.defaults.storage).to_string();
        if !f.storages.contains_key(&jp.storage) {
            a.err(key, format!("stockage {:?} non défini", jp.storage));
        }
        jp.retention = j
            .retention
            .or(f.defaults.database.retention)
            .unwrap_or_default();
        if jp.retention.is_invalid() {
            a.err(key, "rétention absente ou vide : définissez retention ou defauts.database.retention (au moins un niveau positif)");
        }
        if let Err(e) = validate_cron(&j.cron) {
            a.err(key, e);
        }
        // Databasus lit le cron en UTC : aucune conversion, le même cron (UTC) va à Databasus et à Healthchecks (tz=UTC, sans heure d'été).
        let ck = resolve_check(
            &mut a,
            f,
            key,
            &j.namespace,
            &j.check,
            &f.defaults.database.check,
            &mut sh,
        );
        jp.slug = ck.slug;
        jp.grace_secs = ck.grace_secs;
        jp.channels = ck.channels;
        jp.channels_defined = ck.defined;
        // source
        let src = match parse_source(&j.source) {
            Ok(s) => s,
            Err(e) => {
                a.err(key, e);
                a.plan.jobs.push(jp);
                continue;
            }
        };
        let (c, svc) = match load_service(d, &src.server, &src.stack, &src.service) {
            Ok(x) => x,
            Err(e) => {
                a.err(key, format!("source {src} : {e}"));
                a.plan.jobs.push(jp);
                continue;
            }
        };
        let engine_port = compose::engine_port(&j.kind);
        match engine_port {
            None => a.err(
                key,
                format!("type {:?} inconnu (postgres ou mongodb)", j.kind),
            ),
            Some(_) if compose::engine_of_image(&svc.image) != j.kind => {
                a.err(
                    key,
                    format!(
                        "type {:?} incohérent avec l'image {:?} du service {}",
                        j.kind, svc.image, src.service
                    ),
                );
            }
            _ => {}
        }
        let port = engine_port.unwrap_or(0);
        jp.port = port;
        let (owner_name, owner) = match c.owner(&src.service) {
            Ok((n, s)) => (n, Some(s.clone())),
            Err(e) => {
                a.err(key, e);
                (String::new(), None)
            }
        };
        jp.database = j.database.clone();
        if j.kind == "mongodb" {
            jp.auth_database = j.auth_database.clone();
            jp.direct_connection = j.direct_connection;
            if jp.auth_database.is_empty() {
                jp.auth_database = "admin".into();
            }
        }
        if jp.database.is_empty() {
            if j.kind == "postgres" {
                jp.database = "postgres".into(); // base par défaut de PostgreSQL quand rien n'est précisé
            } else {
                a.err(
                    key,
                    "base: obligatoire pour MongoDB dans jobs.yaml (nom de la base à sauvegarder)",
                );
            }
        }
        let (found, sure) = deduce_database(&c.env(d, &svc), &j.kind);
        if !jp.database.is_empty() && !found.is_empty() && found != jp.database {
            if sure {
                a.warn(key, format!("base: {:?} diffère du nom trouvé dans le compose ({found:?}) : à vérifier (normal pour une réplique ou une base créée à part)", jp.database));
            } else {
                a.warn(key, format!("base: {:?} diffère du nom déduit de POSTGRES_USER ({found:?}, POSTGRES_DB absent du compose) : à vérifier", jp.database));
            }
        }
        jp.credentials = deduce_credentials(&mut a, key, j, &c, &svc, d);
        let declared = if jp.credentials.declared_user.is_empty() {
            ""
        } else {
            " (repli : utilisateur déclaré dans le dépôt)"
        };
        a.info(key, format!("identifiants (lus dans la ressource Coolify de {}) : utilisateur ∈ [{}]{declared} ; mot de passe ∈ [{}]", stack_of(&j.source), jp.credentials.user.join(", "), jp.credentials.password.join(", ")));
        let backup_alias = owner
            .as_ref()
            .and_then(|o| o.networks.get(BACKUP_NETWORK))
            .and_then(|al| al.first().cloned())
            .unwrap_or_default();
        match j.via.as_str() {
            "" => {
                jp.path = "reseau".into();
                if src.server != db_srv {
                    a.err(key, format!("la source est sur le serveur {:?}, Databasus sur {db_srv:?} : précisez via (une passerelle ou direct)", src.server));
                }
                if owner.is_some() && backup_alias.is_empty() {
                    a.err(key, format!("le service {} (réseau porté par {owner_name}) n'a pas d'alias sur le réseau {BACKUP_NETWORK}", src.service));
                }
                jp.host = backup_alias.clone();
            }
            "direct" => {
                jp.path = "direct".into();
                if src.server == db_srv {
                    a.err(key, format!("via: direct sur le serveur de Databasus ({db_srv}) : omettez via (réseau {BACKUP_NETWORK})"));
                }
                let host = f
                    .servers
                    .get(&src.server)
                    .map(|s| s.host.clone())
                    .unwrap_or_default();
                if host.is_empty() {
                    a.err(key, format!("via: direct exige serveurs.{}.hote (adresse du serveur, seule information réseau du fichier)", src.server));
                }
                jp.host = host;
                let published = svc
                    .ports
                    .iter()
                    .find(|(_, c)| *c == port)
                    .map(|(h, _)| *h)
                    .unwrap_or(0);
                if published == 0 {
                    a.err(
                        key,
                        format!(
                            "via: direct : le compose ne publie pas le port {port} du service {}",
                            src.service
                        ),
                    );
                }
                jp.port = published;
            }
            via => {
                jp.path = "passerelle".into();
                jp.gateway = via.into();
                let Some(pr) = gws.get(via) else {
                    a.err(key, format!("passerelle {via:?} absente de passerelles : on ne peut sauvegarder un serveur qui n'est pas dans l'agent Tailscale de sauvegarde"));
                    push_secret_checks(&mut a, f, o, key, &j.namespace, &jp.storage, false);
                    a.plan.jobs.push(jp);
                    continue;
                };
                if !pr.ok {
                    a.err(
                        key,
                        format!("passerelle {via:?} invalide (voir les erreurs de la passerelle)"),
                    );
                    push_secret_checks(&mut a, f, o, key, &j.namespace, &jp.storage, false);
                    a.plan.jobs.push(jp);
                    continue;
                }
                if pr.server != src.server {
                    a.err(key, format!("la passerelle {via:?} est sur le serveur {:?}, la source sur {:?} : le nom réseau de la source ne serait pas résolu", pr.server, src.server));
                }
                if src.server == db_srv {
                    a.warn(key, format!("source située sur le serveur de Databasus ({db_srv}) et passée par la passerelle {via} : détour inutile, le réseau {BACKUP_NETWORK} suffit"));
                }
                let gw_owner = pr.compose.as_ref().and_then(|c| {
                    c.owner(&f.gateways[via].service)
                        .ok()
                        .map(|(_, s)| s.clone())
                });
                let shares = match (&owner, &gw_owner) {
                    (Some(o), Some(g)) => o.networks.keys().any(|n| g.networks.contains_key(n)),
                    _ => false,
                };
                if !shares && owner.is_some() {
                    a.err(key, format!("le service {} ne partage aucun réseau avec la passerelle {via} : il n'est pas joignable depuis son agent Tailscale", src.service));
                }
                if owner.is_some() && backup_alias.is_empty() {
                    a.err(key, format!("le service {} n'a pas d'alias sur le réseau {BACKUP_NETWORK} : la passerelle ne peut pas le viser", src.service));
                }
                jp.host = pr.host.clone();
                if !backup_alias.is_empty() {
                    forwards.entry(via.into()).or_default().push(Forward {
                        job: key.clone(),
                        target: format!("{backup_alias}:{port}"),
                    });
                }
            }
        }
        push_secret_checks(&mut a, f, o, key, &j.namespace, &jp.storage, false);
        a.plan.jobs.push(jp);
    }
    if o.verify_secrets && !f.jobs.database.is_empty() {
        for n in [envv::DATABASUS_EMAIL, envv::DATABASUS_PASSWORD] {
            if env(n).unwrap_or_default().is_empty() {
                a.err("", format!("variable d'environnement {n} absente"));
            }
        }
    }

    // ---- jobs files ----
    analyze_files(&mut a, f, o, &mut sh, &timezone);
    check_files_variables(&mut a, f, o);

    // ---- ports des passerelles + serve.json ----
    for (k, pr) in &gws {
        let mut pp = GatewayPlan {
            key: k.clone(),
            server: pr.server.clone(),
            host: pr.host.clone(),
            ..Default::default()
        };
        if pr.ok {
            if let (Some(c), Some(svc)) = (&pr.compose, &pr.svc) {
                pp.serve_file = serve_file(d, c, svc, &stacks_root(d));
            }
        }
        let existing = read_serve(d, &pp.serve_file);
        let mut ports: BTreeMap<String, u16> = o
            .lock
            .as_ref()
            .and_then(|l| l.gateways.get(k).cloned())
            .unwrap_or_default();
        let mut used: BTreeSet<u16> = ports.values().copied().collect();
        let mut fw: Vec<&Forward> = forwards
            .get(k)
            .map(|v| v.iter().collect())
            .unwrap_or_default();
        fw.sort_by(|a, b| a.job.cmp(&b.job));
        for w in &fw {
            if ports.contains_key(&w.job) {
                continue;
            }
            // reprise d'une redirection déjà présente vers la même cible
            if let Some((p, _)) = existing
                .iter()
                .find(|(p, t)| **t == w.target && !used.contains(p))
            {
                ports.insert(w.job.clone(), *p);
                used.insert(*p);
            }
        }
        for w in &fw {
            if ports.contains_key(&w.job) {
                continue;
            }
            let mut p = GATEWAY_PORT_MIN;
            while used.contains(&p) || existing.contains_key(&p) {
                p += 1;
            }
            ports.insert(w.job.clone(), p);
            used.insert(p);
        }
        let mut lock_entry = BTreeMap::new();
        for w in &fw {
            let p = ports[&w.job];
            lock_entry.insert(w.job.clone(), p);
            pp.redirections.push(Redirection {
                port: p,
                target: w.target.clone(),
                job: w.job.clone(),
            });
            for j in a.plan.jobs.iter_mut().filter(|j| j.key == w.job) {
                j.port = p;
            }
        }
        pp.redirections.sort_by_key(|r| r.port);
        if !lock_entry.is_empty() {
            a.lock.gateways.insert(k.clone(), lock_entry);
        }
        for (p, target) in &existing {
            if !pp.redirections.iter().any(|w| w.port == *p) {
                a.warn("", format!("passerelle {k} : la redirection {p} → {target} de serve.json n'est pas gérée par jobs.yaml (conservée telle quelle)"));
            }
        }
        a.plan.gateways.push(pp);
    }
    a
}

/// Variables secrètes d'un job `database` (DBADMIN_* : repli facultatif).
fn push_secret_checks(
    a: &mut Analysis,
    f: &JobsFile,
    o: &Options,
    key: &str,
    ns: &str,
    storage: &str,
    _files: bool,
) {
    if !o.verify_secrets {
        return;
    }
    let mut names = vec![envv::healthchecks_api_key_var(ns)];
    if f.storages.get(storage).is_some_and(|s| s.kind == "s3") {
        names.push(envv::s3_access_var(storage));
        names.push(envv::s3_secret_var(storage));
    }
    for n in names {
        if (o.env)(&n).unwrap_or_default().is_empty() {
            a.err(key, format!("variable d'environnement {n} absente"));
        }
    }
}

use super::validate_cron;

// ---- identifiants ----

fn credential_vars(kind: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match kind {
        "postgres" => (
            &["POSTGRES_USER", "DB_USERNAME", "KC_DB_USERNAME", "PGUSER"],
            &[
                "POSTGRES_PASSWORD",
                "DB_PASSWORD",
                "KC_DB_PASSWORD",
                "PGPASSWORD",
            ],
        ),
        "mongodb" => (
            &["MONGO_INITDB_ROOT_USERNAME"],
            &["MONGO_INITDB_ROOT_PASSWORD"],
        ),
        _ => (&[], &[]),
    }
}

/// Variables candidates d'un job : la surcharge de jobs.yaml d'abord, puis pour chaque variable de la convention du moteur, les références
/// `${X}` qu'elle contient dans le compose de la source (c'est X qui existe dans Coolify), puis son propre nom.
fn deduce_credentials(
    a: &mut Analysis,
    key: &str,
    j: &DbJob,
    c: &Compose,
    svc: &Service,
    d: &dyn Depot,
) -> CredentialsPlan {
    let (users, passwords) = credential_vars(&j.kind);
    let raw = c.raw_env(d, svc);
    let resolved = c.env(d, svc);
    let candidates = |a: &mut Analysis, over: &str, names: &[&str]| -> Vec<String> {
        let mut l: Vec<String> = vec![];
        let mut add = |n: String| {
            if !n.is_empty() && !l.contains(&n) {
                l.push(n);
            }
        };
        if !over.is_empty() {
            if !re_coolify_var().is_match(over) {
                a.err(key, format!("identifiants : nom de variable {over:?} invalide (MAJUSCULES_ET_TIRETS_BAS)"));
            }
            add(over.to_string());
            return l;
        }
        for n in names {
            for r in compose::references(raw.get(*n).map(String::as_str).unwrap_or("")) {
                add(r);
            }
            add(n.to_string());
        }
        l
    };
    let (over_u, over_p) = j
        .credentials
        .as_ref()
        .map(|c| (c.user.clone(), c.password.clone()))
        .unwrap_or_default();
    let mut p = CredentialsPlan {
        user: candidates(a, &over_u, users),
        password: candidates(a, &over_p, passwords),
        ..Default::default()
    };
    for n in users {
        if let Some(v) = resolved.get(*n).filter(|v| !v.is_empty()) {
            p.declared_user = v.clone();
            break;
        }
    }
    let mut stacks = vec![stack_of(&j.source).to_string()];
    if let Some(c) = &j.credentials {
        stacks.extend(c.also.clone());
    }
    let mut seen = BTreeSet::new();
    for st in stacks {
        if !seen.insert(st.clone()) {
            continue;
        }
        match parse_stack(&st) {
            Err(e) => a.err(key, format!("identifiants.aussi : {e}")),
            Ok((srv, stack)) => match read_link_of(d, &srv, &stack) {
                Err(e) => a.err(key, format!("stack {st} : {e}")),
                Ok(r) => p.resources.push(r),
            },
        }
    }
    if p.declared_user.is_empty() && j.kind == "postgres" && over_u.is_empty() {
        p.declared_user = "postgres".into(); // utilisateur par défaut de l'image officielle
    }
    p
}

// ---- variables déclarées dans l'environnement de la gateway ----

fn deployer_service(
    a: &mut Analysis,
    f: &JobsFile,
    o: &Options,
    report: bool,
) -> Option<(String, String, Service)> {
    let mut dep = f.deployer.clone();
    if dep.stack.is_empty() {
        dep.stack = "project/deployer/api".into();
    }
    if dep.service.is_empty() {
        dep.service = "deploy-gateway".into();
    }
    match parse_stack(&dep.stack) {
        Err(e) => {
            if report {
                a.err("", format!("deployer.stack : {e}"));
            }
            None
        }
        Ok((srv, stack)) => match load_service(o.depot, &srv, &stack, &dep.service) {
            Err(e) => {
                if report {
                    a.err("", format!("deployer : {e}"));
                }
                None
            }
            Ok((_, svc)) => Some((dep.stack, dep.service, svc)),
        },
    }
}

/// Chaque namespace doit avoir sa variable `HC_API_KEY_<NS>` déclarée dans le compose de la gateway, sinon Coolify ne la passerait pas
/// au conteneur. Affiche une ligne par namespace (jamais les valeurs).
fn check_gateway_variables(a: &mut Analysis, f: &JobsFile, o: &Options) {
    let declared = deployer_service(a, f, o, true)
        .map(|(stack, service, svc)| (stack, service, svc.environment));
    for (k, ns) in &f.namespaces {
        let mut state = vec![];
        let v = envv::healthchecks_api_key_var(k);
        let mut s = v.clone();
        if let Some((stack, service, env)) = &declared {
            if !env.contains_key(&v) {
                a.err(k, format!("variable {v} non déclarée dans l'environnement du service {service} ({stack}) : ajoutez-la à compose.yaml"));
                s.push_str(" (absente du compose)");
            }
        }
        if o.verify_secrets {
            s.push_str(if (o.env)(&v).unwrap_or_default().is_empty() {
                " : absente"
            } else {
                " : définie"
            });
        }
        state.push(s);
        let channels = match &ns.healthchecks.channels {
            Some(c) if !c.is_empty() => c
                .iter()
                .map(|x| {
                    let t = if x.kind.is_empty() { "email" } else { &x.kind };
                    if x.id.len() >= 8 {
                        format!("canal {}… ({t})", &x.id[..8])
                    } else {
                        format!("« {} » ({t})", x.name)
                    }
                })
                .collect::<Vec<_>>()
                .join(", "),
            _ => "(aucun : les échecs ne seront pas notifiés)".into(),
        };
        a.info(
            k,
            format!(
                "variables attendues : {} ; canaux d'alerte : {channels}",
                state.join(" ; ")
            ),
        );
    }
}

/// Variables propres aux jobs `files` déclarées dans l'environnement du service de la gateway.
fn check_files_variables(a: &mut Analysis, f: &JobsFile, o: &Options) {
    if a.plan.files.is_empty() {
        return;
    }
    let Some((stack, service, svc)) = deployer_service(a, f, o, false) else {
        return;
    };
    let mut expected: Vec<String> = [
        envv::ZEROBYTE_API_KEY,
        envv::ZEROBYTE_CREATE_SCHEDULES,
        envv::ZEROBYTE_REMOVE_OLD,
        envv::ZEROBYTE_ADOPT_REPOSITORY,
    ]
    .iter()
    .map(|s| s.to_string())
    .collect();
    let mut seen = BTreeSet::new();
    for fp in &a.plan.files {
        if seen.insert(fp.storage.clone()) {
            expected.extend([
                envv::s3_access_var(&fp.storage),
                envv::s3_secret_var(&fp.storage),
                envv::restic_password_var(&fp.storage),
            ]);
        }
    }
    for v in expected {
        if !svc.environment.contains_key(&v) {
            a.err("", format!("variable {v} non déclarée dans l'environnement du service {service} ({stack}) : ajoutez-la à compose.yaml (jobs `files`)"));
        }
    }
}

// ---- IP tailnet ----

/// IP tailnet d'un nœud lue dans la source unique des IP et contrôlée : présente (pas A_FOURNIR), valide, dans 100.64.0.0/10, distincte
/// des IP des serveurs et des autres nœuds.
pub fn tailnet_ip(d: &dyn Depot, key: &str) -> Result<String, String> {
    let text = d
        .read(TAILNET_IPS_FILE)
        .ok_or_else(|| format!("ip_cle {key:?} : {TAILNET_IPS_FILE} illisible : introuvable"))?;
    let doc: serde_yaml::Value =
        serde_yaml::from_str(&text).map_err(|e| format!("{TAILNET_IPS_FILE} : {e}"))?;
    let section = |n: &str| -> BTreeMap<String, String> {
        doc.get(n)
            .and_then(|m| m.as_mapping())
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| {
                        Some((
                            k.as_str()?.to_string(),
                            v.as_str().map(str::to_string).unwrap_or_default(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let (servers, nodes) = (section("serveurs"), section("noeuds"));
    let raw = nodes
        .get(key)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    if raw.is_empty() {
        return Err(format!("nœud {key:?} absent de la section noeuds de {TAILNET_IPS_FILE} : ajoutez « {key}: <IP tailnet du nœud> »"));
    }
    if raw == "A_FOURNIR" {
        return Err(format!("IP du nœud {key:?} à fournir : remplacez A_FOURNIR par l'adresse tailnet du nœud (headscale nodes list) dans noeuds.{key} de {TAILNET_IPS_FILE}"));
    }
    let ip: std::net::Ipv4Addr = raw.parse().map_err(|_| {
        format!("noeuds.{key} de {TAILNET_IPS_FILE} : {raw:?} n'est pas une adresse IPv4")
    })?;
    if !super::is_tailnet_host(&ip.to_string()) {
        return Err(format!(
            "noeuds.{key} de {TAILNET_IPS_FILE} : {ip} n'est pas dans 100.64.0.0/10"
        ));
    }
    let ip_s = ip.to_string();
    if let Some((n, _)) = servers.iter().find(|(_, v)| v.trim() == ip_s) {
        return Err(format!(
            "noeuds.{key} : {ip_s} est déjà l'IP du serveur {n}"
        ));
    }
    if let Some((n, _)) = nodes
        .iter()
        .find(|(n, v)| n.as_str() != key && v.trim() == ip_s)
    {
        return Err(format!("noeuds.{key} : {ip_s} est déjà l'IP du nœud {n}"));
    }
    Ok(ip_s)
}

// ---- serve.json ----

/// Chemin (relatif au dépôt) du `serve.json` lu par le nœud, d'après `TS_SERVE_CONFIG` et le volume monté.
fn serve_file(d: &dyn Depot, c: &Compose, svc: &Service, _root: &str) -> String {
    let Some(target) = c.env(d, svc).get("TS_SERVE_CONFIG").cloned() else {
        return String::new();
    };
    for v in &svc.volumes {
        let Some(s) = v.as_str() else { continue };
        let parts: Vec<&str> = s.split(':').collect();
        if parts.len() < 2 || !parts[0].starts_with("./") {
            continue;
        }
        if let Some(rel) = target.strip_prefix(&format!("{}/", parts[1])) {
            return join(&[&dir_of(&c.path), parts[0], rel]);
        }
    }
    String::new()
}

/// Redirections TCP existantes (port → cible).
pub fn read_serve(d: &dyn Depot, path: &str) -> BTreeMap<u16, String> {
    let mut out = BTreeMap::new();
    if path.is_empty() {
        return out;
    }
    let Some(text) = d.read(path) else { return out };
    let Ok(v) = serde_json::from_str::<serde_json::Value>(&text) else {
        return out;
    };
    if let Some(tcp) = v.get("TCP").and_then(|t| t.as_object()) {
        for (p, e) in tcp {
            if let Ok(n) = p.parse::<u16>() {
                out.insert(
                    n,
                    e.get("TCPForward")
                        .and_then(|f| f.as_str())
                        .unwrap_or("")
                        .to_string(),
                );
            }
        }
    }
    out
}

// ---- jobs files (Zerobyte) ----

#[derive(Clone)]
struct Root {
    /// Chemin hôte du montage.
    host: String,
    /// Chemin du montage côté Zerobyte / agent.
    container: String,
    id: String,
}

fn root_id(path: &str) -> String {
    let p = path.strip_prefix("/mnt/").unwrap_or(path);
    let id = p.replace(['/', '_'], "-");
    let id = id.trim_matches('-').to_string();
    if id.is_empty() {
        "racine".into()
    } else {
        id
    }
}

fn roots_of_mounts(ms: &[compose::Mount], only_mnt: bool) -> Vec<Root> {
    ms.iter()
        .filter(|m| {
            m.kind == compose::MountKind::Bind && (!only_mnt || m.container.starts_with("/mnt/"))
        })
        .map(|m| Root {
            host: m.host.clone(),
            container: m.container.clone(),
            id: root_id(&m.container),
        })
        .collect()
}

/// Racine la plus spécifique qui contient le chemin hôte.
fn find_root(roots: &[Root], host: &str) -> Option<Root> {
    let mut best: Option<&Root> = None;
    for r in roots {
        let h = r.host.trim_end_matches('/');
        if (host == h || host.starts_with(&format!("{h}/")))
            && best.is_none_or(|b| h.len() > b.host.len())
        {
            best = Some(r);
        }
    }
    best.cloned()
}

fn roots_list(rs: &[Root]) -> String {
    if rs.is_empty() {
        return "aucune".into();
    }
    rs.iter()
        .map(|r| format!("{} → {}", r.host, r.container))
        .collect::<Vec<_>>()
        .join(", ")
}

struct ZerobyteTool {
    ok: bool,
    server: String,
    roots: Vec<Root>,
    origins: Vec<String>,
}

fn analyze_zerobyte_tool(
    a: &mut Analysis,
    f: &JobsFile,
    o: &Options,
    timezone: &str,
) -> ZerobyteTool {
    let mut out = ZerobyteTool {
        ok: false,
        server: String::new(),
        roots: vec![],
        origins: vec![],
    };
    if f.jobs.files.is_empty() {
        return out;
    }
    let d = o.depot;
    let (srv, stack) = match parse_stack(&f.zerobyte.stack) {
        Ok(x) => x,
        Err(e) => {
            a.err(
                "",
                format!("zerobyte.stack : {e} (section zerobyte obligatoire pour jobs.files)"),
            );
            return out;
        }
    };
    let (c, svc) = match load_service(d, &srv, &stack, &f.zerobyte.service) {
        Ok(x) => x,
        Err(e) => {
            a.err("", format!("zerobyte : {e}"));
            return out;
        }
    };
    out.server = srv.clone();
    out.ok = true;
    let env = c.env(d, &svc);
    let tz = env.get("TZ").cloned().unwrap_or_default();
    out.origins = env
        .get("WEBHOOK_ALLOWED_ORIGINS")
        .map(|v| {
            v.split([',', ' '])
                .filter(|s| !s.is_empty())
                .map(|s| s.trim_end_matches('/').to_string())
                .collect()
        })
        .unwrap_or_default();
    out.roots = roots_of_mounts(&c.mounts(d, &svc), true);
    if out.roots.is_empty() {
        a.err("", format!("zerobyte : le service {} ne monte aucune source sous /mnt/ (volumes: /mnt/hdd:/mnt/hdd, /app-data:/mnt/app-data…) : rien à sauvegarder", f.zerobyte.service));
        out.ok = false;
    }
    a.plan.zerobyte_url = f.zerobyte.url.clone();
    if a.plan.zerobyte_url.is_empty() {
        a.plan.zerobyte_url = deduce_url(
            a,
            o.urls,
            &format!("{srv}/{stack}"),
            &f.zerobyte.service,
            "zerobyte",
        );
    }
    // Le fuseau de jobs.yaml doit être celui du conteneur : Zerobyte lit ses cron dans son TZ.
    if tz.is_empty() {
        a.warn("", format!("zerobyte : TZ absent du compose : Zerobyte lirait ses cron en UTC alors que jobs.yaml les écrit en {timezone}"));
    } else if tz != timezone {
        a.err("", format!("zerobyte : TZ={tz} du conteneur différent de defauts.fuseau ({timezone}) : les cron des jobs `files` sont lus dans le fuseau du conteneur (sans conversion), le check Healthchecks serait décalé"));
    }
    out
}

struct AgentRes {
    server: String,
    roots: Vec<Root>,
    machine: String,
    compose: bool,
    ok: bool,
}

fn analyze_files(a: &mut Analysis, f: &JobsFile, o: &Options, sh: &mut Shared, timezone: &str) {
    if f.jobs.files.is_empty() {
        return;
    }
    let d = o.depot;
    let env = o.env;
    let zb = analyze_zerobyte_tool(a, f, o, timezone);
    let create = envv::switch(
        env(envv::ZEROBYTE_CREATE_SCHEDULES).as_deref(),
        envv::ZEROBYTE_CREATE_SCHEDULES,
    );
    let remove = envv::switch(
        env(envv::ZEROBYTE_REMOVE_OLD).as_deref(),
        envv::ZEROBYTE_REMOVE_OLD,
    );
    match envv::switch(env(envv::ZEROBYTE_ADOPT_REPOSITORY).as_deref(), envv::ZEROBYTE_ADOPT_REPOSITORY) {
        Err(e) => a.err("", e),
        Ok(true) => a.warn("", format!("{}=true : si le bucket contient déjà un dépôt restic, il sera enregistré dans Zerobyte tel quel (mot de passe RESTIC_<STOCKAGE>_PASSWORD identique à celui qui l'a initialisé) au lieu d'être initialisé ; à repasser à false ensuite", envv::ZEROBYTE_ADOPT_REPOSITORY)),
        Ok(false) => {}
    }
    if let Err(e) = &remove {
        a.err("", e.clone());
    }
    match (&create, &remove) {
        (Ok(false), Ok(true)) => a.err("", format!("{}=true avec {}=false refusé : on couperait les anciennes sauvegardes sans que les nouvelles existent (passer d'abord {} à true)", envv::ZEROBYTE_REMOVE_OLD, envv::ZEROBYTE_CREATE_SCHEDULES, envv::ZEROBYTE_CREATE_SCHEDULES)),
        (_, Ok(true)) => a.warn("", format!("{}=true : à l'application, les plannings Zerobyte non gérés par le deployer seront désactivés, privés de leurs notifications, renommés « [OLD] … » et leurs destinations de notification devenues inutiles supprimées (sauvegarde existante de Zerobyte conseillée)", envv::ZEROBYTE_REMOVE_OLD)),
        _ => {}
    }
    match create {
        Err(e) => a.err("", e),
        Ok(false) => a.info("", format!("{}=false (ou absente) : première étape, la synchronisation ne créera que le dépôt restic et les checks Healthchecks des jobs `files` ; aucun volume, planning ni destination Zerobyte", envv::ZEROBYTE_CREATE_SCHEDULES)),
        Ok(true) => {}
    }
    if f.defaults
        .files
        .retention
        .as_ref()
        .is_some_and(|r| r.is_invalid())
    {
        a.err(
            "",
            "defauts.files.retention : au moins un niveau positif est obligatoire",
        );
    }
    // Domaine de ping : les destinations de notification de Zerobyte l'exigent dans WEBHOOK_ALLOWED_ORIGINS.
    if zb.ok && !a.plan.healthchecks_ping_url.is_empty() {
        let ping_origin = origin(&a.plan.healthchecks_ping_url);
        if !zb
            .origins
            .iter()
            .any(|x| x.eq_ignore_ascii_case(&ping_origin))
        {
            a.err("", format!("zerobyte : WEBHOOK_ALLOWED_ORIGINS ({}) ne contient pas l'origine du ping Healthchecks {ping_origin} : Zerobyte refuserait les destinations de notification", zb.origins.join(",")));
        }
    }
    // Agents distants
    let mut agents: BTreeMap<String, AgentRes> = BTreeMap::new();
    for (k, ag) in &f.agents {
        let mut ar = AgentRes {
            server: String::new(),
            roots: vec![],
            machine: if ag.machine.is_empty() {
                k.clone()
            } else {
                ag.machine.clone()
            },
            compose: false,
            ok: false,
        };
        if !re_key().is_match(k) {
            a.err(
                "",
                format!("agent {k:?} : identifiant invalide (minuscules, chiffres, tirets)"),
            );
            agents.insert(k.clone(), ar);
            continue;
        }
        let (srv, stack) = match parse_stack(&ag.stack) {
            Ok(x) => x,
            Err(e) => {
                a.err("", format!("agent {k:?} : {e}"));
                agents.insert(k.clone(), ar);
                continue;
            }
        };
        ar.server = srv.clone();
        ar.ok = true;
        let c = match Compose::read(d, &stack_dir(d, &srv, &stack)) {
            Ok(c) => c,
            Err(e) => {
                a.warn("", format!("agent {k:?} : la stack {} n'existe pas encore ({e}) : à créer (image zerobyte-agent de la même version que le serveur, ENABLE_REMOTE_AGENTS=true sur Zerobyte) avant d'appliquer les jobs qui l'utilisent ; les chemins sont supposés identiques sur l'agent", ag.stack));
                agents.insert(k.clone(), ar);
                continue;
            }
        };
        let Some(svc) = c.services.get(&ag.service).cloned() else {
            a.err(
                "",
                format!(
                    "agent {k:?} : service {:?} absent de {}",
                    ag.service, c.path
                ),
            );
            ar.ok = false;
            agents.insert(k.clone(), ar);
            continue;
        };
        ar.compose = true;
        // Les dossiers d'état de l'agent (configuration enrôlée, cache restic) ne sont pas des racines à sauvegarder.
        for rs in roots_of_mounts(&c.mounts(d, &svc), false) {
            if rs.container != "/var/lib/zerobyte-agent"
                && rs.container != "/var/cache/zerobyte-agent"
            {
                ar.roots.push(rs);
            }
        }
        if ar.roots.is_empty() {
            a.err(
                "",
                format!(
                    "agent {k:?} : le service {} ne monte aucun chemin hôte : rien à sauvegarder",
                    ag.service
                ),
            );
            ar.ok = false;
        }
        // ZEROBYTE_AGENT_ROOTS (JSON) : doit déclarer chaque racine (id et chemin) utilisée par les jobs.
        if let Some(raw) = c
            .env(d, &svc)
            .get("ZEROBYTE_AGENT_ROOTS")
            .filter(|v| !v.is_empty())
        {
            match serde_json::from_str::<Vec<serde_json::Value>>(raw) {
                Err(_) => a.err(
                    "",
                    format!("agent {k:?} : ZEROBYTE_AGENT_ROOTS n'est pas du JSON valide"),
                ),
                Ok(declared) => {
                    for rs in &ar.roots {
                        let found = declared.iter().any(|x| {
                            let g = |n: &str| {
                                x.get(n)
                                    .or_else(|| x.get(n.to_uppercase()))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("")
                                    .to_string()
                            };
                            g("id") == rs.id && g("path") == rs.container
                        });
                        if !found {
                            a.warn("", format!("agent {k:?} : ZEROBYTE_AGENT_ROOTS ne déclare pas la racine {{\"id\":{:?},\"path\":{:?}}} (montage {}) : Zerobyte refuserait le volume", rs.id, rs.container, rs.host));
                        }
                    }
                }
            }
        }
        agents.insert(k.clone(), ar);
    }
    let mut vols: BTreeMap<String, VolumePlan> = BTreeMap::new();
    let mut seen_schedules: BTreeMap<String, String> = BTreeMap::new();
    for (key, j) in &f.jobs.files {
        let mut fp = FilesPlan {
            key: key.clone(),
            name: j.name.trim().into(),
            namespace: j.namespace.clone(),
            timezone: timezone.into(),
            cron: j.cron.clone(),
            hot: j.hot,
            before: j.before.clone(),
            exclude: j.exclude.clone(),
            ..Default::default()
        };
        if !re_key().is_match(key) {
            a.err(key, "nom de job invalide (minuscules, chiffres, tirets)");
        }
        check_name(a, key, "files", &fp.name, &j.namespace, &mut sh.names);
        if !f.namespaces.contains_key(&j.namespace) {
            a.err(key, format!("namespace {:?} non défini", j.namespace));
        }
        fp.schedule = fp.name.clone();
        if let Some(other) = seen_schedules.get(&fp.schedule) {
            a.err(key, format!("nom {:?} déjà porté par le job files {other} : les noms de plannings Zerobyte sont uniques (sans namespace)", fp.name));
        }
        seen_schedules.insert(fp.schedule.clone(), key.clone());
        fp.start_ping = j.start_ping(&f.defaults.files);
        if fp.schedule.chars().count() > 128 {
            a.err(
                key,
                format!(
                    "nom du planning {:?} trop long (128 caractères au plus)",
                    fp.schedule
                ),
            );
        }
        fp.storage = first_non_empty(&j.storage, &f.defaults.storage).to_string();
        match f.storages.get(&fp.storage) {
            None => a.err(key, format!("stockage {:?} non défini", fp.storage)),
            Some(s) if s.kind != "s3" => a.err(
                key,
                format!(
                    "stockage {:?} : seul le type s3 est pris en charge par Zerobyte",
                    fp.storage
                ),
            ),
            _ => {}
        }
        // rétention : jamais vide (un planning Zerobyte sans rétention n'oublie jamais rien : le dépôt grossirait sans fin)
        fp.retention = j
            .retention
            .or(f.defaults.files.retention)
            .unwrap_or_default();
        if fp.retention.is_invalid() {
            a.err(key, "rétention absente ou vide : définissez retention ou defauts.files.retention (au moins un niveau positif ; un planning sans rétention ne supprime jamais rien)");
        }
        if let Err(e) = validate_cron(&j.cron) {
            a.err(key, e);
        }
        let ck = resolve_check(
            a,
            f,
            key,
            &j.namespace,
            &j.check,
            &f.defaults.files.check,
            sh,
        );
        fp.slug = ck.slug;
        fp.grace_secs = ck.grace_secs;
        fp.channels = ck.channels;
        fp.channels_defined = ck.defined;
        if !j.before.is_empty() && j.before != "sqlite" && j.before != "garage-meta" {
            a.err(
                key,
                format!("avant: {:?} inconnu (sqlite ou garage-meta)", j.before),
            );
        }
        for x in &j.exclude {
            if x.trim().is_empty() || !re_text().is_match(x) {
                a.err(key, "exclure : motif vide ou invalide");
            }
        }
        if o.verify_secrets && j.is_active() {
            let mut names = vec![
                envv::healthchecks_api_key_var(&j.namespace),
                envv::ZEROBYTE_API_KEY.to_string(),
            ];
            if f.storages.get(&fp.storage).is_some_and(|s| s.kind == "s3") {
                names.extend([
                    envv::s3_access_var(&fp.storage),
                    envv::s3_secret_var(&fp.storage),
                    envv::restic_password_var(&fp.storage),
                ]);
            }
            for n in names {
                if env(&n).unwrap_or_default().is_empty() {
                    a.err(key, format!("variable d'environnement {n} absente"));
                }
            }
        }
        if !j.is_active() {
            a.info(
                key,
                "job `files` désactivé (actif: false) : décrit mais non synchronisé",
            );
            continue;
        }
        if j.sources.is_empty() {
            a.err(key, "sources : au moins une source « <serveur>/<stack>#<service>:<chemin> » est obligatoire");
            continue;
        }
        if !zb.ok {
            continue;
        }
        // machine
        let mut agent: Option<&AgentRes> = None;
        if !j.agent.is_empty() {
            match agents.get(&j.agent) {
                None => {
                    a.err(
                        key,
                        format!("agent {:?} absent de la section agents", j.agent),
                    );
                    continue;
                }
                Some(ag) if !ag.ok => {
                    a.err(
                        key,
                        format!(
                            "agent {:?} invalide (voir les erreurs de la section agents)",
                            j.agent
                        ),
                    );
                    continue;
                }
                Some(ag) => {
                    fp.machine = ag.machine.clone();
                    agent = Some(ag);
                }
            }
        }
        let mut root: Option<Root> = None;
        let (mut hot_required, mut has_db, mut job_ok) = (false, false, true);
        let mut seen_rel = BTreeSet::new();
        for decl in &j.sources {
            let src = match parse_file_source(decl) {
                Ok(s) => s,
                Err(e) => {
                    a.err(key, e);
                    job_ok = false;
                    continue;
                }
            };
            let s = &src.source;
            match agent {
                None if s.server != zb.server => {
                    a.err(key, format!("source {decl}: sur le serveur {:?}, alors que le Zerobyte local est sur {:?} ; ajoutez agent: pour une machine distante", s.server, zb.server).replace("source {decl}:", "source"));
                    job_ok = false;
                    continue;
                }
                Some(ag) if s.server != ag.server => {
                    a.err(key, format!("source {decl} : sur le serveur {:?}, alors que l'agent {:?} est sur {:?}", s.server, j.agent, ag.server));
                    job_ok = false;
                    continue;
                }
                _ => {}
            }
            let (c, svc) = match load_service(d, &s.server, &s.stack, &s.service) {
                Ok(x) => x,
                Err(e) => {
                    a.err(key, format!("source {decl} : {e}"));
                    job_ok = false;
                    continue;
                }
            };
            let host = match compose::host_path(&c.mounts(d, &svc), &src.path) {
                Ok(h) => h,
                Err(e) => {
                    a.err(key, format!("source {decl} : {e}"));
                    job_ok = false;
                    continue;
                }
            };
            let found = match agent {
                None => {
                    let r = find_root(&zb.roots, &host);
                    if r.is_none() {
                        a.err(key, format!("source {decl} : le chemin hôte {host} n'est sous aucun montage de Zerobyte ({})", roots_list(&zb.roots)));
                    }
                    r
                }
                Some(ag) if ag.compose => {
                    let r = find_root(&ag.roots, &host);
                    if r.is_none() {
                        a.err(key, format!("source {decl} : le chemin hôte {host} n'est sous aucun montage de l'agent {} ({})", j.agent, roots_list(&ag.roots)));
                    }
                    r
                }
                // agent pas encore créé : chemins identiques, racine = premier segment
                Some(_) => {
                    let seg = host
                        .trim_start_matches('/')
                        .split('/')
                        .next()
                        .unwrap_or("")
                        .to_string();
                    (!seg.is_empty()).then(|| Root {
                        host: format!("/{seg}"),
                        container: format!("/{seg}"),
                        id: root_id(&format!("/{seg}")),
                    })
                }
            };
            let Some(rs) = found else {
                job_ok = false;
                continue;
            };
            if let Some(prev) = &root {
                if prev.container != rs.container {
                    a.err(key, format!("sources sur deux racines ({} et {}) : scindez le job (un job = une machine et une racine de disque)", prev.container, rs.container));
                    job_ok = false;
                    continue;
                }
            }
            root = Some(rs.clone());
            let seen_path = super::clean_path(&format!(
                "{}{}",
                rs.container,
                host.strip_prefix(rs.host.trim_end_matches('/'))
                    .unwrap_or("")
            ));
            let rel = seen_path
                .strip_prefix(&format!("{}/", rs.container.trim_end_matches('/')))
                .unwrap_or(&seen_path)
                .to_string();
            if seen_path == rs.container.trim_end_matches('/') {
                a.err(
                    key,
                    format!(
                        "source {decl} : couvre toute la racine {} ; désignez un sous-dossier",
                        rs.container
                    ),
                );
                job_ok = false;
                continue;
            }
            if seen_rel.insert(rel.clone()) {
                fp.include_paths.push(rel.clone());
            }
            fp.sources.push(FileSource {
                declared: decl.clone(),
                host_path: host,
                seen_path,
                relative: rel,
            });
            // copie à chaud d'un répertoire de données de base
            if !compose::engine_of_image(&svc.image).is_empty() {
                has_db = true;
                hot_required = true;
            }
        }
        fp.include_paths.sort();
        if hot_required && !j.hot {
            a.warn(key, "une source est un répertoire de données de base (PostgreSQL/MongoDB) copié en marche : cohérent seulement « après crash », jamais garanti (le dump Databasus reste la référence) ; ajoutez a_chaud: true pour accepter ce risque");
        }
        if j.hot && !has_db {
            a.info(
                key,
                "a_chaud: true sans source de base de données : sans effet",
            );
        }
        if j.hot && has_db {
            a.info(key, "volume de base de données copié à chaud (a_chaud: true) : le dump Databasus reste la sauvegarde de référence");
        }
        let Some(root) = root.filter(|_| job_ok) else {
            continue;
        };
        let v = VolumePlan {
            name: format!(
                "{MANAGED_PREFIX}{}/{}",
                if fp.machine.is_empty() {
                    "local"
                } else {
                    &fp.machine
                },
                root.id
            ),
            machine: fp.machine.clone(),
            root: root.container.clone(),
            root_id: root.id.clone(),
        };
        if !re_root_id().is_match(&root.id) {
            a.err(key, format!("racine {:?} : identifiant invalide", root.id));
            continue;
        }
        if let Some(prev) = vols.get(&v.name).filter(|p| p.root != v.root) {
            a.err(
                key,
                format!(
                    "volume {} : deux racines différentes ({}, {})",
                    v.name, prev.root, v.root
                ),
            );
            continue;
        }
        fp.volume = v.name.clone();
        vols.insert(v.name.clone(), v);
        a.plan.files.push(fp);
    }
    a.plan.volumes = vols.into_values().collect();
    if !a.plan.files.is_empty() && a.plan.zerobyte_url.is_empty() {
        a.warn("", "zerobyte : URL de l'API introuvable (ni `url` explicite ni domaine Coolify rattaché sans ambiguïté au service) : la gateway utilise zerobyte_url de sa configuration");
    }
    if o.verify_secrets
        && !a.plan.files.is_empty()
        && env(envv::ZEROBYTE_API_KEY).unwrap_or_default().is_empty()
    {
        a.err(
            "",
            format!(
                "variable d'environnement {} absente",
                envv::ZEROBYTE_API_KEY
            ),
        );
    }
}

#[allow(dead_code)]
fn _unused(_: Retention) {}
