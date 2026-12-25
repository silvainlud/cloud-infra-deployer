# Service deployer (Rust) : interface web, API et proxy de déploiement GitHub dans une seule image.
# Build : docker build -f deploy/Dockerfile --build-arg VERSION=1.2.3 -t cloud-infra-deployer .
FROM node:22-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS rust
WORKDIR /src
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
# 8080 : interface web et API (derrière le VPN) ; 8081 : proxy de déploiement /v1/* (exposé à GitHub, actif si
# DEPLOY_RESSOURCES_FILE est défini ; DEPLOY_LISTEN le déplace), avec /v1/sauvegardes, /v1/traefik et /v1/crons selon la configuration.
# DEPLOYER_MODE : ui (interface seule, 8080), gateway (proxy /v1/* seul, 8081) ou all (défaut, les deux). La sonde `sante` suit le mode :
# ui → DEPLOYER_LISTEN (8080) ; gateway → DEPLOY_LISTEN (8081) ; all → DEPLOY_LISTEN (8080 par défaut), comme avant.
EXPOSE 8080 8081
HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 CMD ["/usr/local/bin/deployer-web", "sante"]
ENTRYPOINT ["/usr/local/bin/deployer-web"]
CMD ["serve"]
