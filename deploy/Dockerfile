# Service deployer (Rust) + interface web (React). Build : docker build -f deploy/Dockerfile -t cloud-infra-deployer .
FROM node:22-alpine AS web
WORKDIR /web
COPY web/package.json web/package-lock.json ./
RUN npm ci
COPY web/ ./
RUN npm run build

FROM rust:1-bookworm AS rust
WORKDIR /src
COPY rust/ ./
RUN cargo build --release -p deployer-web

FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends ca-certificates && rm -rf /var/lib/apt/lists/* \
 && useradd --system --uid 10001 deployer && mkdir /data && chown deployer /data
COPY --from=rust /src/target/release/deployer-web /usr/local/bin/deployer-web
COPY --from=web /web/dist /app/web
USER deployer
ENV DEPLOYER_WEB_DIST=/app/web DEPLOYER_DATA_DIR=/data DEPLOYER_DB_PATH=/data/deployer.db CLOUD_INFRA_DIR=/cloud-infra
# Base SQLite (runs, traces, état des déploiements) : volume à conserver et à sauvegarder (voir docs/rust/SQLITE-CLOUD-INFRA.md).
VOLUME /data
EXPOSE 8080
HEALTHCHECK CMD ["/usr/local/bin/deployer-web", "--healthcheck"]
ENTRYPOINT ["/usr/local/bin/deployer-web"]
