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
