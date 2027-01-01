//! Composition root : assemble les adaptateurs derrière les ports et démarre le serveur.

use deployer_adapters::oidc::OidcClient;
use deployer_adapters::{FsInfraRepo, HttpCoolify, SqliteDeployStateStore, SqliteRunStore};
use deployer_application::{
    task_pipelines, ConsistencyPipeline, PipelineRegistry, QueryService, RunService, SystemClock,
};
use deployer_domain::{Identity, Policy};
use deployer_web::config::infra_dir_problem;
use deployer_web::gateway_config::{
    build_service, load_resources, open_storage, process_env, GatewayConfig,
};
use deployer_web::{
    cli, gateway_router, router, AppState, AuthMode, Config, GatewayState, Sessions,
};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

const USAGE: &str = "usage: deployer-web [serve] | valider <ressources.yaml> | valider-sauvegardes <jobs.yaml> --depot <cloud-infra> [--coolify] | sync-sauvegardes <jobs.yaml> --depot <cloud-infra> [--coolify] | valider-keycloak [<keycloak.yaml>…] [--racine dir] [--central f] | valider-clusters [<cluster.yaml|dossier>…] [--racine dir] [--hotes h1,h2] | valider-crons <crons.yaml> [--racine dir] [--ressource alias] [--maximum n] [--plan plan.json] | ecrire-crons <crons.yaml> --reponse reponse.json [--racine dir] [--sortie sortie.json] | diagnostic <alias> [ressources.yaml] | diagnostic-sauvegardes [ressources.yaml] | sante | version";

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
        Some("gateway") => {
            eprintln!(
                "erreur: la sous-commande `gateway` n'existe plus : `serve` lance l'interface et l'API (proxy /v1 compris) dans le même processus"
            );
            std::process::exit(2)
        }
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
        Some("valider-keycloak") => {
            if let Err(e) =
                deployer_web::cli_keycloak::validate_keycloak(rest, &mut std::io::stdout())
            {
                fail(&e)
            }
        }
        Some("valider-clusters") => {
            if let Err(e) =
                deployer_web::cli_clusters::validate_clusters(rest, &mut std::io::stdout())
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

/// Ce que prépare la configuration du proxy de déploiement : l'écoute, le service de déploiement et les gestionnaires des volets
/// (sauvegardes, Traefik, crons). Le routeur n'est monté qu'une fois le répartiteur de tâches construit.
struct GatewayParts {
    listener: tokio::net::TcpListener,
    service: Arc<deployer_application::deploy::DeploymentService>,
    backups: Option<Arc<deployer_application::backups::BackupManager>>,
    traefik: Option<Arc<deployer_application::traefik::TraefikManager>>,
    crons: Option<Arc<deployer_application::crons::CronsManager>>,
    views: deployer_web::routes::OperationViews,
}

/// Prépare le proxy de déploiement : charge et valide `ressources.yaml`, assemble le service, sonde le JWKS.
async fn start_gateway(
    gcfg: &GatewayConfig,
    state_store: Arc<dyn deployer_application::deploy::DeployStateStore>,
    traefik_file: &std::path::Path,
    ops: Option<Arc<dyn deployer_application::operations::OperationStore>>,
) -> Result<GatewayParts, String> {
    let resources = load_resources(&gcfg.resources_file)
        .map_err(|e| format!("ressources.yaml invalide : {e}"))?;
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
        tracing::info!("volet sauvegardes actif (tâche sauvegardes-synchronisation)");
    }
    let crons = deployer_web::gateway_config::build_crons(
        &resources,
        Arc::new(|k: &str| process_env(k)),
        ops.clone(),
    );
    if crons.is_some() {
        tracing::info!("synchronisation des crons active (tâche crons-synchronisation)");
    }
    let traefik =
        deployer_web::gateway_config::build_traefik(gcfg, &process_env, traefik_file, ops)?;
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
            "synchronisation Traefik activée (tâches traefik-*)"
        );
    }
    let (service, jwks) = build_service(
        gcfg,
        resources,
        &process_env,
        state_store,
        &version(),
        // Identité du service : reconnaît sa propre ressource Coolify (un déploiement de celle-ci arrête ce processus).
        deployer_web::self_probe::identity(
            &|k| process_env(k),
            &process_env("DEPLOYER_LISTEN").unwrap_or_else(|| "0.0.0.0:8080".into()),
            &version(),
        ),
    )?;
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
        deployments: None,
        keycloak: None,
        images: None,
        logos: None,
        clusters: None,
        access_admin: None,
    };
    Ok(GatewayParts {
        listener,
        service,
        backups,
        traefik,
        crons,
        views,
    })
}

/// Un seul mode de lancement : l'interface, l'API des tâches et (si `ressources.yaml` existe dans le dépôt lu) le proxy de déploiement
/// `/v1/*` tournent dans le même processus. `DEPLOYER_MODE` n'existe plus : le refuser évite qu'une ancienne stack démarre autrement.
async fn serve() {
    if let Some(m) = process_env("DEPLOYER_MODE") {
        eprintln!(
            "configuration invalide : DEPLOYER_MODE={m} n'existe plus (un seul mode : interface, API et proxy dans le même processus) ; retirer la variable"
        );
        std::process::exit(2)
    }
    init_logs();
    let mut cfg = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("configuration invalide : {e}");
            std::process::exit(2);
        }
    };

    // Synchronisation intégrée du clone (DEPLOYER_REPO_GIT_URL) : première lecture avant tout, un échec n'empêche pas de démarrer.
    let (repo_sync, synced_dir) =
        deployer_web::depot_api::build_sync(&process_env).unwrap_or_else(|e| fail(&e));
    let synchro = synced_dir.is_some();
    if let Some(dir) = synced_dir {
        // CLOUD_INFRA_DIR est le dossier de travail ; le dépôt lu est le lien `current` qu'on y tient à jour.
        cfg.infra_dir = dir;
        match repo_sync.trigger().await {
            Ok(o) => tracing::info!(sha = ?o.sha, "dépôt : clone initial prêt"),
            Err(e) => {
                tracing::warn!(erreur = %e, "dépôt : première synchronisation en échec");
                eprintln!("AVERTISSEMENT : première synchronisation du dépôt en échec : {e}");
            }
        }
    }
    if let Some(aide) = infra_dir_problem(&cfg.infra_dir, synchro) {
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
    let diagram_status = Arc::new(deployer_web::status::StatusService::new(
        repo.clone(),
        coolify.clone(),
    ));
    let mut imports = vec![cfg.data_dir.clone(), cfg.data_dir.join("deploy")];
    if let Some(d) = process_env("DEPLOY_STATE_DIR") {
        imports.push(d.into());
    }
    let instance = deployer_web::gateway_config::instance_name(&process_env, "deployer");
    let db = open_storage(&cfg.db_path, &imports, cfg.retention_days, &instance)
        .unwrap_or_else(|e| fail(&e));
    let store = Arc::new(SqliteRunStore::new(db.clone()));
    // Volet sauvegardes de l'interface : actif si jobs.yaml existe dans le dépôt ; les identifiants des bases sont lus dans Coolify
    // quand le `ressources.yaml` du dépôt lu décrit le bloc `sauvegardes`, sinon dans DBADMIN_*.
    let backups_ui = {
        use deployer_application::backups::overview::BackupsUi;
        let env = deployer_web::backups_ui::process_env_arc();
        let variables = deployer_web::gateway_config::load_resources(
            &deployer_web::gateway_config::resources_file_in(&cfg.infra_dir),
        )
        .ok()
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
    // Proxy de déploiement GitHub : activé quand le dépôt lu contient `ressources.yaml`. Démarré avant le répartiteur, car le service de
    // déploiement sert aussi les déploiements de la page Applications : un seul verrou par ressource pour les deux entrées.
    // Fichier absent ou invalide : le service démarre quand même, sans proxy, et la page Applications dit pourquoi.
    let resources_file = deployer_web::gateway_config::resources_file_in(&cfg.infra_dir);
    let traefik_file = deployer_web::gateway_config::traefik_file_in(&cfg.infra_dir);
    let (gateway, gateway_problem) = if !resources_file.is_file() {
        let m = format!(
            "{} est absent du dépôt lu : le proxy de déploiement et la page Applications sont inactifs",
            resources_file.display()
        );
        tracing::warn!("{m}");
        (None, Some(m))
    } else {
        let started = async {
            let mut gcfg = GatewayConfig::from_env(&process_env, &resources_file, "0.0.0.0:8081")?;
            gcfg.state_dir = None;
            start_gateway(
                &gcfg,
                Arc::new(SqliteDeployStateStore::new(db.clone())),
                &traefik_file,
                Some(Arc::new(deployer_adapters::SqliteOperationStore::new(
                    db.clone(),
                ))),
            )
            .await
        }
        .await;
        match started {
            Ok(g) => (Some(g), None),
            Err(e) => {
                tracing::warn!(erreur = %e, "proxy de déploiement inactif");
                eprintln!("AVERTISSEMENT : proxy de déploiement inactif : {e}");
                (None, Some(e))
            }
        }
    };
    // Services des actions de l'interface : construits avant le répartiteur, qui en enregistre les pipelines.
    let confirmations =
        deployer_web::confirmations_api::build_service(&cfg.infra_dir, db.clone(), &process_env);
    let compliance = Arc::new(deployer_web::compliance_api::build(
        repo.clone(),
        coolify.clone(),
        db.clone(),
        Some(confirmations.clone()),
        &process_env,
    ));
    let depot = deployer_web::depot_api::build_service_with(repo.clone(), repo_sync, &process_env)
        .unwrap_or_else(|e| fail(&e));
    // Clients Keycloak (étapes 1 et 2 : lecture et liaison). Montés ici seulement : les pipelines sont enregistrées sur le répartiteur
    // de l'interface, d'audience « interface » ; l'écoute GitHub (8081) ne les lance jamais (voir tests/keycloak.rs).
    let keycloak = deployer_web::keycloak_api::build(
        &cfg.infra_dir,
        db.clone(),
        repo.clone(),
        deployer_web::backups_ui::process_env_arc(),
    )
    .unwrap_or_else(|e| fail(&e));
    tracing::info!(mode = ?keycloak.service.mode, "gestion des clients Keycloak montée");
    // Logos des clients Keycloak publiés vers S3 : désactivés (sans appel réseau ni tâche) tant que le S3 n'est pas configuré.
    let logos = deployer_web::logos_api::build(
        deployer_web::backups_ui::process_env_arc(),
        &cfg.infra_dir,
        db.clone(),
        keycloak.service.clone(),
    )
    .unwrap_or_else(|e| fail(&e));
    // Clusters redémarrables (spec CLUSTERS-REDEMARRAGE.md) : pipelines `cluster-*` de l'interface seulement, mode `lecture` par défaut.
    let clusters = deployer_web::cluster_api::build(
        &cfg.infra_dir,
        db.clone(),
        deployer_web::backups_ui::process_env_arc(),
        std::env::vars().collect(),
        cfg.operator_groups
            .iter()
            .chain(keycloak.policy.admin_groups.iter())
            .cloned()
            .collect(),
    )
    .unwrap_or_else(|e| fail(&e));
    tracing::info!(mode = ?clusters.service.config().mode, "redémarrage de clusters monté");
    // Répartiteur de tâches : toute action d'exécution est une pipeline enregistrée ici (voir `POST /api/tasks`).
    let mut pipelines = PipelineRegistry::default()
        .with(Arc::new(ConsistencyPipeline {
            repo: repo.clone(),
            coolify: coolify.clone(),
        }))
        .with(Arc::new(task_pipelines::DepotSyncPipeline {
            depot: depot.clone(),
        }))
        .with(Arc::new(task_pipelines::ConfirmationsPrPipeline {
            service: confirmations.clone(),
        }))
        .with(Arc::new(task_pipelines::CompliancePrPipeline {
            service: compliance.tracking.clone(),
        }));
    pipelines = deployer_web::keycloak_api::register(pipelines, &keycloak);
    pipelines = deployer_web::cluster_api::register(pipelines, &clusters);
    // Définitions lues avant la première requête (validation des entrées, conflits déclarés).
    clusters.service.rafraichir().await;
    if let Some(ui) = &backups_ui {
        pipelines = pipelines
            .with(Arc::new(
                deployer_application::backups::overview::BackupsSyncPipeline { ui: ui.clone() },
            ))
            .with(Arc::new(
                deployer_application::backups::overview::BackupsReadPipeline { ui: ui.clone() },
            ));
    }
    // Images Docker : inventaire en cache, analyses Trivy par pipelines parent/enfants (spec IMAGES-DOCKER-EVOLUTION).
    let images = deployer_web::images_api::build(
        &process_env,
        deployer_web::backups_ui::process_env_arc(),
        repo.clone(),
        &cfg.infra_dir,
    )
    .unwrap_or_else(|e| fail(&e));
    pipelines = deployer_web::images_api::register(pipelines, &images.runtime);
    // Lecture des applications (page Applications) : toujours enregistrée ; sans `ressources.yaml` valide, elle dit pourquoi.
    pipelines = pipelines.with(Arc::new(
        deployer_application::deploy::ReadApplicationsPipeline {
            service: gateway.as_ref().map(|g| g.service.clone()),
            problem: gateway_problem.clone(),
            coolify_urls: deployer_web::run_links::RunLinks::from_env(&process_env)
                .coolify
                .into_iter()
                .collect(),
        },
    ));
    if let Some(g) = &gateway {
        use deployer_application::deploy::github_pipelines as gh;
        // Une seule pipeline de déploiement (`deploiement`) : lancée par la page Applications (session) ou par un workflow GitHub (jeton OIDC).
        pipelines = pipelines
            .with(Arc::new(deployer_application::deploy::UnlockPipeline {
                service: g.service.clone(),
            }))
            .with(Arc::new(gh::DeployPipeline::new(g.service.clone())))
            .with(Arc::new(gh::RollbackPipeline::new(g.service.clone())));
        if let Some(b) = &g.backups {
            pipelines = pipelines.with(Arc::new(gh::BackupsPlanPipeline::new(
                g.service.clone(),
                b.clone(),
            )));
        }
        if let Some(t) = &g.traefik {
            pipelines = pipelines
                .with(Arc::new(gh::TraefikSyncPipeline::new(
                    g.service.clone(),
                    t.clone(),
                )))
                .with(Arc::new(gh::TraefikRestorePipeline::new(
                    g.service.clone(),
                    t.clone(),
                )))
                .with(Arc::new(gh::TraefikProxyPipeline::new(
                    g.service.clone(),
                    t.clone(),
                )));
        }
        if let Some(c) = &g.crons {
            pipelines = pipelines.with(Arc::new(gh::CronsPipeline::new(
                g.service.clone(),
                c.clone(),
            )));
        }
    }
    let runs = RunService::new(pipelines, store, Arc::new(SystemClock));
    // Analyse périodique des images : coupée en mode local (`DEPLOYER_AUTH_DEV=1`), où chaque redémarrage la relancerait ; le bouton
    // « Actualiser » reste disponible. `DEPLOYER_DOCKER_IMAGES_AUTO=1` la rétablit.
    let auto_images =
        !cfg.auth_dev || std::env::var("DEPLOYER_DOCKER_IMAGES_AUTO").as_deref() == Ok("1");
    if !auto_images {
        tracing::info!("analyse périodique des images Docker désactivée en mode local (DEPLOYER_DOCKER_IMAGES_AUTO=1 pour l'activer)");
    }
    deployer_web::images_api::start(&images.runtime, runs.clone(), auto_images);
    deployer_web::logos_api::start(logos.clone(), !cfg.auth_dev);
    clusters.service.observer_taches(&runs);
    clusters.service.demarrer_lectures();
    let gateway_runs = runs.clone();
    let shutdown_runs = runs.clone();
    // Reprise au démarrage : un redéploiement du deployer par lui-même a laissé un point de reprise ; les verrous de déploiement dont la
    // tâche a disparu avec l'arrêt du service sont libérés. Le reste (tâches « en cours » sans point de reprise) est déjà passé à
    // « interrompue » par `open_storage`.
    match runs.resume_pending().await {
        Ok(points) => {
            if !points.is_empty() {
                tracing::warn!(
                    taches = points.len(),
                    "tâches reprises après le redémarrage du service"
                );
            }
            if let Some(g) = &gateway {
                let keep: Vec<String> = points.iter().map(|p| p.deployment_id.clone()).collect();
                let freed = g.service.release_orphans(
                    &keep,
                    "le service a redémarré : la tâche qui portait ce déploiement a été interrompue",
                );
                if !freed.is_empty() {
                    tracing::warn!(
                        deploiements = freed.len(),
                        "verrous de déploiement libérés au démarrage"
                    );
                }
            }
        }
        Err(e) => tracing::error!(erreur = %e, "reprise des tâches impossible"),
    }
    runs.spawn_snapshots(std::time::Duration::from_secs(20));
    let queries = QueryService::new(repo.clone(), runs.clone());
    // Minuteur de secours : soumet la tâche de synchronisation au répartiteur (disponible seulement ici).
    if deployer_web::depot_api::spawn_fallback_timer(depot.clone(), runs.clone(), &process_env)
        .unwrap_or_else(|e| fail(&e))
    {
        tracing::info!("dépôt : minuteur de secours actif");
    }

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
                picture: None,
                groups: cfg.operator_groups.clone(),
            })
        }
    };
    let perimetres = deployer_web::access::access_model(&process_env)
        .is_ok_and(|m| m == deployer_web::AccessModel::Perimetres);
    let sync_only = !perimetres && deployer_web::access_boot::sync_only(&process_env);
    if perimetres || sync_only {
        deployer_web::access_boot::start(&process_env, sync_only);
    }
    let access_admin = if deployer_web::access::access_model(&process_env)
        .is_ok_and(|m| m == deployer_web::AccessModel::Perimetres)
    {
        deployer_web::access_boot::admin(&process_env).ok()
    } else {
        None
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
        sessions: if cfg.oidc.is_some() {
            Sessions::with_diagnostic(cfg.step_up_acr.clone(), cfg.step_up_ttl)
        } else {
            Sessions::default()
        }
        .with_model(deployer_web::access::access_model(&process_env).unwrap_or_else(|e| fail(&e))),
        secure_cookies: cfg.secure_cookies,
        version: cfg.version.clone(),
        web_dist: cfg.web_dist.clone(),
        operations: Default::default(),
    };
    state.operations.backups = backups_ui;
    state.operations.repo_root = Some(cfg.infra_dir.clone());
    state.operations.access_admin = access_admin;
    state.operations.links = Some(Arc::new(deployer_web::run_links::RunLinks::from_env(
        &process_env,
    )));
    state.operations.reader = Some(Arc::new(deployer_adapters::SqliteOperationStore::new(
        db.clone(),
    )));
    // Proxy de déploiement GitHub : voir plus haut ; son routeur est servi sur son propre port (DEPLOY_LISTEN, 8081 par défaut)
    // car il est exposé à GitHub alors que l'interface reste derrière le VPN.
    if let Some(g) = gateway {
        let (gl, service, views) = (g.listener, g.service, g.views);
        let gapp = gateway_router(GatewayState {
            service: service.clone(),
            runs: gateway_runs,
            version: version(),
        });
        state.operations.adopt_gateway_views(views);
        state.operations.deployments = Some(service);
        tokio::spawn(async move {
            if let Err(e) = axum::serve(gl, gapp).await {
                tracing::error!(error = %e, "proxy de déploiement arrêté");
            }
        });
    }
    state.operations.images = Some(images.runtime.service.clone());
    if let Some(deployments) = state.operations.deployments.clone() {
        images.deployments.set(deployments);
    }
    state.operations.logos = Some(logos);
    state.operations.keycloak = Some(keycloak);
    state.operations.clusters = Some(clusters);
    state.operations.confirmations = Some(confirmations);
    state.operations.compliance = Some(compliance);
    state.operations.depot = Some(depot);
    let listener = tokio::net::TcpListener::bind(&cfg.listen)
        .await
        .expect("écoute");
    tracing::info!(listen = %cfg.listen, version = %cfg.version, "deployer démarré");
    axum::serve(listener, router(state))
        .with_graceful_shutdown(async move {
            wait_for_stop().await;
            // Arrêt propre : les tâches en cours passent à « interrompue » avec leur cause (sauf celles qui attendent leur reprise).
            let n = shutdown_runs
                .interrupt_running(
                    "arrêt du service demandé (SIGTERM ou Ctrl-C) pendant l'exécution",
                )
                .await;
            if n > 0 {
                tracing::warn!(taches = n, "tâches interrompues par l'arrêt du service");
            }
        })
        .await
        .expect("serveur");
}

/// Attend SIGTERM (arrêt de Docker/Coolify) ou Ctrl-C.
async fn wait_for_stop() {
    #[cfg(unix)]
    {
        use tokio::signal::unix::{signal, SignalKind};
        if let Ok(mut term) = signal(SignalKind::terminate()) {
            tokio::select! {
                _ = term.recv() => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            return;
        }
    }
    let _ = tokio::signal::ctrl_c().await;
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
