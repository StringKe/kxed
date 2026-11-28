#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

image="${KXED_IMAGE:-kxed-full-backend:local}"
container="kxed-full-backend-smoke-$$"
key_dir="$(mktemp -d)"
jwt_key_file="$key_dir/jwt_secret"
staging_dir="$key_dir/staging"

require_command() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "FAIL: required command not found: $1" >&2
    exit 1
  fi
}

remove_container() {
  if docker container inspect "$container" >/dev/null 2>&1; then
    docker container rm --force --volumes "$container" >/dev/null
  fi
}

cleanup() {
  remove_container
  rm -rf "$key_dir"
}
trap cleanup EXIT

published_port() {
  local container_port="$1"
  local protocol="$2"
  local address
  address="$(docker port "$container" "$container_port/$protocol" | head -n 1)"
  if [[ -z "$address" ]]; then
    echo "FAIL: container did not publish $container_port/$protocol" >&2
    exit 1
  fi
  printf '%s\n' "${address##*:}"
}

wait_ready() {
  local port
  for ((attempt = 1; attempt <= 120; attempt += 1)); do
    if [[ "$(docker container inspect --format '{{.State.Running}}' "$container")" != "true" ]]; then
      break
    fi
    port="$(published_port 9090 tcp)"
    if curl --fail --silent "http://127.0.0.1:$port/readyz" >/dev/null 2>&1; then
      return
    fi
    sleep 0.25
  done
  docker logs "$container" >&2
  echo "FAIL: container did not become ready" >&2
  exit 1
}

stop_container() {
  local exit_code
  docker stop --time 20 "$container" >/dev/null
  exit_code="$(docker container inspect --format '{{.State.ExitCode}}' "$container")"
  if [[ "$exit_code" != "0" ]]; then
    docker logs "$container" >&2
    echo "FAIL: SIGTERM shutdown returned container exit code $exit_code" >&2
    exit 1
  fi
}

# 一次性容器带服务容器的环境与卷，命令进程读到同一份配置与 Task 存储。
run_in_container() {
  docker run --rm "${secrets[@]}" "${sandbox[@]}" --volumes-from "$container" "$image" "$@"
}

# 运维命令不预检：stdout 只能是一份 JSON 文档，混进预检报告时脚本接不住。
assert_json_command() {
  local output
  if ! output="$(run_in_container "$@")"; then
    echo "FAIL: docker run <image> $* did not exit 0" >&2
    exit 1
  fi
  if [[ "$output" != [\{\[]* || "$output" == *"config check:"* ]]; then
    echo "FAIL: docker run <image> $* must print only one JSON document on stdout, got: $output" >&2
    exit 1
  fi
}

# --env 换的是配置环境：预检报告里的环境必须是它选的那个，不能是 image 的 KXED_ENV。
assert_env_start() {
  local logs
  remove_container
  docker run --detach \
    --name "$container" \
    "${secrets[@]}" "${sandbox[@]}" \
    --volume /var/lib/kxed \
    --volume "$staging_dir:/etc/kxed/environments/staging:ro" \
    --publish 127.0.0.1::9090/tcp \
    "$image" "$@" >/dev/null
  wait_ready
  logs="$(docker logs "$container" 2>&1)"
  if ! grep -q '^environment: staging$' <<<"$logs" || grep -q '^environment: production$' <<<"$logs"; then
    printf '%s\n' "$logs" >&2
    echo "FAIL: docker run <image> $* must run the config check for the staging environment" >&2
    exit 1
  fi
  stop_container
}

require_command docker
require_command cargo
require_command curl
require_command rg

# image 默认 KXED_ENV=production，不注入 JWT 与 cookie 密钥或 trusted_proxy.policy 时进程拒绝启动；密钥经环境传给 docker，不出现在 argv。
head -c 48 /dev/urandom | base64 | tr -d '\n' >"$jwt_key_file"
KXED__AUTH__JWT__SECRET="$(cat "$jwt_key_file")"
KXED__SESSION__COOKIE__PROTECTION__KEY="$(head -c 64 /dev/urandom | base64 | tr -d '\n')"
export KXED__AUTH__JWT__SECRET KXED__SESSION__COOKIE__PROTECTION__KEY
secrets=(
  --env KXED__AUTH__JWT__SECRET
  --env KXED__SESSION__COOKIE__PROTECTION__KEY
  --env KXED__SECURITY__TRUSTED_PROXY__POLICY=peer
)
sandbox=(--read-only --cap-drop ALL --security-opt no-new-privileges)

docker run --detach \
  --name "$container" \
  "${secrets[@]}" "${sandbox[@]}" \
  --volume /var/lib/kxed \
  --publish 127.0.0.1::8080/tcp \
  --publish 127.0.0.1::9090/tcp \
  --publish 127.0.0.1::9443/tcp \
  --publish 127.0.0.1::9444/udp \
  "$image" >/dev/null

http_port="$(published_port 8080 tcp)"
management_port="$(published_port 9090 tcp)"
tcp_port="$(published_port 9443 tcp)"
udp_port="$(published_port 9444 udp)"

if ! cargo xtask protocol-smoke \
  --jwt-key-file "$jwt_key_file" \
  --http-port "$http_port" \
  --management-port "$management_port" \
  --tcp-port "$tcp_port" \
  --udp-port "$udp_port"; then
  docker logs "$container" >&2
  exit 1
fi

# SQL 耗时指标在第一条语句执行后才出现；先经 /plugins 触发一次数据库探测，再取指标。
curl --fail --silent --output /dev/null "http://127.0.0.1:$http_port/plugins"

# dashboard 与服务告警引用的框架指标必须出现在真实进程的输出里，指标改名时这里失败而不是面板静默变空。
metrics="$(curl --fail --silent "http://127.0.0.1:$management_port/metrics")"
missing=()
while IFS= read -r family; do
  family="${family%_bucket}"
  family="${family%_sum}"
  family="${family%_count}"
  if ! grep -q "^# TYPE $family " <<<"$metrics"; then
    missing+=("$family")
  fi
done < <(rg --no-filename --only-matching 'kxed_[a-z0-9_]+' deploy/observability/grafana-kxed.json deploy/observability/prometheus-service.yaml | sort -u)
if [[ "${#missing[@]}" -ne 0 ]]; then
  echo "FAIL: /metrics lacks # TYPE lines for metrics referenced by the dashboard or service alerts: ${missing[*]}" >&2
  exit 1
fi
echo "PASS: every framework metric referenced by the dashboard and service alerts is exported"

assert_json_command about --json
assert_json_command task list --json
assert_json_command task dead list --json
echo "PASS: operations commands ran beside the service and printed only their JSON result"

stop_container
echo "PASS: container handled SIGTERM and exited with code 0"

cp -R examples/full-backend/config/environments/production "$staging_dir"
chmod -R a+rX "$staging_dir"
assert_env_start serve --env staging
assert_env_start --env staging
echo "PASS: the config check ran for the environment selected by --env, with and without the serve word"

# 没有 overlay 的环境名让预检自己失败；预检若仍按 KXED_ENV 跑，会先报 PASS 再由启动报错。
report_status=0
report="$(docker run --rm "${secrets[@]}" "${sandbox[@]}" "$image" serve --env missing 2>&1)" || report_status=$?
if [[ "$report_status" != "78" ]] || ! grep -q '^config check: FAIL$' <<<"$report" || grep -q '^config check: PASS$' <<<"$report"; then
  printf '%s\n' "$report" >&2
  echo "FAIL: serve --env missing must fail the config check with exit code 78, got $report_status" >&2
  exit 1
fi
echo "PASS: an environment without an overlay failed the config check before the server started"
