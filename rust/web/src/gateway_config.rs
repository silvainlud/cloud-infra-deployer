//! Configuration du proxy de déploiement : variables d'environnement `DEPLOY_*` et `COOLIFY_<NOM>_URL` / `_TOKEN`
//! (mêmes noms que le deploy-gateway Go).

use deployer_adapters::coolify_deployer::DEFAULT_ENVS_PATH;
use deployer_adapters::github_oidc::GITHUB_ISSUER;
use deployer_application::deploy::CoolifyDeployer;
use deployer_domain::deploy::ResourcesConfig;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Lecture d'une variable d'environnement (vide = absente) ; remplaçable dans les tests.
pub type EnvFn<'a> = &'a dyn Fn(&str) -> Option<String>;

pub fn process_env(k: &str) -> Option<String> {
    std::env::var(k).ok().filter(|v| !v.is_empty())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GatewayConfig {
    pub listen: String,
    pub resources_file: PathBuf,
    pub state_dir: Option<PathBuf>,
    /// `DEPLOYER_DB_PATH`, sinon `<state_dir>/deployer.db` ; sans l'un ni l'autre, tout reste en mémoire.
    pub db_path: Option<PathBuf>,
    pub issuer: String,
    pub jwks_url: String,
    pub audience: String,
    pub owner_ids: Vec<String>,
    pub envs_path: String,
    pub rate_repo: usize,
    pub rate_resource: usize,
    pub grace_s: i64,
}

fn positive(env: EnvFn, key: &str, default: usize) -> Result<usize, String> {
    match env(key) {
        None => Ok(default),
        Some(v) => v
            .parse::<usize>()
            .ok()
            .filter(|n| *n > 0)
            .ok_or_else(|| format!("{key}: entier positif attendu")),
    }
}

/// Fusionne `DEPLOY_OWNER_ID` et `DEPLOY_OWNER_IDS` (liste séparée par des virgules), sans doublon.
/// Au moins un identifiant numérique est obligatoire : jamais d'ouverture par défaut.
pub fn owner_ids(single: Option<&str>, list: Option<&str>) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = vec![];
    let raw = single
        .into_iter()
        .chain(list.into_iter().flat_map(|l| l.split(',')));
    for r in raw {
        let id = r.trim();
        if id.is_empty() || out.iter().any(|o| o == id) {
            continue;
        }
        if id.parse::<u64>().is_err() {
            return Err(format!("propriétaire {id:?} invalide : un identifiant GitHub numérique est attendu (DEPLOY_OWNER_ID / DEPLOY_OWNER_IDS)"));
        }
        out.push(id.to_string());
    }
    if out.is_empty() {
        return Err(
            "DEPLOY_OWNER_ID ou DEPLOY_OWNER_IDS est obligatoire (identifiants GitHub numériques)"
                .into(),
        );
    }
    Ok(out)
}

impl GatewayConfig {
    /// `resources_file` : `ressources.yaml` du dépôt lu (voir [`resources_file_in`]).
    pub fn from_env(
        env: EnvFn,
        resources_file: &std::path::Path,
        default_listen: &str,
    ) -> Result<Self, String> {
        let issuer = env("DEPLOY_OIDC_ISSUER").unwrap_or_else(|| GITHUB_ISSUER.into());
        let jwks_url = env("DEPLOY_OIDC_JWKS_URL")
            .unwrap_or_else(|| format!("{}/.well-known/jwks", issuer.trim_end_matches('/')));
        Ok(Self {
            listen: env("DEPLOY_LISTEN").unwrap_or_else(|| default_listen.into()),
            resources_file: resources_file.to_path_buf(),
            state_dir: env("DEPLOY_STATE_DIR").map(PathBuf::from),
            db_path: env("DEPLOYER_DB_PATH").map(PathBuf::from),
            audience: env("DEPLOY_OIDC_AUDIENCE").unwrap_or_else(|| "deploy-gateway".into()),
            owner_ids: owner_ids(
                env("DEPLOY_OWNER_ID").as_deref(),
                env("DEPLOY_OWNER_IDS").as_deref(),
            )?,
            envs_path: env("DEPLOY_COOLIFY_ENVS_PATH").unwrap_or_else(|| DEFAULT_ENVS_PATH.into()),
            rate_repo: positive(env, "DEPLOY_RATE_REPO", 20)?,
            rate_resource: positive(env, "DEPLOY_RATE_RESSOURCE", 10)?,
            grace_s: positive(env, "DEPLOY_SANTE_GRACE", 30)? as i64,
            issuer,
            jwks_url,
        })
    }
}

/// Dossier de configuration du deployer dans le dépôt cloud-infra lu.
const CONFIG_DIR: &str = "src/project/deployer/config";

/// `ressources.yaml` du dépôt lu (`<dépôt>/src/project/deployer/config/ressources.yaml`) : aucune variable d'environnement dédiée.
pub fn resources_file_in(infra: &std::path::Path) -> PathBuf {
    infra.join(CONFIG_DIR).join("ressources.yaml")
}

/// `traefik.yaml` du dépôt lu.
pub fn traefik_file_in(infra: &std::path::Path) -> PathBuf {
    infra.join(CONFIG_DIR).join("traefik.yaml")
}

/// Charge et valide `ressources.yaml`.
pub fn load_resources(path: &std::path::Path) -> Result<ResourcesConfig, String> {
    let text = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    ResourcesConfig::parse(&text).map_err(|e| e.to_string())
}

/// Nom de la paire de variables d'un serveur : `COOLIFY_<NOM>_URL` et `COOLIFY_<NOM>_TOKEN`.
pub fn coolify_pair(env: EnvFn, name: &str) -> Result<(String, String), String> {
    match (
        env(&format!("COOLIFY_{name}_URL")),
        env(&format!("COOLIFY_{name}_TOKEN")),
    ) {
        (Some(u), Some(t)) => Ok((u, t)),
        _ => Err(format!(
            "COOLIFY_{name}_URL et COOLIFY_{name}_TOKEN sont obligatoires"
        )),
    }
}

/// Un client Coolify par serveur utilisé (un serveur déclaré sans ressource n'exige pas de jeton).
pub fn coolify_clients(
    cfg: &ResourcesConfig,
    env: EnvFn,
    envs_path: &str,
) -> Result<HashMap<String, Arc<dyn CoolifyDeployer>>, String> {
    let mut out: HashMap<String, Arc<dyn CoolifyDeployer>> = HashMap::new();
    for (name, server) in &cfg.servers {
        if !cfg.server_in_use(name) {
            continue;
        }
        let (url, token) =
            coolify_pair(env, &server.coolify).map_err(|e| format!("{e} (serveur {name})"))?;
        out.insert(
            name.clone(),
            Arc::new(deployer_adapters::HttpCoolifyDeployer::new(
                &url, &token, envs_path,
            )),
        );
    }
    Ok(out)
}

/// Clients Coolify (lecture des identifiants des bases) pour chaque équipe dont `COOLIFY_<ÉQUIPE>_URL` et `_TOKEN` sont définis.
pub fn coolify_variable_clients(
    cfg: &deployer_domain::deploy::BackupsConfig,
    env: &deployer_application::backups::EnvFn,
    envs_path: &str,
) -> std::collections::BTreeMap<
    String,
    Arc<dyn deployer_application::backups::variables::CoolifyVariableSource>,
> {
    let mut clients: std::collections::BTreeMap<
        String,
        Arc<dyn deployer_application::backups::variables::CoolifyVariableSource>,
    > = Default::default();
    for team in cfg.teams() {
        if let (Some(url), Some(token)) = (
            env(&format!("COOLIFY_{team}_URL")),
            env(&format!("COOLIFY_{team}_TOKEN")),
        ) {
            clients.insert(
                team,
                Arc::new(deployer_adapters::HttpCoolifyDeployer::new(
                    &url, &token, envs_path,
                )),
            );
        }
    }
    clients
}

/// Volet sauvegardes : `None` sans bloc `sauvegardes` dans `ressources.yaml`. Les clients Coolify (lecture des identifiants des bases)
/// existent pour chaque équipe dont `COOLIFY_<ÉQUIPE>_URL` et `_TOKEN` sont définis.
pub fn build_backups(
    resources: &ResourcesConfig,
    env: deployer_application::backups::EnvFn,
    envs_path: &str,
    ops: Option<Arc<dyn deployer_application::operations::OperationStore>>,
) -> Option<Arc<deployer_application::backups::BackupManager>> {
    use deployer_application::backups::variables::AliasVariableReader;
    use deployer_application::backups::{BackupManager, DepsFactory, SyncDeps};
    let cfg = resources.backups.clone()?;
    let clients = coolify_variable_clients(&cfg, &env, envs_path);
    let reader_cfg = cfg.clone();
    let env_for_deps = env.clone();
    let factory: DepsFactory = Arc::new(move |plan, op| {
        let zerobyte_key = env_for_deps("ZEROBYTE_API_KEY").unwrap_or_default();
        SyncDeps {
            databasus: (!plan.jobs.is_empty())
                .then(|| Arc::new(deployer_adapters::HttpDatabasus::new(&plan.databasus_url)) as _),
            zerobyte: (!plan.zerobyte_url.is_empty() && !zerobyte_key.is_empty()).then(|| {
                Arc::new(deployer_adapters::HttpZerobyte::new(
                    &plan.zerobyte_url,
                    &zerobyte_key,
                )) as _
            }),
            variables: (!clients.is_empty()).then(|| {
                Arc::new(AliasVariableReader {
                    cfg: reader_cfg.clone(),
                    clients: clients.clone(),
                    op: op.into(),
                }) as _
            }),
            hc: Arc::new(deployer_adapters::HttpHealthchecksFactory {
                base: plan.healthchecks_url.clone(),
            }),
        }
    });
    let m = BackupManager::new(cfg, env, factory);
    Some(Arc::new(match ops {
        Some(s) => m.with_store(s),
        None => m,
    }))
}

/// Volet crons : actif dès qu'une ressource a un bloc `crons` (et que la section `sauvegardes` fournit les URL Healthchecks).
pub fn build_crons(
    resources: &ResourcesConfig,
    env: deployer_application::backups::EnvFn,
    ops: Option<Arc<dyn deployer_application::operations::OperationStore>>,
) -> Option<Arc<deployer_application::crons::CronsManager>> {
    if !resources.resources.values().any(|r| r.crons.is_some()) {
        return None;
    }
    let base = resources.backups.as_ref()?.healthchecks_url.clone();
    deployer_application::crons::CronsManager::new(
        resources.clone(),
        env,
        Arc::new(deployer_adapters::HttpHealthchecksFactory { base }),
    )
    .map(|m| {
        Arc::new(match ops {
            Some(s) => m.with_store(s),
            None => m,
        })
    })
}

/// Synchronisation Traefik, active si `traefik.yaml` existe dans le dépôt lu (`file`) et que `DEPLOY_TRAEFIK_COOLIFY` désigne la paire
/// `COOLIFY_<NOM>_URL` / `COOLIFY_<NOM>_TOKEN` (jeton de l'équipe qui porte les deux serveurs). Un `traefik.yaml` illisible ou invalide
/// est une erreur : le volet reste inactif et le service démarre.
pub fn build_traefik(
    cfg: &GatewayConfig,
    env: EnvFn,
    file: &std::path::Path,
    ops: Option<Arc<dyn deployer_application::operations::OperationStore>>,
) -> Result<Option<Arc<deployer_application::traefik::TraefikManager>>, String> {
    if !file.is_file() {
        return Ok(None);
    }
    let Some(name) = env("DEPLOY_TRAEFIK_COOLIFY") else {
        return Ok(None);
    };
    let text = std::fs::read_to_string(file)
        .map_err(|e| format!("traefik.yaml {} : {e}", file.display()))?;
    let tcfg = deployer_domain::traefik::TraefikConfig::parse(&text)
        .map_err(|e| format!("traefik.yaml invalide : {e}"))?;
    let (url, token) = match (
        env(&format!("COOLIFY_{name}_URL")),
        env(&format!("COOLIFY_{name}_TOKEN")),
    ) {
        (Some(u), Some(t)) => (u, t),
        _ => {
            return Err(format!(
                "COOLIFY_{name}_URL et COOLIFY_{name}_TOKEN sont obligatoires (synchronisation Traefik)"
            ))
        }
    };
    let client = Arc::new(deployer_adapters::HttpCoolifyDeployer::new(
        &url,
        &token,
        &cfg.envs_path,
    ));
    let m = deployer_application::traefik::TraefikManager::new(
        tcfg,
        client,
        // verrou et historique du proxy : dossier d'état dédié, sinon le dossier de données (mode serve : état dans la base)
        cfg.state_dir
            .clone()
            .or_else(|| env("DEPLOYER_DATA_DIR").map(Into::into)),
    );
    Ok(Some(Arc::new(match ops {
        Some(s) => m.with_store(s),
        None => m,
    })))
}

/// Ouvre la base SQLite, importe une fois les anciens JSON (`runs/*.json`, `etat.json`) des dossiers donnés, applique la
/// rétention puis la reprogramme chaque jour.
pub fn open_storage(
    db_path: &std::path::Path,
    import_dirs: &[PathBuf],
    retention_days: i64,
    instance: &str,
) -> Result<deployer_adapters::SqliteDb, String> {
    let db = deployer_adapters::SqliteDb::open(db_path)
        .map_err(|e| e.to_string())?
        .with_instance(instance);
    // Runs laissés « en cours » par une exécution précédente de CE processus (jamais ceux de l'autre processus qui partage la base).
    match db.recover_own(chrono::Utc::now()) {
        Ok(0) => {}
        Ok(n) => tracing::warn!(
            runs = n,
            instance,
            "runs interrompus par le redémarrage marqués en échec"
        ),
        Err(e) => return Err(format!("reprise des runs : {e}")),
    }
    // Signe de vie des lignes « en cours » : l'autre processus les voit vivantes tant que celui-ci tourne.
    db.spawn_heartbeat();
    for d in import_dirs {
        match deployer_adapters::import_json(&db, d) {
            Ok(r) if r.runs > 0 || r.state => tracing::info!(
                dossier = %d.display(), runs = r.runs, ignores = r.skipped, etat = r.state,
                "anciens fichiers JSON importés dans SQLite (les fichiers restent en place)"
            ),
            Ok(_) => {}
            Err(e) => return Err(format!("importation de {} : {e}", d.display())),
        }
    }
    let purge =
        |db: &deployer_adapters::SqliteDb| match db.purge(chrono::Utc::now(), retention_days) {
            Ok(n) if n > 0 => {
                tracing::info!(runs = n, jours = retention_days, "runs expirés supprimés")
            }
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "purge des runs impossible"),
        };
    purge(&db);
    let bg = db.clone();
    tokio::spawn(async move {
        let mut tick = tokio::time::interval(std::time::Duration::from_secs(24 * 3600));
        tick.tick().await;
        loop {
            tick.tick().await;
            let b = bg.clone();
            let _ = tokio::task::spawn_blocking(move || {
                if let Err(e) = b.purge(chrono::Utc::now(), retention_days) {
                    tracing::warn!(error = %e, "purge des runs impossible");
                }
            })
            .await;
        }
    });
    Ok(db)
}

/// Assemble le service : adaptateurs réels derrière les ports. Renvoie aussi le JWKS (sonde au démarrage).
pub fn build_service(
    cfg: &GatewayConfig,
    resources: ResourcesConfig,
    env: EnvFn,
    state_store: Arc<dyn deployer_application::deploy::DeployStateStore>,
    version: &str,
    identity: Option<deployer_application::deploy::SelfIdentity>,
) -> Result<
    (
        Arc<deployer_application::deploy::DeploymentService>,
        Arc<deployer_adapters::HttpJwks>,
    ),
    String,
> {
    use deployer_application::deploy::{DeploymentService, ServiceOptions, ServiceParts};
    use deployer_application::SystemClock;
    let clock: Arc<dyn deployer_application::Clock> = Arc::new(SystemClock);
    let jwks = Arc::new(deployer_adapters::HttpJwks::new(
        &cfg.jwks_url,
        clock.clone(),
    ));
    let verifier = Arc::new(deployer_adapters::GithubOidcVerifier::new(
        &cfg.issuer,
        &cfg.audience,
        cfg.owner_ids.clone(),
        jwks.clone(),
        clock.clone(),
    ));
    let coolify = coolify_clients(&resources, env, &cfg.envs_path)?;
    let service = DeploymentService::new(ServiceParts {
        config: Arc::new(resources),
        verifier,
        coolify,
        clock,
        state_store,
        journal: Arc::new(deployer_adapters::TracingJournal {
            version: version.into(),
        }),
        options: ServiceOptions {
            rate_per_repository: cfg.rate_repo,
            rate_per_resource: cfg.rate_resource,
            grace: chrono::Duration::seconds(cfg.grace_s),
        },
    })?;
    let service = match identity {
        Some(i) => service.with_identity(i),
        None => service,
    };
    Ok((Arc::new(service), jwks))
}

/// Sans base SQLite : état en mémoire seulement (perdu au redémarrage).
pub struct MemoryOnly;
impl deployer_application::deploy::DeployStateStore for MemoryOnly {
    fn load(&self) -> Result<Option<String>, String> {
        Ok(None)
    }
    fn save(&self, _: &str) {}
}

/// Nom d'instance de ce processus dans la base partagée : `DEPLOYER_INSTANCE`, sinon le mode (`ui`, `gateway`, `all`).
pub fn instance_name(env: EnvFn, mode: &str) -> String {
    env("DEPLOYER_INSTANCE").unwrap_or_else(|| mode.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn env_of<'a>(pairs: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
        move |k| {
            pairs
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn defaults_match_the_go_gateway() {
        let e = env_of(&[("DEPLOY_OWNER_ID", "37145433")]);
        let c = GatewayConfig::from_env(&e, Path::new("/repo/r.yaml"), "0.0.0.0:8080").unwrap();
        assert_eq!(c.listen, "0.0.0.0:8080");
        assert_eq!(c.resources_file, PathBuf::from("/repo/r.yaml"));
        assert_eq!(c.audience, "deploy-gateway");
        assert_eq!(c.issuer, "https://token.actions.githubusercontent.com");
        assert_eq!(
            c.jwks_url,
            "https://token.actions.githubusercontent.com/.well-known/jwks"
        );
        assert_eq!((c.rate_repo, c.rate_resource, c.grace_s), (20, 10, 30));
        assert_eq!(c.envs_path, "/api/v1/applications/{uuid}/envs");
        assert_eq!(c.state_dir, None);
    }

    #[test]
    fn every_documented_variable_is_honoured_() {
        let e = env_of(&[
            ("DEPLOY_LISTEN", ":9000"),
            ("DEPLOY_STATE_DIR", "/state"),
            ("DEPLOY_OIDC_ISSUER", "https://iss.example/"),
            ("DEPLOY_OIDC_AUDIENCE", "aud"),
            ("DEPLOY_OWNER_IDS", "1, 2"),
            ("DEPLOY_COOLIFY_ENVS_PATH", "/x/{uuid}"),
            ("DEPLOY_RATE_REPO", "5"),
            ("DEPLOY_RATE_RESSOURCE", "3"),
            ("DEPLOY_SANTE_GRACE", "7"),
        ]);
        let c = GatewayConfig::from_env(&e, Path::new("/b.yaml"), "x").unwrap();
        assert_eq!(c.resources_file, PathBuf::from("/b.yaml"));
        assert_eq!(c.listen, ":9000");
        assert_eq!(c.jwks_url, "https://iss.example/.well-known/jwks");
        assert_eq!(c.owner_ids, ["1", "2"]);
        assert_eq!((c.rate_repo, c.rate_resource, c.grace_s), (5, 3, 7));
        assert_eq!(c.state_dir, Some(PathBuf::from("/state")));
        assert_eq!(
            resources_file_in(Path::new("/repo")),
            PathBuf::from("/repo/src/project/deployer/config/ressources.yaml")
        );
    }

    #[test]
    fn owners_are_mandatory_numeric_and_deduplicated() {
        assert_eq!(owner_ids(Some("1"), Some("1,2, 2 ,")).unwrap(), ["1", "2"]);
        assert!(owner_ids(None, None).unwrap_err().contains("obligatoire"));
        assert!(owner_ids(Some("silvainlud"), None)
            .unwrap_err()
            .contains("numérique"));
        assert!(owner_ids(None, Some("1,x")).is_err());
    }

    #[test]
    fn bad_numbers_are_refused() {
        for (k, v) in [
            ("DEPLOY_RATE_REPO", "0"),
            ("DEPLOY_RATE_RESSOURCE", "abc"),
            ("DEPLOY_SANTE_GRACE", "-1"),
        ] {
            let pairs = [("DEPLOY_OWNER_ID", "1"), (k, v)];
            let e = env_of(&pairs);
            let err = GatewayConfig::from_env(&e, Path::new("/x"), "x").unwrap_err();
            assert!(err.contains(k), "{err}");
        }
    }

    #[test]
    fn only_servers_in_use_need_a_coolify_token() {
        let cfg = ResourcesConfig::parse(include_str!(
            "../../domain/testdata/cloud-infra-pilote.yaml"
        ))
        .unwrap();
        // project est utilisé, data2 non
        let none = env_of(&[]);
        let err = coolify_clients(&cfg, &none, "/e").err().unwrap();
        assert!(
            err.contains("COOLIFY_PROJECT_URL") && err.contains("COOLIFY_PROJECT_TOKEN"),
            "{err}"
        );
        let e = env_of(&[
            ("COOLIFY_PROJECT_URL", "https://c"),
            ("COOLIFY_PROJECT_TOKEN", "t"),
        ]);
        let clients = coolify_clients(&cfg, &e, "/e").unwrap();
        assert_eq!(clients.keys().collect::<Vec<_>>(), ["project"]);
    }

    #[test]
    fn loading_a_missing_or_invalid_file_fails() {
        assert!(load_resources(std::path::Path::new("/nonexistent/x.yaml")).is_err());
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("r.yaml");
        std::fs::write(&p, "version: 2\n").unwrap();
        assert!(load_resources(&p).is_err());
        std::fs::write(&p, include_str!("../../domain/testdata/valide.yaml")).unwrap();
        assert!(load_resources(&p).is_ok());
    }
}
