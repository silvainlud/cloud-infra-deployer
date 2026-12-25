.DEFAULT_GOAL := help
.PHONY: help check legacy-test vet test bats lint dev run \
	rust-fmt rust-lint rust-test rust-build rust-run web-install web-build web-dev docker

help: ## Liste les cibles
	@grep -E '^[a-zA-Z_-]+:.*?## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "} {printf "  \033[36m%-14s\033[0m %s\n", $$1, $$2}'

check: rust-fmt rust-lint rust-test web-build ## Vérifications du nouveau code (Rust + web)

# --- ancien code Go et scripts de l'action (conservé) ---
legacy-test: vet test bats lint ## Go (vet, test), bats et shellcheck

vet:
	cd legacy-go && go vet ./...

test:
	cd legacy-go && go test ./...

bats:
	tests/lancer.sh

lint:
	shellcheck -x -S warning scripts/*.sh tests/lancer.sh

# --- Rust (rust/) ---
rust-fmt: ## cargo fmt --check
	cd rust && cargo fmt --all --check

rust-lint: ## cargo clippy, avertissements refusés
	cd rust && cargo clippy --workspace --all-targets -- -D warnings

rust-test: ## cargo test
	cd rust && cargo test --workspace

rust-build: ## Binaire release deployer-web
	cd rust && cargo build --release -p deployer-web

# Chemin absolu du clone de cloud-infra : l'environnement (devcontainer : /cloud-infra) l'emporte,
# un chemin relatif est résolu depuis la racine du dépôt, sinon le dossier voisin ../cloud-infra.
override CLOUD_INFRA_DIR := $(abspath $(or $(CLOUD_INFRA_DIR),$(CURDIR)/../cloud-infra))

rust-run: ## Lance l'API en local (mode DEV, sans authentification, port 8080)
	@test -f '$(CLOUD_INFRA_DIR)/diagrammes/reseau.yaml' || { \
	  echo "cloud-infra introuvable : $(CLOUD_INFRA_DIR)/diagrammes/reseau.yaml est absent."; \
	  echo "Devcontainer : reconstruire le conteneur (montage /cloud-infra) ; sinon : make rust-run CLOUD_INFRA_DIR=/chemin/absolu/cloud-infra"; \
	  exit 1; }
	cd rust && DEPLOYER_AUTH_DEV=1 CLOUD_INFRA_DIR='$(CLOUD_INFRA_DIR)' DEPLOYER_DATA_DIR=/tmp/deployer-data \
	DEPLOYER_WEB_DIST=../web/dist DEPLOYER_LISTEN=127.0.0.1:8080 cargo run -p deployer-web

# --- Front (web/) ---
web-install: ## npm ci
	cd web && npm ci

web-build: ## Build du front (dist/)
	cd web && npm run build

web-dev: ## Serveur vite (port 5173, proxy vers 8080)
	cd web && npm run dev

docker: ## Image de développement
	docker build -f deploy/Dockerfile -t cloud-infra-deployer:dev .

# --- essai local : faux Coolify + faux OIDC (terminal 1), proxy (terminal 2) ---
RESSOURCES ?= $(CURDIR)/legacy-go/internal/config/testdata/cloud-infra-pilote.yaml
.PHONY: dev run
dev:
	cd legacy-go && go run ./cmd/dev $(RESSOURCES) /tmp/deploy-dev.jeton

run:
	mkdir -p /tmp/deploy-dev-etat
	DEPLOY_RESSOURCES_FILE=$(RESSOURCES) DEPLOY_STATE_DIR=/tmp/deploy-dev-etat DEPLOY_LISTEN=127.0.0.1:8080 \
	DEPLOY_OWNER_ID=37145433 DEPLOY_OIDC_ISSUER=http://127.0.0.1:18082 DEPLOY_OIDC_JWKS_URL=http://127.0.0.1:18082/jwks \
	COOLIFY_PROJECT_URL=http://127.0.0.1:18081 COOLIFY_PROJECT_TOKEN=dev-token \
	cd legacy-go && go run ./cmd/deploy-gateway serve
