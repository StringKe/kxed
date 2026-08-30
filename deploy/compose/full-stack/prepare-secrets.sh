#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
secret_dir="$root/secrets"
umask 077
mkdir -p "$secret_dir"

random_hex() {
  local bytes="$1"
  LC_ALL=C od -An -N "$bytes" -tx1 /dev/urandom | tr -d ' \n'
}

write_once() {
  local path="$1"
  local bytes="$2"
  if [[ ! -s "$path" ]]; then
    random_hex "$bytes" >"$path"
  fi
}

write_once "$secret_dir/postgres_password" 32
write_once "$secret_dir/redis_password" 32
write_once "$secret_dir/session_key" 64

postgres_password="$(tr -d '\r\n' <"$secret_dir/postgres_password")"
redis_password="$(tr -d '\r\n' <"$secret_dir/redis_password")"

session_key="$(tr -d '\r\n' <"$secret_dir/session_key")"

printf 'url = "postgres://kxed:%s@postgres:5432/kxed"\n' "$postgres_password" \
  >"$secret_dir/database.toml"
printf 'url = "redis://default:%s@redis:6379/0"\n' "$redis_password" \
  >"$secret_dir/redis.toml"
printf '[cookie]\nsecure = false\n[cookie.protection]\nmode = "private"\nkey_base64 = "%s"\n' "$session_key" \
  >"$secret_dir/session.toml"
printf 'mode = "external"\n' >"$secret_dir/resources.toml"

echo "PASS: local Compose secrets and typed kxed config files are present"
