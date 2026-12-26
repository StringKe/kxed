#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
topology="${1:-}"
case "$topology" in
  n1|nginx|caddy|split|full-stack) ;;
  *)
    echo "usage: $0 {n1|nginx|caddy|split|full-stack}" >&2
    exit 2
    ;;
esac

files=(-f "$root/deploy/compose/$topology/compose.yaml")
if [[ "$topology" == "n1" ]]; then
  files+=(-f "$root/deploy/compose/n1/full-backend.yaml")
fi
project="kxed-smoke-${topology//[^a-z0-9]/}-$$"
http_port="${KXED_HTTP_PORT:-18080}"
tcp_port="${KXED_TCP_PORT:-19443}"
udp_port="${KXED_UDP_PORT:-19444}"
management_port="${KXED_MANAGEMENT_PORT:-19090}"
export KXED_HTTP_PORT="$http_port"
export KXED_TCP_PORT="$tcp_port"
export KXED_UDP_PORT="$udp_port"
export KXED_MANAGEMENT_PORT="$management_port"

compose() {
  docker compose --project-name "$project" "${files[@]}" "$@"
}

key_dir="$(mktemp -d)"
cleanup() {
  compose down --volumes --remove-orphans >/dev/null 2>&1 || true
  rm -rf "$key_dir"
}
trap cleanup EXIT

if [[ "$topology" == "full-stack" || "$topology" == "split" ]]; then
  "$root/deploy/compose/$topology/prepare-secrets.sh" >/dev/null
  jwt_key_file="$root/deploy/compose/$topology/secrets/jwt_secret"
else
  jwt_key_file="$key_dir/jwt_secret"
  head -c 48 /dev/urandom | base64 | tr -d '\n' >"$jwt_key_file"
  KXED__AUTH__JWT__SECRET="$(cat "$jwt_key_file")"
  KXED__APP__KEY="$(head -c 64 /dev/urandom | base64 | tr -d '\n')"
  export KXED__AUTH__JWT__SECRET KXED__APP__KEY
fi

# shellcheck source=tests/deploy/docker-hub.sh
source "$root/tests/deploy/docker-hub.sh"

# 第三方镜像都按 digest 固定，镜像源按 digest 返回同一份内容；本机 Docker Hub 拉取被拒时经 override 改从镜像源取，用户面的 compose.yaml 保持官方名。
mirrored_services() {
  local service="" line
  while IFS= read -r line; do
    if [[ "$line" =~ ^\ \ ([A-Za-z0-9_.-]+):$ ]]; then
      service="${BASH_REMATCH[1]}"
    elif [[ -n "$service" && "$line" =~ ^\ \ \ \ image:\ (.+@sha256:.+)$ ]]; then
      printf '  %s:\n    image: %s\n' "$service" "$(docker_hub_image "${BASH_REMATCH[1]}")"
    fi
  done < <(compose config)
}

if [[ -n "${KXED_SERVICES_REGISTRY:-}" ]]; then
  mirrored="$(mirrored_services)"
  if [[ -n "$mirrored" ]]; then
    printf 'services:\n%s\n' "$mirrored" >"$key_dir/mirror.yaml"
    files+=(-f "$key_dir/mirror.yaml")
  fi
fi

up_args=(up --detach --wait)
if [[ -n "${KXED_IMAGE:-}" ]]; then
  up_args+=(--no-build)
else
  up_args+=(--build)
fi
if ! compose "${up_args[@]}"; then
  compose ps --all >&2
  compose logs --no-color >&2
  exit 1
fi

app_service=app
cache_backend=process_local
redis_status=not_configured
if [[ "$topology" == "split" ]]; then
  app_service=public
elif [[ "$topology" == "full-stack" ]]; then
  cache_backend=shared
  redis_status=ready
fi

if [[ "$topology" == "full-stack" ]]; then
  compose exec --no-TTY --user 10001:10001 "$app_service" /bin/sh -eu -s <<'SCRIPT'
    for file in /etc/kxed/environments/production/database.toml /etc/kxed/environments/production/tasks.toml /etc/kxed/environments/production/redis.toml /etc/kxed/environments/production/session.toml /etc/kxed/environments/production/auth.toml /etc/kxed/environments/production/app.toml; do
      test -r "$file"
    done
SCRIPT
fi

compose exec --no-TTY --user 10001:10001 "$app_service" /bin/sh -eu -s -- \
  "$cache_backend" "$redis_status" <<'SCRIPT'
    cookie=/tmp/kxed-plugin-cookie
    # 代理拓扑的限流只按转发头取 key，绕过代理的直连请求要自带来源地址。
    first="$(curl --fail --silent --header 'X-Forwarded-For: 127.0.0.1' --cookie-jar "$cookie" http://127.0.0.1:8080/plugins)"
    second="$(curl --fail --silent --header 'X-Forwarded-For: 127.0.0.1' --cookie "$cookie" http://127.0.0.1:8080/plugins)"
    # cookie 名来自 image 基础层 session.toml，缺这一层时回落到框架默认名。
    grep -Fq "kxed_full_backend" "$cookie"
    printf "%s\n" "$first" | grep -Eq '"visits"[[:space:]]*:[[:space:]]*1[[:space:]]*[,}]'
    printf "%s\n" "$second" | grep -Eq '"visits"[[:space:]]*:[[:space:]]*2[[:space:]]*[,}]'
    printf "%s\n" "$second" | grep -Eq "\"backend\"[[:space:]]*:[[:space:]]*\"$1\""
    printf "%s\n" "$second" | grep -Eq '"cache"[[:space:]]*:[[:space:]]*"ready"'
    printf "%s\n" "$second" | grep -Eq '"database"[[:space:]]*:[[:space:]]*"ready"'
    printf "%s\n" "$second" | grep -Eq "\"redis\"[[:space:]]*:[[:space:]]*\"$2\""
SCRIPT

assert_nofile() {
  local service="$1"
  local limit
  limit="$(compose exec --no-TTY "$service" /bin/sh -c 'ulimit -n')"
  if ! [[ "$limit" =~ ^[0-9]+$ ]] || ((limit < 65536)); then
    echo "FAIL: $topology $service has nofile=$limit" >&2
    exit 1
  fi
}

assert_nofile "$app_service"
case "$topology" in
  nginx|full-stack) assert_nofile nginx ;;
  caddy) assert_nofile caddy ;;
  split) assert_nofile background ;;
esac
args=(
  --jwt-key-file "$jwt_key_file"
  --http-port "$http_port"
  --tcp-port "$tcp_port"
  --udp-port "$udp_port"
)
case "$topology" in
  nginx|caddy|full-stack) args+=(--public-metrics-denied) ;;
  n1|split) args+=(--management-port "$management_port") ;;
esac

run_protocol_smoke() {
  if ! cargo xtask protocol-smoke "${args[@]}"; then
    compose ps >&2
    compose logs --no-color >&2
    exit 1
  fi
}

container_ip() {
  docker container inspect --format '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$1"
}

# app 单独重建后换了 IP，未重启的入口仍要把它代理的协议转到新容器。
assert_proxy_follows_recreated_app() {
  local proxy="$1"
  local proxy_before proxy_after old_app new_app old_ip new_ip placeholder
  proxy_before="$(docker container inspect --format '{{.Id}} {{.State.StartedAt}}' "$(compose ps --quiet "$proxy")")"
  old_app="$(compose ps --quiet app)"
  old_ip="$(container_ip "$old_app")"
  compose stop --timeout 20 app
  compose rm --force app
  # 占位容器先拿走空出的地址，新 app 必然分到别的 IP。
  placeholder="$(compose run --detach --no-deps --entrypoint sleep app 600)"
  compose up --detach --wait --no-deps --no-build app
  docker container rm --force "$placeholder" >/dev/null
  new_app="$(compose ps --quiet app)"
  new_ip="$(container_ip "$new_app")"
  if [[ "$new_ip" == "$old_ip" ]]; then
    echo "FAIL: $topology recreated app kept IP $old_ip" >&2
    exit 1
  fi
  local deadline=$((SECONDS + 30))
  until curl --fail --silent --output /dev/null "http://127.0.0.1:$http_port/readyz"; do
    if ((SECONDS >= deadline)); then
      compose logs --no-color "$proxy" >&2
      echo "FAIL: $topology $proxy did not follow app from $old_ip to $new_ip" >&2
      exit 1
    fi
    sleep 1
  done
  run_protocol_smoke
  proxy_after="$(docker container inspect --format '{{.Id}} {{.State.StartedAt}}' "$(compose ps --quiet "$proxy")")"
  if [[ "$proxy_after" != "$proxy_before" ]]; then
    echo "FAIL: $topology $proxy was restarted while app was recreated" >&2
    exit 1
  fi
}

run_protocol_smoke
case "$topology" in
  nginx|full-stack) assert_proxy_follows_recreated_app nginx ;;
  caddy) assert_proxy_follows_recreated_app caddy ;;
esac

assert_clean_stop() {
  local service="$1"
  local container_id
  local exit_code
  compose stop --timeout 20 "$service"
  container_id="$(compose ps --all --quiet "$service")"
  exit_code="$(docker container inspect --format '{{.State.ExitCode}}' "$container_id")"
  if [[ "$exit_code" != "0" ]]; then
    compose logs --no-color "$service" >&2
    echo "FAIL: $topology $service exited with code $exit_code" >&2
    exit 1
  fi
}

case "$topology" in
  nginx|full-stack) assert_clean_stop nginx ;;
  caddy) assert_clean_stop caddy ;;
esac
assert_clean_stop "$app_service"
[[ "$topology" == "split" ]] && assert_clean_stop background

echo "PASS: $topology carried every public protocol and handled SIGTERM"
