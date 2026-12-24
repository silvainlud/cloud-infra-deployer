#!/usr/bin/env bash
# Lance les tests bats (local : via Docker si bats n'est pas installé).
set -euo pipefail
cd "$(dirname "$0")/.."
if command -v bats >/dev/null; then exec bats tests; fi
exec docker run --rm -v "$PWD:/code" -w /code --entrypoint sh bats/bats:latest -c 'apk add -q --no-cache bash curl jq python3 git >/dev/null && bats tests'
