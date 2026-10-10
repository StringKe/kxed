#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

image="${KXED_IMAGE:-kxed-full-backend:local}"
container="kxed-full-backend-smoke-$$"
key_dir="$(mktemp -d)"
jwt_key_file="$key_dir/jwt_secret"

require_command() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "FAIL: required command not found: $1" >&2
    exit 1
  fi
}

cleanup() {
  if docker container inspect "$container" >/dev/null 2>&1; then
    docker container rm --force --volumes "$container" >/dev/null
  fi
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

require_command docker
require_command cargo
require_command curl
require_command rg

# image 默认 KXED_ENV=production，不注入 JWT 与 cookie 密钥或 trusted_proxy.policy 时进程拒绝启动；密钥经环境传给 docker，不出现在 argv。
head -c 48 /dev/urandom | base64 | tr -d '\n' >"$jwt_key_file"
KXED__AUTH__JWT__SECRET="$(cat "$jwt_key_file")"
KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64="$(head -c 64 /dev/urandom | base64 | tr -d '\n')"
export KXED__AUTH__JWT__SECRET KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64

docker run --detach \
  --name "$container" \
  --env KXED__AUTH__JWT__SECRET \
  --env KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64 \
  --env KXED__SECURITY__TRUSTED_PROXY__POLICY=peer \
  --read-only \
  --volume /var/lib/kxed \
  --cap-drop ALL \
  --security-opt no-new-privileges \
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

docker stop --time 20 "$container" >/dev/null
exit_code="$(docker container inspect --format '{{.State.ExitCode}}' "$container")"
if [[ "$exit_code" != "0" ]]; then
  docker logs "$container" >&2
  echo "FAIL: SIGTERM shutdown returned container exit code $exit_code" >&2
  exit 1
fi

echo "PASS: container handled SIGTERM and exited with code 0"
