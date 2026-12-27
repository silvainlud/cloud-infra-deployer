# Service deployer (Rust) : interface web, API et proxy de déploiement GitHub dans une seule image.
# Build : docker build -f deploy/Dockerfile --build-arg VERSION=1.2.3 -t cloud-infra-deployer .
FROM node:22-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
COPY docs /docs-source
RUN DOCS_SOURCE_DIR=/docs-source/utilisateurs npm run build

# Compilation en trois temps (cargo-chef) : les dépendances ne sont recompilées que si Cargo.toml / Cargo.lock changent, pas à chaque
# modification du code. Le cache de couches est conservé entre les exécutions CI (buildx, cache GitHub Actions).
FROM lukemathwalker/cargo-chef:latest-rust-1-bookworm AS chef
WORKDIR /src

FROM chef AS planner
COPY rust/ ./
RUN cargo chef prepare --recipe-path recipe.json

FROM chef AS rust
COPY --from=planner /src/recipe.json recipe.json
RUN cargo chef cook --release --locked -p deployer-web --recipe-path recipe.json
COPY rust/ ./
RUN cargo build --release --locked -p deployer-web

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates git && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 deployer && mkdir /data && chown deployer /data
COPY --from=rust /src/target/release/deployer-web /usr/local/bin/deployer-web
COPY --from=web /web/dist /app/web
USER deployer
ARG VERSION=dev
ENV DEPLOYER_VERSION=${VERSION} \
    DEPLOYER_WEB_DIST=/app/web \
    DEPLOYER_DATA_DIR=/data \
    DEPLOYER_DB_PATH=/data/deployer.db \
    DEPLOYER_LISTEN=0.0.0.0:8080 \
    CLOUD_INFRA_DIR=/cloud-infra
# Base SQLite (runs, traces, état des déploiements, opérations Traefik/crons/sauvegardes), verrou et historique du proxy Traefik :
# volume à conserver et à sauvegarder (voir docs/rust/SQLITE-CLOUD-INFRA.md). Un seul processus écrit dedans.
VOLUME /data
# 8080 : interface web et API (derrière le VPN) ; 8081 : tâches des workflows GitHub, /api/tasks par jeton OIDC (exposé à GitHub, actif si
# ressources.yaml existe dans le dépôt lu ; DEPLOY_LISTEN le déplace), avec les tâches sauvegardes, traefik et crons selon la configuration.
# Un seul mode de lancement (DEPLOYER_MODE n'existe plus) : la sonde `sante` suit DEPLOYER_LISTEN (8080).
EXPOSE 8080 8081
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/usr/local/bin/deployer-web", "sante"]
ENTRYPOINT ["/usr/local/bin/deployer-web"]
CMD ["serve"]
