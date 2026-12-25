//! Composition root : assemble les adaptateurs derrière les ports et démarre le serveur.

use deployer_adapters::oidc::OidcClient;
use deployer_adapters::{FsInfraRepo, FsRunStore, HttpCoolify};
use deployer_application::{
    ConsistencyPipeline, PipelineRegistry, QueryService, RunService, SystemClock,
};
use deployer_domain::{Identity, Policy};
use deployer_web::config::infra_dir_problem;
use deployer_web::{router, AppState, AuthMode, Config, Sessions};
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() {
    if std::env::args().any(|a| a == "--healthcheck") {
        std::process::exit(healthcheck().await);
    }
    tracing_subscriber::fmt()
        .json()
        .with_env_filter(EnvFilter::try_from_default_env().unwrap_or_else(|_| "info".into()))
        .init();
    let cfg = match Config::from_env() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("configuration invalide : {e}");
            std::process::exit(2);
        }
    };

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
    let store = Arc::new(FsRunStore::new(cfg.data_dir.join("runs")).expect("dossier de données"));
    let pipelines = PipelineRegistry::default().with(Arc::new(ConsistencyPipeline {
        repo: repo.clone(),
        coolify,
    }));
    let runs = RunService::new(pipelines, store, Arc::new(SystemClock));
    let queries = QueryService::new(repo, runs.clone());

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
    let state = AppState {
        runs,
        queries,
        auth,
        policy: Policy {
            viewer_groups: cfg.viewer_groups.clone(),
            operator_groups: cfg.operator_groups.clone(),
        },
        sessions: Sessions::default(),
        secure_cookies: cfg.secure_cookies,
        version: cfg.version.clone(),
        web_dist: cfg.web_dist.clone(),
    };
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
