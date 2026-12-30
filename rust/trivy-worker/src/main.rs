//! Worker Trivy : API HTTP authentifiée qui analyse un SBOM ou une image identifiée par son digest.
//!
//! Variables : `TRIVY_WORKER_TOKEN` (obligatoire, 32 caractères au moins), `TRIVY_WORKER_LISTEN` (défaut `127.0.0.1:8090`),
//! `TRIVY_BIN`, `TRIVY_CACHE_DIR`, `TRIVY_WORKER_TIMEOUT` (durée, défaut `20m`), `TRIVY_WORKER_MAX_CONCURRENT` (défaut 2),
//! `TRIVY_WORKER_SBOM_TRUST` (`off` par défaut, ou `subject-digest`).

use trivy_worker::{router, Config};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(tracing_subscriber::EnvFilter::from_default_env())
        .json()
        .init();
    let config = match Config::from_env(&|k| std::env::var(k).ok()) {
        Ok(config) => config,
        Err(error) => {
            eprintln!("configuration invalide : {error}");
            std::process::exit(2);
        }
    };
    let listen = config.listen.clone();
    let listener = match tokio::net::TcpListener::bind(&listen).await {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("écoute sur {listen} impossible : {error}");
            std::process::exit(2);
        }
    };
    tracing::info!(listen = %listen, "worker Trivy démarré");
    if let Err(error) = axum::serve(listener, router(config)).await {
        eprintln!("arrêt du serveur : {error}");
        std::process::exit(1);
    }
}
