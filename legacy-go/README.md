# legacy-go : ancien deployer en Go

Référence et production actuelle : l'image publiée par `release.yml` (`ghcr.io/silvainlud/cloud-infra-deployer`) est construite depuis ce
dossier. Il est retiré quand la bascule vers l'image Rust (`deploy/Dockerfile`, voir `docs/rust/BASCULE.md`) est validée.

- `cmd/`, `internal/` : code et tests Go (spécification de comportement du portage Rust, `docs/rust/PARITE.md`).
- `Dockerfile`, `Dockerfile.writer` : images Go ; contexte de build = ce dossier (`docker build -f legacy-go/Dockerfile legacy-go`).
- Les actions GitHub (`actions/crons`, `actions/sauvegardes`) lancent `go run` ici ; `scripts/` et `tests/` (bats) restent à la racine.
- Les tests Rust lisent les fixtures de `internal/*/testdata`.

Commandes : `make legacy-test` (depuis la racine) ou `go test ./...` ici.
