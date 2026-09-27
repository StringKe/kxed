#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
compose_root="$root/deploy/compose"

if ! docker compose version >/dev/null 2>&1; then
  echo "FAIL: Docker Compose v2 is required" >&2
  exit 1
fi

"$compose_root/full-stack/prepare-secrets.sh" >/dev/null
"$compose_root/split/prepare-secrets.sh" >/dev/null
cargo xtask compose-contract

image="${KXED_IMAGE:-kxed-full-backend:local}"
full_stack_file="$compose_root/full-stack/compose.yaml"
project="kxed-compose-validate-$$"
if docker image inspect "$image" >/dev/null 2>&1; then
  cleanup() {
    docker compose --project-name "$project" -f "$full_stack_file" \
      down --volumes --remove-orphans >/dev/null 2>&1 || true
  }
  trap cleanup EXIT
  # shellcheck disable=SC2016
  docker compose --project-name "$project" -f "$full_stack_file" \
    run --rm --no-deps --entrypoint /bin/sh app -ec '
      test "$(id -u)" = 10001
      for file in /etc/kxed/environments/production/database.toml /etc/kxed/environments/production/tasks.toml /etc/kxed/environments/production/redis.toml /etc/kxed/environments/production/session.toml /etc/kxed/environments/production/resources.toml /etc/kxed/environments/production/access.toml; do
        test -r "$file"
      done
    '
  cleanup
  trap - EXIT
  echo "PASS: full-stack mounted TOML config is readable by non-root UID 10001"
else
  echo "SKIP: full-stack secret readability requires local image $image"
fi
