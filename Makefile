.PHONY: check test bats vet lint
check: vet test bats lint

vet:
	go vet ./...

test:
	go test ./...

bats:
	tests/lancer.sh

lint:
	shellcheck -x -S warning scripts/*.sh tests/lancer.sh

# --- essai local : faux Coolify + faux OIDC (terminal 1), proxy (terminal 2) ---
RESSOURCES ?= internal/config/testdata/cloud-infra-pilote.yaml
.PHONY: dev run
dev:
	go run ./cmd/dev $(RESSOURCES) /tmp/deploy-dev.jeton

run:
	mkdir -p /tmp/deploy-dev-etat
	DEPLOY_RESSOURCES_FILE=$(RESSOURCES) DEPLOY_STATE_DIR=/tmp/deploy-dev-etat DEPLOY_LISTEN=127.0.0.1:8080 \
	DEPLOY_OWNER_ID=37145433 DEPLOY_OIDC_ISSUER=http://127.0.0.1:18082 DEPLOY_OIDC_JWKS_URL=http://127.0.0.1:18082/jwks \
	COOLIFY_PROJECT_URL=http://127.0.0.1:18081 COOLIFY_PROJECT_TOKEN=dev-token \
	go run ./cmd/deploy-gateway serve
