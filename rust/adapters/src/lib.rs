//! Adaptateurs : implémentations concrètes des ports de la couche application.

pub mod backup_http;
pub mod clusters_fs;
pub mod confirm_fs;
pub mod controles_http;
pub mod coolify_cluster;
pub mod coolify_deployer;
pub mod coolify_envs;
pub mod coolify_http;
pub mod coolify_services;
pub mod crons_fs;
pub mod databasus_http;
pub mod depot_fs;
pub mod docker_registry;
pub mod fake_traefik;
pub mod git_clone_sync;
pub mod github_oidc;
pub mod github_pr;
pub mod healthchecks_http;
pub mod image_git;
pub mod journal_tracing;
pub mod keycloak_fs;
pub mod keycloak_groups_http;
pub mod keycloak_http;
pub mod keycloak_roles_http;
pub mod logo;
pub mod oidc;
pub mod redis_cache;
pub mod repo_fs;
pub mod repo_revision;
pub mod sqlite;
pub mod store_mem;
pub mod trivy_worker_http;
pub mod webhook_signature;
pub mod writer_fs;
pub mod zerobyte_http;

pub use confirm_fs::FsConfigSource;
pub use controles_http::HttpControles;
pub use coolify_cluster::HttpCoolifyCluster;
pub use coolify_deployer::HttpCoolifyDeployer;
pub use coolify_envs::CoolifyEnvs;
pub use coolify_http::HttpCoolify;
pub use databasus_http::HttpDatabasus;
pub use depot_fs::FsDepot;
pub use docker_registry::HttpDockerImageRegistry;
pub use fake_traefik::FakeTraefikCoolify;
pub use git_clone_sync::{GitCloneConfig, GitCloneSync, NoSync};
pub use github_oidc::{GithubOidcVerifier, HttpJwks};
pub use github_pr::GithubPullRequests;
pub use healthchecks_http::{HttpHealthchecks, HttpHealthchecksFactory};
pub use image_git::GitRepoAccess;
pub use journal_tracing::TracingJournal;
pub use keycloak_fs::FsKeycloakConfig;
pub use keycloak_groups_http::HttpGroupAdmin;
pub use keycloak_http::HttpKeycloak;
pub use keycloak_roles_http::{HttpRoleAdmin, RolesConfig};
pub use redis_cache::RedisImageCache;
pub use repo_fs::FsInfraRepo;
pub use sqlite::{
    import_json, SqliteDb, SqliteDeployStateStore, SqliteDraftStore, SqliteKcAudit, SqliteKcPlans,
    SqliteLinkDraftStore, SqliteOperationStore, SqliteRunStore,
};
pub use store_mem::MemRunStore;
pub use trivy_worker_http::HttpTrivyWorker;
pub use writer_fs::FsWriter;
pub use zerobyte_http::HttpZerobyte;
