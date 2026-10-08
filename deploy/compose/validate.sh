#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
compose_root="$root/deploy/compose"

minimum_compose="2.24.4"
if ! compose_version="$(docker compose version --short 2>/dev/null)"; then
  echo "FAIL: Docker Compose $minimum_compose or newer is required" >&2
  exit 1
fi
IFS=. read -r major minor patch <<<"${compose_version#v}"
patch="${patch%%[!0-9]*}"
if ((major < 2 || (major == 2 && (minor < 24 || (minor == 24 && ${patch:-0} < 4))))); then
  echo "FAIL: Docker Compose $compose_version is older than $minimum_compose, which the !override tag in deploy/README.md needs" >&2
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
      for file in /etc/kxed/environments/production/database.toml /etc/kxed/environments/production/tasks.toml /etc/kxed/environments/production/redis.toml /etc/kxed/environments/production/session.toml /etc/kxed/environments/production/access.toml; do
        test -r "$file"
      done
    '
  cleanup
  trap - EXIT
  echo "PASS: full-stack mounted TOML config is readable by non-root UID 10001"
else
  echo "SKIP: full-stack secret readability requires local image $image"
fi
