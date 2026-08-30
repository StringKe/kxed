#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

image="${KXED_IMAGE:-kxed-full-backend:local}"
app_container=""
proxy_container=""

require_command() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "FAIL: required command not found: $1" >&2
    exit 1
  fi
}

remove_container() {
  local container="$1"
  if [[ -n "$container" ]] && docker container inspect "$container" >/dev/null 2>&1; then
    docker container rm --force "$container" >/dev/null
  fi
}

cleanup() {
  remove_container "$proxy_container"
  remove_container "$app_container"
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

stop_topology() {
  docker stop --time 10 "$proxy_container" >/dev/null
  docker stop --time 20 "$app_container" >/dev/null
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
    --env-file deploy/ec2/kxed-nginx.env \
    --read-only \
    --cap-drop ALL \
    --security-opt no-new-privileges \
    --publish 127.0.0.1::80/tcp \
    --publish 127.0.0.1::9443/tcp \
    --publish 127.0.0.1::9444/udp \
    "$image" >/dev/null
  docker run --detach \
    --name "$proxy_container" \
    --network "container:$app_container" \
    --volume "$repo_root/deploy/ec2/nginx/nginx.conf:/etc/nginx/nginx.conf:ro" \
    nginx:1.29.1-alpine >/dev/null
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
    --env-file deploy/ec2/kxed-caddy.env \
    --read-only \
    --cap-drop ALL \
    --security-opt no-new-privileges \
    --publish 127.0.0.1::80/tcp \
    --publish 127.0.0.1::9443/tcp \
    --publish 127.0.0.1::9444/udp \
    "$image" >/dev/null
  docker run --detach \
    --name "$proxy_container" \
    --network "container:$app_container" \
    --env-file deploy/ec2/caddy/caddy.env \
    --volume "$repo_root/deploy/ec2/caddy/Caddyfile:/etc/caddy/Caddyfile:ro" \
    caddy:2.10.2-alpine >/dev/null
  wait_for_proxy
  run_protocol_smoke localhost
  stop_topology
  echo "PASS: stock Caddy carried HTTP and WebSocket while direct TCP and UDP stayed available"
}

require_command docker
require_command cargo

run_nginx
run_caddy
