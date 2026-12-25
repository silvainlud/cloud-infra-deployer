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

# Clone de cloud-infra lu en direct en local (aucun git, aucune synchronisation). Résolution :
#   1. `make rust-run CLOUD_INFRA_DIR=/chemin/absolu` (ligne de commande) ;
#   2. la variable d'environnement, seulement si elle désigne un vrai clone (diagrammes/reseau.yaml) : un `CLOUD_INFRA_DIR=/cloud-infra`
#      exporté pour le devcontainer ne casse donc pas un lancement hors conteneur ;
#   3. sinon le dossier voisin ../cloud-infra.
_INFRA_VOISIN := $(abspath $(CURDIR)/../cloud-infra)
ifeq ($(origin CLOUD_INFRA_DIR),command line)
_INFRA := $(abspath $(CLOUD_INFRA_DIR))
else ifneq ($(and $(CLOUD_INFRA_DIR),$(wildcard $(abspath $(CLOUD_INFRA_DIR))/diagrammes/reseau.yaml)),)
_INFRA := $(abspath $(CLOUD_INFRA_DIR))
else
_INFRA := $(_INFRA_VOISIN)
endif
override CLOUD_INFRA_DIR := $(_INFRA)

# Fichiers de la stack unique du deployer dans le clone ; absents, le proxy de déploiement / la synchro Traefik restent désactivés.
_CFG := $(CLOUD_INFRA_DIR)/src/project/deployer/config
_RESSOURCES := $(wildcard $(_CFG)/ressources.yaml)
_TRAEFIK := $(wildcard $(_CFG)/traefik.yaml)

# En local, .env.local ne doit pas déclencher la synchro git ni pointer des fichiers d'un autre dossier : on pose des valeurs vides
# (une variable d'environnement, même vide, l'emporte sur .env.local). Pour tester le mode serveur : `make rust-run SYNC=1`
# (l'environnement et .env.local s'appliquent alors tels quels : DEPLOYER_REPO_GIT_URL, CLOUD_INFRA_DIR = dossier de travail…).
# SYNC s'active tout seul quand .env.local définit DEPLOYER_REPO_GIT_URL (ligne non commentée et non vide) ; `make rust-run LIVE=1` force la lecture directe.
ifndef LIVE
ifneq ($(shell grep -Es '^[[:space:]]*DEPLOYER_REPO_GIT_URL=[^[:space:]#]' .env.local 2>/dev/null),)
SYNC := 1
endif
endif
ifdef SYNC
# En mode synchro, CLOUD_INFRA_DIR est le dossier de travail défini par .env.local : on l'impose, car une variable déjà exportée par le shell
# (ex. CLOUD_INFRA_DIR=/cloud-infra du devcontainer) l'emporterait sur .env.local et ferait lire un autre dépôt.
_ENVLOCAL_DIR := $(shell sed -n 's/^[[:space:]]*CLOUD_INFRA_DIR=//p' .env.local 2>/dev/null | tail -n 1)
_SYNC_CFG := $(_ENVLOCAL_DIR)/current/src/project/deployer/config
# Les fichiers de config sont lus dans le clone synchronisé ; absents (premier lancement, ou pas encore poussés sur la branche suivie),
# le proxy de déploiement / la synchro Traefik sont coupés au lieu de refuser de démarrer.
_LOCAL_ENV := $(if $(_ENVLOCAL_DIR),CLOUD_INFRA_DIR='$(_ENVLOCAL_DIR)' \
	DEPLOY_RESSOURCES_FILE='$(wildcard $(_SYNC_CFG)/ressources.yaml)' DEPLOY_TRAEFIK_FILE='$(wildcard $(_SYNC_CFG)/traefik.yaml)')
else
_LOCAL_ENV := CLOUD_INFRA_DIR='$(CLOUD_INFRA_DIR)' DEPLOYER_REPO_GIT_URL= DEPLOYER_REPO_GIT_TOKEN= \
	DEPLOY_RESSOURCES_FILE='$(_RESSOURCES)' DEPLOY_TRAEFIK_FILE='$(_TRAEFIK)'
endif

rust-run: ## Lance l'API en local (mode DEV, sans authentification, port 8080) ; mode serveur (clone git) automatique si .env.local définit DEPLOYER_REPO_GIT_URL, LIVE=1 pour l'éviter
ifndef SYNC
	@test -f '$(CLOUD_INFRA_DIR)/diagrammes/reseau.yaml' || { \
	  echo "cloud-infra introuvable : $(CLOUD_INFRA_DIR)/diagrammes/reseau.yaml est absent."; \
	  echo "Cloner cloud-infra à côté de ce dépôt (../cloud-infra) ou : make rust-run CLOUD_INFRA_DIR=/chemin/absolu/cloud-infra"; \
	  exit 1; }
	@echo "cloud-infra lu en direct : $(CLOUD_INFRA_DIR)"
	@echo "proxy de déploiement : $(if $(_RESSOURCES),$(_RESSOURCES),désactivé (ressources.yaml absent de $(_CFG)))"
endif
	cd rust && DEPLOYER_AUTH_DEV=1 $(_LOCAL_ENV) DEPLOYER_DATA_DIR=/tmp/deployer-data \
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
