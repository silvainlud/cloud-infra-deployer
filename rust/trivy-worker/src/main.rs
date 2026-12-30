//! Worker Trivy : API HTTP authentifiée qui analyse un SBOM ou une image identifiée par son digest.
//!
//! Variables : `TRIVY_WORKER_TOKEN` (obligatoire, 32 caractères au moins), `TRIVY_WORKER_LISTEN` (défaut `127.0.0.1:8090`),
//! `TRIVY_BIN`, `TRIVY_CACHE_DIR`, `TRIVY_WORKER_TIMEOUT` (durée, défaut `20m`), `TRIVY_WORKER_MAX_CONCURRENT` (défaut 2),
//! `TRIVY_WORKER_SBOM_TRUST` (`off` par défaut, ou `subject-digest`).

use trivy_worker::{router, Config};

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        // Niveau `info` par défaut (RUST_LOG l'ajuste, par exemple `debug` pour voir les commandes Trivy).
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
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
    tracing::info!(configuration = %config.summary(), "worker Trivy démarré");
    match tokio::process::Command::new(&config.trivy_bin)
        .arg("--version")
        .output()
        .await
    {
        Ok(out) if out.status.success() => {
            tracing::info!(version = %String::from_utf8_lossy(&out.stdout).lines().next().unwrap_or(""), "Trivy disponible")
        }
        Ok(out) => tracing::warn!(statut = %out.status, "Trivy répond avec une erreur à --version"),
        Err(e) => tracing::error!(erreur = %e, "Trivy introuvable : les analyses échoueront"),
    }
    if let Err(error) = axum::serve(listener, router(config)).await {
        eprintln!("arrêt du serveur : {error}");
        std::process::exit(1);
    }
}
