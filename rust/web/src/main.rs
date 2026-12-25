//! Composition root : assemble les adaptateurs derrière les ports et démarre le serveur.

use deployer_adapters::oidc::OidcClient;
use deployer_adapters::{
    FsInfraRepo, HttpCoolify, MemRunStore, SqliteDeployStateStore, SqliteRunStore,
};
use deployer_application::{
    ConsistencyPipeline, PipelineRegistry, QueryService, RunService, RunStore, SystemClock,
};
use deployer_domain::{Identity, Policy};
use deployer_web::config::infra_dir_problem;
use deployer_web::gateway_config::{
    build_service, load_resources, open_storage, process_env, GatewayConfig, MemoryOnly,
};
use deployer_web::{
    cli, gateway_router, router, AppState, AuthMode, Config, GatewayState, Sessions,
};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

const USAGE: &str = "usage: deployer-web [serve] | gateway [ressources.yaml] | valider <ressources.yaml> | valider-sauvegardes <jobs.yaml> --depot <cloud-infra> | sync-sauvegardes <jobs.yaml> --depot <cloud-infra> | valider-crons <crons.yaml> [--racine dir] [--ressource alias] [--maximum n] [--plan plan.json] | ecrire-crons <crons.yaml> --reponse reponse.json [--racine dir] [--sortie sortie.json] | diagnostic <alias> [ressources.yaml] | diagnostic-sauvegardes [ressources.yaml] | sante | version";

fn init_logs() {
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
}

fn version() -> String {
    process_env("DEPLOYER_VERSION").unwrap_or_else(|| env!("CARGO_PKG_VERSION").into())
}

fn fail(msg: &str) -> ! {
    eprintln!("erreur: {msg}");
    std::process::exit(1)
}

#[tokio::main]
async fn main() {
    // Développement : `.env.local` (jamais en production, où le fichier est absent de l'image).
    deployer_web::dotenv_local::load_local();
    match deployer_web::urls::check(std::env::vars().map(|(k, _)| k), &|k| process_env(k)) {
        Ok(w) => w.iter().for_each(|m| eprintln!("avertissement: {m}")),
        Err(e) => fail(&e),
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--healthcheck") {
        std::process::exit(healthcheck().await);
    }
    let rest = args.get(1..).unwrap_or(&[]);
    match args.first().map(String::as_str) {
        None | Some("serve") => serve().await,
        Some("gateway") => gateway_only(rest, "0.0.0.0:8080").await,
        Some("valider") => {
            if let Err(e) = cli::validate(rest, &mut std::io::stdout()) {
                fail(&e)
            }
        }
        Some("valider-sauvegardes") => {
            if let Err(e) = deployer_web::cli_backups::validate_backups(
                rest,
                &process_env,
                &mut std::io::stdout(),
            ) {
                fail(&e)
            }
        }
        Some("sync-sauvegardes") => {
            if let Err(e) =
                deployer_web::cli_backups::sync_backups(rest, &process_env, &mut std::io::stdout())
                    .await
            {
                fail(&e)
            }
        }
        Some("diagnostic-sauvegardes") => {
            if let Err(e) = deployer_web::cli_backups::diagnose_backups(
                rest,
                &process_env,
                &mut std::io::stdout(),
            )
            .await
            {
                fail(&e)
            }
        }
        Some("valider-crons") => {
            if let Err(e) = deployer_web::cli_crons::validate_crons(rest, &mut std::io::stdout()) {
                fail(&e)
            }
        }
        Some("ecrire-crons") => {
            if let Err(e) = deployer_web::cli_crons::write_crons(rest, &mut std::io::stdout()) {
                fail(&e)
            }
        }
        Some("diagnostic") => {
            if let Err(e) = cli::diagnostic(rest, &process_env, &mut std::io::stdout()).await {
                fail(&e)
            }
        }
        Some("sante") => {
            if let Err(e) = cli::health(&process_env).await {
                fail(&e)
            }
        }
        Some("version") => println!("{}", version()),
        Some(_) => {
            eprintln!("{USAGE}");
            std::process::exit(2)
        }
    }
}

/// Prépare le proxy de déploiement : charge et valide `ressources.yaml`, assemble le service, sonde le JWKS.
async fn start_gateway(
    gcfg: &GatewayConfig,
    runs: Arc<dyn RunStore>,
    state_store: Arc<dyn deployer_application::deploy::DeployStateStore>,
    ops: Option<Arc<dyn deployer_application::operations::OperationStore>>,
) -> Result<
    (
        tokio::net::TcpListener,
        axum::Router,
        deployer_web::routes::OperationViews,
    ),
    String,
> {
    let resources = load_resources(&gcfg.resources_file).map_err(|e| {
        format!("fichier d'autorisation invalide ou absent (refus de démarrer): {e}")
    })?;
    tracing::info!(
        emetteur = %gcfg.issuer, audience = %gcfg.audience, jwks = %gcfg.jwks_url,
        owner_ids = %gcfg.owner_ids.join(","), "configuration OIDC"
    );
    tracing::info!(
        ressources = resources.resources.len(), ressources_sha256 = %resources.sha256,
        ecoute = %gcfg.listen, version = %version(), "démarrage du proxy de déploiement"
    );
    let backups = deployer_web::gateway_config::build_backups(
        &resources,
        Arc::new(|k: &str| process_env(k)),
        &gcfg.envs_path,
        ops.clone(),
    );
    if backups.is_some() {
        tracing::info!("volet sauvegardes actif (/v1/sauvegardes)");
    }
    let crons = deployer_web::gateway_config::build_crons(
        &resources,
        Arc::new(|k: &str| process_env(k)),
        ops.clone(),
    );
    if crons.is_some() {
        tracing::info!("synchronisation des crons active (/v1/crons)");
    }
    let traefik = deployer_web::gateway_config::build_traefik(gcfg, &process_env, ops)?;
    if let Some(t) = &traefik {
        // balayage des services éphémères orphelins d'un arrêt brutal ; un échec ne bloque pas le démarrage
        match tokio::time::timeout(std::time::Duration::from_secs(30), t.recover()).await {
            Ok(Ok(())) => {}
            Ok(Err(e)) => {
                tracing::warn!(erreur = %e, "balayage des services Traefik orphelins impossible")
            }
            Err(_) => tracing::warn!("balayage des services Traefik orphelins : délai dépassé"),
        }
        tracing::info!(
            cibles = t.config().targets.len(),
            historique = t.config().history,
            "synchronisation Traefik activée (/v1/traefik)"
        );
    }
    let (service, jwks) =
        build_service(gcfg, resources, &process_env, runs, state_store, &version())?;
    tokio::spawn(async move {
        // Informatif : un échec est journalisé sans bloquer le démarrage.
        match jwks.probe().await {
            Ok(n) => tracing::info!(cles = n, "sonde au démarrage : JWKS joint"),
            Err(e) => {
                tracing::warn!(erreur = %e, "sonde au démarrage : JWKS injoignable, aucun jeton ne pourra être vérifié")
            }
        }
    });
    let listener = tokio::net::TcpListener::bind(&gcfg.listen)
        .await
        .map_err(|e| format!("écoute {} : {e}", gcfg.listen))?;
    let views = deployer_web::routes::OperationViews {
        traefik: traefik.clone(),
        crons: crons.clone(),
        backups: None,
        reader: None,
        repo_root: None,
        confirmations: None,
        links: None,
        depot: None,
        compliance: None,
    };
    Ok((
        listener,
        gateway_router(GatewayState {
            service,
            version: version(),
            backups,
            traefik,
            crons,
        }),
        views,
    ))
}

/// `deployer-web gateway [ressources.yaml]` : remplaçant direct de `deploy-gateway serve` (port 8080 par défaut) ;
/// avec `DEPLOYER_MODE=gateway`, même code sur le port 8081 par défaut. Aucune configuration Keycloak n'est lue.
async fn gateway_only(args: &[String], default_listen: &str) {
    init_logs();
    if args.len() > 1 {
        fail("usage: deployer-web gateway [ressources.yaml]");
    }
    let gcfg = GatewayConfig::from_env(
        &process_env,
        args.first().map(String::as_str),
        default_listen,
    )
    .unwrap_or_else(|e| fail(&e));
    let retention =
        deployer_web::config::retention_days(process_env("DEPLOYER_RETENTION_DAYS").as_deref())
            .unwrap_or_else(|e| fail(&e));
    let db_path = gcfg
        .db_path
        .clone()
        .or_else(|| gcfg.state_dir.as_ref().map(|d| d.join("deployer.db")))
        .or_else(|| {
            process_env("DEPLOYER_DATA_DIR").map(|d| std::path::Path::new(&d).join("deployer.db"))
        });
    type Stores = (
        Arc<dyn RunStore>,
        Arc<dyn deployer_application::deploy::DeployStateStore>,
        Option<Arc<dyn deployer_application::operations::OperationStore>>,
    );
    let (runs, state, ops): Stores = match db_path {
        Some(p) => {
            let imports: Vec<_> = gcfg.state_dir.iter().cloned().collect();
            let instance = deployer_web::gateway_config::instance_name(&process_env, "gateway");
            let db = open_storage(&p, &imports, retention, &instance).unwrap_or_else(|e| fail(&e));
            (
                Arc::new(SqliteRunStore::new(db.clone())),
                Arc::new(SqliteDeployStateStore::new(db.clone())),
                Some(Arc::new(deployer_adapters::SqliteOperationStore::new(db))),
            )
        }
        None => (Arc::new(MemRunStore::default()), Arc::new(MemoryOnly), None),
    };
    let (listener, app, _) = start_gateway(&gcfg, runs, state, ops)
        .await
        .unwrap_or_else(|e| fail(&e));
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("serveur");
}

async fn serve() {
    let mode = deployer_web::config::Mode::from_env().unwrap_or_else(|e| {
        eprintln!("configuration invalide : {e}");
        std::process::exit(2)
    });
    if mode == deployer_web::config::Mode::Gateway {
        return gateway_only(&[], "0.0.0.0:8081").await;
    }
    init_logs();
    let cfg = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("configuration invalide : {e}");
            std::process::exit(2);
        }
    };

    // Synchronisation intégrée du clone (DEPLOYER_REPO_GIT_URL) : première lecture avant tout, un échec n'empêche pas de démarrer.
    let (repo_sync, synced_dir) =
        deployer_web::depot_api::build_sync(&process_env).unwrap_or_else(|e| fail(&e));
    if let Some(dir) = &synced_dir {
        if *dir != cfg.infra_dir {
            fail(&format!(
                "CLOUD_INFRA_DIR doit valoir {} avec DEPLOYER_REPO_GIT_URL (valeur actuelle : {})",
                dir.display(),
                cfg.infra_dir.display()
            ));
        }
        match repo_sync.trigger().await {
            Ok(o) => tracing::info!(sha = ?o.sha, "dépôt : clone initial prêt"),
            Err(e) => {
                tracing::warn!(erreur = %e, "dépôt : première synchronisation en échec");
                eprintln!("AVERTISSEMENT : première synchronisation du dépôt en échec : {e}");
            }
        }
    }
    if let Some(aide) = infra_dir_problem(&cfg.infra_dir) {
        tracing::warn!("{aide}");
        eprintln!("AVERTISSEMENT : {aide}");
    }
    let repo = Arc::new(FsInfraRepo::new(&cfg.infra_dir));
    // Équipes Coolify : celles que nomment les `.coolify.yaml` du dépôt (convention COOLIFY_<NOM>_URL / _TOKEN).
    let teams: Vec<String> = {
        use deployer_application::InfraRepo;
        match repo.catalog().await {
            Ok(c) => c
                .nodes
                .values()
                .filter_map(|n| n.link.as_ref())
                .map(|l| l.coolify.clone())
                .collect::<std::collections::BTreeSet<_>>()
                .into_iter()
                .collect(),
            Err(e) => {
                tracing::warn!(error = %e, "dépôt cloud-infra illisible au démarrage");
                vec![]
            }
        }
    };
    let coolify = Arc::new(HttpCoolify::from_env(&teams));
    let diagram_status = Arc::new(
        deployer_web::status::StatusService::new(repo.clone(), coolify.clone())
            .with_endpoints_root(&cfg.infra_dir),
    );
    let mut imports = vec![cfg.data_dir.clone(), cfg.data_dir.join("deploy")];
    if let Some(d) = process_env("DEPLOY_STATE_DIR") {
        imports.push(d.into());
    }
    let instance = deployer_web::gateway_config::instance_name(
        &process_env,
        match mode {
            deployer_web::config::Mode::Ui => "ui",
            deployer_web::config::Mode::Gateway => "gateway",
            deployer_web::config::Mode::All => "all",
        },
    );
    let db = open_storage(&cfg.db_path, &imports, cfg.retention_days, &instance)
        .unwrap_or_else(|e| fail(&e));
    let store = Arc::new(SqliteRunStore::new(db.clone()));
    let gateway_runs: Arc<dyn RunStore> = store.clone();
    // Volet sauvegardes de l'interface : actif si jobs.yaml existe dans le dépôt ; les identifiants des bases sont lus dans Coolify
    // quand DEPLOY_RESSOURCES_FILE décrit le bloc `sauvegardes`, sinon dans DBADMIN_*.
    let backups_ui = {
        use deployer_application::backups::overview::BackupsUi;
        let env = deployer_web::backups_ui::process_env_arc();
        let variables = process_env("DEPLOY_RESSOURCES_FILE")
            .and_then(|f| {
                deployer_web::gateway_config::load_resources(std::path::Path::new(&f)).ok()
            })
            .and_then(|r| r.backups)
            .map(|cfg| deployer_web::backups_ui::CoolifyVariables {
                clients: deployer_web::gateway_config::coolify_variable_clients(
                    &cfg,
                    &env,
                    deployer_adapters::coolify_deployer::DEFAULT_ENVS_PATH,
                ),
                cfg,
            });
        let source = deployer_web::backups_ui::InfraBackupsSource::new(
            cfg.infra_dir.clone(),
            env,
            variables,
        );
        source.jobs_file.is_file().then(|| {
            Arc::new(BackupsUi::new(Arc::new(source)).with_store(Arc::new(
                deployer_adapters::SqliteOperationStore::new(db.clone()),
            )))
        })
    };
    let mut pipelines = PipelineRegistry::default().with(Arc::new(ConsistencyPipeline {
        repo: repo.clone(),
        coolify: coolify.clone(),
    }));
    if let Some(ui) = &backups_ui {
        pipelines = pipelines.with(Arc::new(
            deployer_application::backups::overview::BackupsSyncPipeline { ui: ui.clone() },
        ));
    }
    let runs = RunService::new(pipelines, store, Arc::new(SystemClock));
    let queries = QueryService::new(repo.clone(), runs.clone());

    let auth = match &cfg.oidc {
        Some(o) => AuthMode::Oidc(Arc::new(OidcClient::new(o.clone()))),
        None => {
            tracing::warn!(
                "DEPLOYER_AUTH_DEV=1 : AUCUNE authentification, ne jamais exposer ce mode"
            );
            AuthMode::Dev(Identity {
                subject: "dev".into(),
                name: "Développeur local".into(),
                email: None,
                groups: cfg.operator_groups.clone(),
            })
        }
    };
    let mut state = AppState {
        runs,
        queries,
        diagram_status,
        auth,
        policy: Policy {
            viewer_groups: cfg.viewer_groups.clone(),
            operator_groups: cfg.operator_groups.clone(),
        },
        sessions: Sessions::default(),
        secure_cookies: cfg.secure_cookies,
        version: cfg.version.clone(),
        web_dist: cfg.web_dist.clone(),
        operations: Default::default(),
    };
    state.operations.backups = backups_ui;
    state.operations.repo_root = Some(cfg.infra_dir.clone());
    state.operations.links = Some(Arc::new(deployer_web::run_links::RunLinks::from_env(
        &process_env,
    )));
    state.operations.reader = Some(Arc::new(deployer_adapters::SqliteOperationStore::new(
        db.clone(),
    )));
    // Proxy de déploiement GitHub : activé par DEPLOY_RESSOURCES_FILE, sur son propre port (DEPLOY_LISTEN, 8081 par défaut)
    // car il est exposé à GitHub alors que l'interface reste derrière le VPN.
    let gateway_file =
        process_env("DEPLOY_RESSOURCES_FILE").filter(|_| mode != deployer_web::config::Mode::Ui);
    if let Some(file) = gateway_file {
        let mut gcfg = GatewayConfig::from_env(&process_env, Some(&file), "0.0.0.0:8081")
            .unwrap_or_else(|e| fail(&e));
        gcfg.state_dir = None;
        let (gl, gapp, views) = start_gateway(
            &gcfg,
            gateway_runs,
            Arc::new(SqliteDeployStateStore::new(db.clone())),
            Some(Arc::new(deployer_adapters::SqliteOperationStore::new(
                db.clone(),
            ))),
        )
        .await
        .unwrap_or_else(|e| fail(&e));
        let backups_ui = state.operations.backups.take();
        let reader = state.operations.reader.take();
        let links = state.operations.links.take();
        state.operations = views;
        state.operations.backups = backups_ui;
        state.operations.reader = reader;
        state.operations.repo_root = Some(cfg.infra_dir.clone());
        state.operations.links = links;
        tokio::spawn(async move {
            if let Err(e) = axum::serve(gl, gapp).await {
                tracing::error!(error = %e, "proxy de déploiement arrêté");
            }
        });
    }
    state.operations.confirmations = Some(deployer_web::confirmations_api::build_service(
        &cfg.infra_dir,
        db.clone(),
        &process_env,
    ));
    state.operations.compliance = Some(Arc::new(deployer_web::compliance_api::build(
        repo.clone(),
        coolify.clone(),
        db.clone(),
        state.operations.confirmations.clone(),
        &process_env,
    )));
    let depot = deployer_web::depot_api::build_service_with(repo.clone(), repo_sync, &process_env)
        .unwrap_or_else(|e| fail(&e));
    if deployer_web::depot_api::spawn_fallback_timer(depot.clone(), &process_env)
        .unwrap_or_else(|e| fail(&e))
    {
        tracing::info!("dépôt : minuteur de secours actif");
    }
    state.operations.depot = Some(depot);
    let listener = tokio::net::TcpListener::bind(&cfg.listen)
        .await
        .expect("écoute");
    tracing::info!(listen = %cfg.listen, version = %cfg.version, "deployer démarré");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await
        .expect("serveur");
}

/// Sonde `/healthz` en local (HEALTHCHECK du conteneur), sans dépendance HTTP supplémentaire.
async fn healthcheck() -> i32 {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listen = std::env::var("DEPLOYER_LISTEN").unwrap_or_else(|_| "0.0.0.0:8080".into());
    let port = listen.rsplit(':').next().unwrap_or("8080");
    let Ok(mut s) = tokio::net::TcpStream::connect(format!("127.0.0.1:{port}")).await else {
        return 1;
    };
    if s.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n")
        .await
        .is_err()
    {
        return 1;
    }
    let mut buf = String::new();
    let _ = s.read_to_string(&mut buf).await;
    i32::from(!buf.starts_with("HTTP/1.0 200") && !buf.starts_with("HTTP/1.1 200"))
}
