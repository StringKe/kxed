#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

image="${KXED_IMAGE:-kxed-full-backend:local}"
caddy_image="caddy:2.10.2-alpine@sha256:4c6e91c6ed0e2fa03efd5b44747b625fec79bc9cd06ac5235a779726618e530d"
nginx_image="nginx:1.29.1-alpine@sha256:42a516af16b852e33b7682d5ef8acbd5d13fe08fecadc7ed98605ba5e3b26ab8"
app_container=""
proxy_container=""
key_dir="$(mktemp -d)"
jwt_key_file="$key_dir/access_jwt_key"
access_config="$key_dir/access.toml"

require_command() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "FAIL: required command not found: $1" >&2
    exit 1
  fi
}

remove_container() {
  local container="$1"
  if [[ -n "$container" ]] && docker container inspect "$container" >/dev/null 2>&1; then
    docker container rm --force --volumes "$container" >/dev/null
  fi
}

cleanup() {
  remove_container "$proxy_container"
  remove_container "$app_container"
  rm -rf "$key_dir"
}
trap cleanup EXIT

published_port() {
  local container_port="$1"
  local protocol="$2"
  local address
  address="$(docker port "$app_container" "$container_port/$protocol" | head -n 1)"
  if [[ -z "$address" ]]; then
    echo "FAIL: proxy topology did not publish $container_port/$protocol" >&2
    exit 1
  fi
  printf '%s\n' "${address##*:}"
}

wait_for_proxy() {
  local attempts=40
  local state
  for ((attempt = 1; attempt <= attempts; attempt += 1)); do
    state="$(docker container inspect --format '{{.State.Status}}' "$proxy_container")"
    if [[ "$state" == "running" ]]; then
      return
    fi
    if [[ "$state" == "exited" || "$state" == "dead" ]]; then
      docker logs "$proxy_container" >&2
      echo "FAIL: proxy container stopped during startup" >&2
      exit 1
    fi
    sleep 0.25
  done
  docker logs "$proxy_container" >&2
  echo "FAIL: proxy container did not start" >&2
  exit 1
}

wait_for_application() {
  local readiness_port="${1:-8080}"
  for ((attempt = 1; attempt <= 40; attempt += 1)); do
    if docker exec "$app_container" curl --fail --silent "http://127.0.0.1:$readiness_port/readyz" >/dev/null 2>&1; then
      return
    fi
    if [[ "$(docker container inspect --format '{{.State.Running}}' "$app_container")" != "true" ]]; then
      break
    fi
    sleep 0.25
  done
  docker logs "$app_container" >&2
  echo "FAIL: proxied application did not become ready" >&2
  exit 1
}

stop_topology() {
  docker stop --time 20 "$proxy_container" >/dev/null
  docker stop --time 20 "$app_container" >/dev/null
  proxy_exit="$(docker container inspect --format '{{.State.ExitCode}}' "$proxy_container")"
  if [[ "$proxy_exit" != "0" ]]; then
    docker logs "$proxy_container" >&2
    echo "FAIL: proxy returned exit code $proxy_exit on shutdown" >&2
    exit 1
  fi
  app_exit="$(docker container inspect --format '{{.State.ExitCode}}' "$app_container")"
  if [[ "$app_exit" != "0" ]]; then
    docker logs "$app_container" >&2
    echo "FAIL: proxied application returned exit code $app_exit on SIGTERM" >&2
    exit 1
  fi
  remove_container "$proxy_container"
  remove_container "$app_container"
  proxy_container=""
  app_container=""
}

run_protocol_smoke() {
  local http_host="$1"
  cargo xtask protocol-smoke \
    --jwt-key-file "$jwt_key_file" \
    --http-host "$http_host" \
    --public-metrics-denied \
    --http-port "$(published_port 80 tcp)" \
    --tcp-port "$(published_port 9443 tcp)" \
    --udp-port "$(published_port 9444 udp)"
}

run_nginx() {
  app_container="kxed-ec2-nginx-app-$$"
  proxy_container="kxed-ec2-nginx-proxy-$$"
  docker run --detach \
    --name "$app_container" \
    --env-file deploy/ec2/kxed-n1-nginx.env \
    --read-only \
    --volume /var/lib/kxed \
    --volume "$repo_root/examples/full-backend/config:/etc/kxed/config:ro" \
    --volume "$repo_root/deploy/ec2/tasks-local.toml:/etc/kxed/config/tasks.toml:ro" \
    --volume "$access_config:/etc/kxed/config/access.toml:ro" \
    --env KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64 \
    --cap-drop ALL \
    --security-opt no-new-privileges \
    --publish 127.0.0.1::80/tcp \
    --publish 127.0.0.1::9443/tcp \
    --publish 127.0.0.1::9444/udp \
    "$image" >/dev/null
  wait_for_application
  docker run --detach \
    --name "$proxy_container" \
    --network "container:$app_container" \
    --volume "$repo_root/deploy/ec2/nginx/nginx.conf:/etc/nginx/nginx.conf:ro" \
    "$nginx_image" >/dev/null
  wait_for_proxy
  run_protocol_smoke 127.0.0.1
  stop_topology
  echo "PASS: NGINX carried HTTP, WebSocket, TCP and UDP without listener conflicts"
}

run_caddy() {
  app_container="kxed-ec2-caddy-app-$$"
  proxy_container="kxed-ec2-caddy-proxy-$$"
  docker run --detach \
    --name "$app_container" \
    --env-file deploy/ec2/kxed-n1-caddy.env \
    --read-only \
    --volume /var/lib/kxed \
    --volume "$repo_root/examples/full-backend/config:/etc/kxed/config:ro" \
    --volume "$repo_root/deploy/ec2/tasks-local.toml:/etc/kxed/config/tasks.toml:ro" \
    --volume "$access_config:/etc/kxed/config/access.toml:ro" \
    --env KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64 \
    --cap-drop ALL \
    --security-opt no-new-privileges \
    --publish 127.0.0.1::80/tcp \
    --publish 127.0.0.1::9443/tcp \
    --publish 127.0.0.1::9444/udp \
    "$image" >/dev/null
  wait_for_application
  docker run --detach \
    --name "$proxy_container" \
    --network "container:$app_container" \
    --env-file deploy/ec2/caddy/caddy.env \
    --volume "$repo_root/deploy/ec2/caddy/Caddyfile:/etc/caddy/Caddyfile:ro" \
    "$caddy_image" >/dev/null
  wait_for_proxy
  run_protocol_smoke localhost
  stop_topology
  echo "PASS: stock Caddy carried HTTP and WebSocket while direct TCP and UDP stayed available"
}

start_split_public() {
  local preset="$1"
  app_container="kxed-ec2-split-app-$$"
  docker run --detach \
    --name "$app_container" \
    --env-file "deploy/ec2/$preset" \
    --env KXED__FABRIC__CLUSTER__BIND=127.0.0.1:7900 \
    --env KXED__FABRIC__GOSSIP__BIND=127.0.0.1:7901 \
    --env KXED__FABRIC__CLUSTER__ADVERTISE=127.0.0.1:7900 \
    --env KXED__FABRIC__GOSSIP__ADVERTISE=127.0.0.1:7901 \
    --env KXED__FABRIC__SEEDS= \
    --env KXED__FABRIC__PLACEMENT__QUORUM=1 \
    --read-only \
    --volume /var/lib/kxed \
    --volume "$repo_root/examples/full-backend/config:/etc/kxed/config:ro" \
    --volume "$repo_root/deploy/ec2/tasks-local.toml:/etc/kxed/config/tasks.toml:ro" \
    --volume "$access_config:/etc/kxed/config/access.toml:ro" \
    --env KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64 \
    --cap-drop ALL \
    --security-opt no-new-privileges \
    --publish 127.0.0.1::80/tcp \
    "$image" >/dev/null
  wait_for_application 9090
}

# 拆分 public preset 的 8080 不提供 /readyz；target group 经 80 探测时必须读到 9090 的 readiness，业务流量也不能被代理判为不健康。
assert_split_public_proxy() {
  local host="$1"
  local port
  port="$(published_port 80 tcp)"
  for ((attempt = 1; attempt <= 40; attempt += 1)); do
    if curl --fail --silent --header "Host: $host" "http://127.0.0.1:$port/readyz" >/dev/null 2>&1 &&
      curl --fail --silent --header "Host: $host" "http://127.0.0.1:$port/" >/dev/null 2>&1; then
      stop_topology
      return
    fi
    sleep 0.5
  done
  docker logs "$proxy_container" >&2
  echo "FAIL: split public proxy did not serve readiness and business HTTP on port 80" >&2
  exit 1
}

run_split_public_nginx() {
  start_split_public kxed-public-nginx.env
  proxy_container="kxed-ec2-split-nginx-$$"
  docker run --detach \
    --name "$proxy_container" \
    --network "container:$app_container" \
    --volume "$repo_root/deploy/ec2/nginx/nginx.conf:/etc/nginx/nginx.conf:ro" \
    "$nginx_image" >/dev/null
  wait_for_proxy
  assert_split_public_proxy 127.0.0.1
  echo "PASS: NGINX exposed split public readiness from the management port"
}

run_split_public_caddy() {
  start_split_public kxed-public-caddy.env
  proxy_container="kxed-ec2-split-caddy-$$"
  docker run --detach \
    --name "$proxy_container" \
    --network "container:$app_container" \
    --env-file deploy/ec2/caddy/caddy-public.env \
    --volume "$repo_root/deploy/ec2/caddy/Caddyfile:/etc/caddy/Caddyfile:ro" \
    "$caddy_image" >/dev/null
  wait_for_proxy
  assert_split_public_proxy localhost
  echo "PASS: stock Caddy kept split public healthy and exposed readiness from the management port"
}

require_command docker
require_command cargo
require_command curl

# EC2 从配置目录读取签名密钥；测试容器挂载本轮随机生成的 access.toml，smoke 用同一把密钥签发 token。
head -c 48 /dev/urandom | base64 | tr -d '\n' >"$jwt_key_file"
printf 'jwt_key_base64 = "%s"\n' "$(cat "$jwt_key_file")" >"$access_config"
chmod 0644 "$access_config"
# 示例配置只在 local overlay 带 cookie 密钥；production 容器经环境收到本轮随机密钥，值不出现在 argv。
KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64="$(head -c 64 /dev/urandom | base64 | tr -d '\n')"
export KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64

run_nginx
run_caddy
run_split_public_nginx
run_split_public_caddy
