#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"
# shellcheck source=tests/deploy/docker-hub.sh
source tests/deploy/docker-hub.sh
# shellcheck source=tests/deploy/local-tool.sh
source tests/deploy/local-tool.sh

# Amazon Linux 2023 容器镜像不带 systemd；UBI 9 与 AL2023 同为 systemd 252。
systemd_image="registry.access.redhat.com/ubi9/ubi-init@sha256:762319bbd0b15a4eff9078eb373b1f426de3e8b5560cf314715c62844b7b0fc8"
kubeconform_image="ghcr.io/yannh/kubeconform:v0.8.0@sha256:faffaf43f95aa6425306e1ab8d6fcad72acb9049158f38e574c085ea1ec0f64e"
caddy_image="caddy:2.11.4-alpine@sha256:6aeddd44c3078b0f9a35206472a11420648a79c184603ef95957d0a20044cb2b"
nginx_image="nginx:1.31.0-alpine@sha256:2f07d83bf561b506400dc183b1b2003803e39efbd22451f848adaba14d28c7c7"
gateway_kinds="GatewayClass,Gateway,HTTPRoute,TCPRoute,UDPRoute,ClientTrafficPolicy,BackendTrafficPolicy,Middleware,ServersTransport"

overlays=(
  deploy/k8s/base
  deploy/k8s/template
  deploy/k8s/app
  deploy/k8s/split
  deploy/k8s/gateway-api/app
  deploy/k8s/gateway-api/split
  deploy/k8s/ingress/app
  deploy/k8s/ingress/split
  deploy/k8s/rollback/stage-app
  deploy/k8s/rollback/app
  deploy/k8s/rollback/gateway-api
  deploy/k8s/rollback/ingress
)

require_command() {
  if ! command -v "$1" >/dev/null 2>&1; then
    echo "FAIL: required command not found: $1" >&2
    exit 1
  fi
}

require_match() {
  if ! rg -q -- "$1" "$2"; then
    echo "FAIL: $2 must contain a line matching: $1" >&2
    exit 1
  fi
}

require_no_match() {
  if rg -q -- "$1" "$2"; then
    echo "FAIL: $2 must not contain a line matching: $1" >&2
    exit 1
  fi
}

skip_check() {
  echo "SKIP: $1"
}

require_command kubectl
require_command cargo
require_command rg

shell_files=(tests/deploy/*.sh deploy/compose/*.sh deploy/compose/*/*.sh deploy/ec2/*.sh examples/full-backend/*.sh benchmark/aws/*.sh)
bash -n "${shell_files[@]}"
if local_tool shellcheck; then
  shellcheck "${shell_files[@]}"
  echo "PASS: deployment shell scripts pass shellcheck"
else
  skip_check "shellcheck not installed"
fi

split_metrics=$'kxed_ready 1\nkxed_connection_registry_entries 0\nkxed_fabric_sessions 1\nkxed_fabric_live_nodes 2\nkxed_task_scheduled_items 0\nkxed_task_start_total 0\nkxed_task_ready_items 0\nkxed_task_running_items 0\nkxed_task_cron_occurrence_total{outcome="accepted"} 1'
if metric_failure="$(bash -c 'source tests/deploy/k8s-runtime-common.sh && runtime_assert_private_metrics "$1" 1' _ "$split_metrics" 2>&1)" \
  || ! grep -qF 'FAIL: private Pod metrics lack a line matching: ^kxed_task_cron_occurrence_total{outcome="accepted"} 0$' <<<"$metric_failure"; then
  echo "FAIL: runtime metric assertions must name the mismatched split metric, got: $metric_failure" >&2
  exit 1
fi
echo "PASS: runtime metric assertions report the mismatched metric"

yaml_files=()
while IFS= read -r file; do
  yaml_files+=("$file")
done < <(rg --files deploy .github -g '*.yaml' -g '*.yml')
cargo xtask kustomize-parse "${yaml_files[@]}"
echo "PASS: YAML parses"

for overlay in "${overlays[@]}"; do
  kubectl kustomize "$overlay" | cargo xtask kustomize-contract "$overlay"
done
echo "PASS: all Kustomize overlays render and satisfy the deployment contract"

if find deploy/ec2 -type f \( -iname '*role*' -o -iname '*gateway*' -o -iname '*worker*' \) \
  | grep -q .; then
  echo "FAIL: EC2 asset names must not encode an execution type" >&2
  exit 1
fi
if find deploy/k8s -type d \( -iname 'role*' -o -iname 'gateway' -o -iname 'worker' \) \
  | grep -q .; then
  echo "FAIL: Kubernetes topology directories must not encode an execution type" >&2
  exit 1
fi

# shellcheck source=tests/deploy/static-observability.sh
source tests/deploy/static-observability.sh
# shellcheck source=tests/deploy/static-manifests.sh
source tests/deploy/static-manifests.sh

require_match '^KillSignal=SIGTERM$' deploy/ec2/kxed.service
require_match '^TimeoutStopSec=30s$' deploy/ec2/kxed.service
require_match '^LimitNOFILE=65536$' deploy/ec2/kxed.service
require_match '^MemoryMax=512M$' deploy/ec2/kxed.service
require_match '^Environment=MALLOC_ARENA_MAX=2$' deploy/ec2/kxed.service
require_match '--maxmemory 256mb --maxmemory-policy noeviction' deploy/compose/full-stack/compose.yaml
require_match '^ExecStartPre=/usr/bin/sha256sum --check /etc/kxed/kxed.sha256$' deploy/ec2/kxed.service
require_match '^ExecStartPre=/usr/bin/test -r \$\{KXED_CONFIG_DIR\}/environments/\$\{KXED_ENV\}/tasks\.toml$' deploy/ec2/kxed.service
require_match '^ExecStartPre=/usr/bin/test -r \$\{KXED_CONFIG_DIR\}/environments/\$\{KXED_ENV\}/auth\.toml$' deploy/ec2/kxed.service
require_match '^NoNewPrivileges=true$' deploy/ec2/kxed.service
require_match '^ProtectSystem=strict$' deploy/ec2/kxed.service
require_match '^Type=oneshot$' deploy/ec2/kxed-liveness.service
require_match '^ExecStart=/opt/kxed/bin/kxed-liveness\.sh$' deploy/ec2/kxed-liveness.service
require_match '^OnUnitInactiveSec=15s$' deploy/ec2/kxed-liveness.timer
require_match 'http://\$\{bind\}/healthz' deploy/ec2/kxed-liveness.sh
require_match '^exec systemctl --job-mode=fail try-restart "[$]unit"$' deploy/ec2/kxed-liveness.sh
require_match '^Type=notify$' deploy/ec2/kxed.service
require_match '^WatchdogSec=30s$' deploy/ec2/kxed.service
require_match 'WatchdogSec=30s' deploy/ec2/README.md
require_match 'notifier\.spawn_watchdog\(' crates/kxed/src/app/supervised.rs
require_match 'self\.send\("WATCHDOG=1\\n"\)' crates/kxed/src/app/sd_notify.rs
if local_tool systemd-analyze || [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  systemd_dir="$(mktemp -d "${TMPDIR:-/tmp}/kxed-systemd.XXXXXX")"
  systemd_unit="$systemd_dir/kxed.service"
  sed \
    -e 's/^User=.*/User=root/' \
    -e 's/^Group=.*/Group=root/' \
    -e 's|^EnvironmentFile=|EnvironmentFile=-|' \
    -e 's|^ExecStart=.*|ExecStart=/bin/true|' \
    deploy/ec2/kxed.service >"$systemd_unit"
  sed \
    -e 's|^EnvironmentFile=|EnvironmentFile=-|' \
    -e 's|^ExecStart=.*|ExecStart=/bin/true|' \
    deploy/ec2/kxed-liveness.service >"$systemd_dir/kxed-liveness.service"
  cp deploy/ec2/kxed-liveness.timer "$systemd_dir/kxed-liveness.timer"
  if local_tool systemd-analyze; then
    systemd-analyze verify "$systemd_unit" "$systemd_dir/kxed-liveness.service" "$systemd_dir/kxed-liveness.timer"
    echo "PASS: systemd parsed the EC2 units"
  else
    require_command docker
    docker run --rm \
      --volume "$systemd_dir:/etc/kxed-systemd:ro" \
      "$systemd_image" \
      systemd-analyze verify /etc/kxed-systemd/kxed.service /etc/kxed-systemd/kxed-liveness.service /etc/kxed-systemd/kxed-liveness.timer
    echo "PASS: systemd parsed the EC2 units container"
  fi
  unlink "$systemd_unit"
  unlink "$systemd_dir/kxed-liveness.service"
  unlink "$systemd_dir/kxed-liveness.timer"
  rmdir "$systemd_dir"
else
  skip_check "systemd-analyze validation requires systemd-analyze or KXED_DEPLOY_DOCKER=1"
fi

cargo xtask ec2-env-contract
# shellcheck source=tests/deploy/static-proxy.sh
source tests/deploy/static-proxy.sh
if rg -n 'value: /metrics|path: /metrics' deploy/k8s/gateway-api deploy/k8s/ingress; then
  echo "FAIL: public Kubernetes routes must not expose /metrics" >&2
  exit 1
fi
require_match '^USER 10001:10001$' examples/full-backend/Dockerfile
require_match '^ENV MALLOC_ARENA_MAX=2 \\$' examples/full-backend/Dockerfile
# shellcheck source=tests/deploy/static-entrypoint.sh
source tests/deploy/static-entrypoint.sh
# 预检在主进程里、78 不重启：预检写成 ExecStartPre 时 RestartPreventExitStatus 管不到它，配置错误会每 2 秒重跑。
require_match "^ExecStart=/bin/sh -c '/opt/kxed/bin/kxed-example-full-backend config check && exec /opt/kxed/bin/kxed-example-full-backend'$" deploy/ec2/kxed.service
require_match '^Restart=on-failure$' deploy/ec2/kxed.service
require_match '^RestartPreventExitStatus=78$' deploy/ec2/kxed.service
if rg -n '^ExecStartPre=.*config check' deploy/ec2/kxed.service; then
  echo "FAIL: kxed.service must run config check inside ExecStart: RestartPreventExitStatus only reads the main process exit status" >&2
  exit 1
fi
# 命令进程用服务的凭据执行同一份代码：unit 里除启动、心跳、重启、停机与内存上限之外的每一项，
# 包装脚本都按同样的顺序带上，否则命令读到另一份配置，或在没有沙箱的 unit 里运行。
unit_properties="$(sed -n '/^\[Service\]$/,/^\[Install\]$/p' deploy/ec2/kxed.service \
  | rg -v '^(\[|$|#|Type=|WatchdogSec=|ExecStartPre=|ExecStart=|Restart=|RestartSec=|RestartPreventExitStatus=|MemoryMax=|KillSignal=|TimeoutStopSec=)')"
command_properties="$(rg --only-matching --replace '$1' -- '--property=(\S+)' deploy/ec2/kxed-command.sh)"
if [[ "$unit_properties" != "$command_properties" ]]; then
  diff <(printf '%s\n' "$unit_properties") <(printf '%s\n' "$command_properties") >&2 || true
  echo "FAIL: deploy/ec2/kxed-command.sh must pass the same properties as deploy/ec2/kxed.service, in the same order" >&2
  exit 1
fi
require_match '^  /opt/kxed/bin/kxed-example-full-backend "[$]@"$' deploy/ec2/kxed-command.sh
# 两个开关都要在：--pty 让终端上的命令有自己的伪终端，--pipe 让管道与重定向原样继承、--json 输出不经过伪终端。依据是 systemd-run 手册，没有在 systemd 主机上实测。
require_match '^exec systemd-run --quiet --pty --pipe --wait \\$' deploy/ec2/kxed-command.sh
# 跳过 `--platform=...` 等 flag 取 image 引用；引用前面已声明的 stage 名不需要 digest。
stages=()
while IFS= read -r line; do
  read -r -a words <<<"$line"
  image=""
  for word in "${words[@]:1}"; do
    if [[ "$word" != --* ]]; then
      image="$word"
      break
    fi
  done
  if [[ "${#words[@]}" -ge 2 && "$(printf '%s' "${words[${#words[@]}-2]}" | tr '[:upper:]' '[:lower:]')" == "as" ]]; then
    alias_name="${words[${#words[@]}-1]}"
  else
    alias_name=""
  fi
  known_stage=0
  for stage in ${stages[@]+"${stages[@]}"}; do
    if [[ "$stage" == "$image" ]]; then
      known_stage=1
    fi
  done
  if [[ "$known_stage" == 0 && "$image" != *@sha256:* ]]; then
    echo "FAIL: Docker base images must be pinned by digest: $line" >&2
    exit 1
  fi
  if [[ -n "$alias_name" ]]; then
    stages+=("$alias_name")
  fi
done < <(rg -i '^\s*FROM\s' examples/full-backend/Dockerfile)
if rg -n '^EXPOSE .*79(00|01)' examples/full-backend/Dockerfile; then
  echo "FAIL: the container image must not advertise private Fabric ports" >&2
  exit 1
fi
echo "PASS: systemd and container security and shutdown contracts"

if rg -n --glob '!static.sh' --glob '!**/target/**' 'TODO|FIXME|PLACEHOLDER|CHANGEME' \
  deploy examples .github tests/deploy; then
  echo "FAIL: deployable assets contain unfinished markers" >&2
  exit 1
fi
echo "PASS: deployable assets contain no unfinished markers"

# false 必须是这个键自己的值：compose 的 `KEY: "false"`、.env 的 `KEY=false` 与 k8s 的
# name/value 两行各占一个分支。用滑动窗口匹配会把相邻键的值算进来，两个方向都误判。
set_false='(\s*[:=]\s*|\n\s*value:\s*)"?false\b'
while IFS= read -r manifest; do
  if rg -U -q "KXED__TASKS__EXECUTION__ENABLED$set_false" "$manifest" \
    && ! rg -U -q "KXED__RESIDENTS__HOSTING__ENABLED$set_false" "$manifest"; then
    echo "FAIL: $manifest disables tasks.execution without also disabling residents.hosting" >&2
    exit 1
  fi
done < <(rg --files deploy/compose deploy/k8s deploy/ec2 -g '*.yaml' -g '*.yml' -g '*.env')
echo "PASS: manifests that disable tasks.execution also disable residents.hosting"

# 进程内 cache 与 session store 在 N>1 下每个进程各存一份：组成 mesh 的 manifest 必须写出
# KXED__FABRIC__ALLOW_PROCESS_LOCAL，让「每进程一份」是被承认的语义而不是没人注意到的降级。
# 一个面也不承认时写空值，解析结果是空列表。
seeds_set='([:=][^\S\n]*|\n\s*value:[^\S\n]*)"?[A-Za-z0-9]'
while IFS= read -r manifest; do
  rg -U -q "KXED__FABRIC__SEEDS$seeds_set" "$manifest" || continue
  if ! rg -q 'KXED__FABRIC__ALLOW_PROCESS_LOCAL\b' "$manifest"; then
    echo "FAIL: $manifest joins a mesh without declaring fabric.allow_process_local" >&2
    exit 1
  fi
done < <(rg --files deploy/compose deploy/k8s deploy/ec2 -g '*.yaml' -g '*.yml' -g '*.env')
echo "PASS: clustered manifests declare their process-local surfaces"

if rg -n --glob '!static.sh' 'KXED__FABRIC__PSK[[:space:]]*[:=][[:space:]]*[^[:space:]]' deploy; then
  echo "FAIL: the shared Fabric PSK must come from a mounted secret, not an asset literal" >&2
  exit 1
fi
require_match '^\*$' deploy/compose/split/secrets/.gitignore
require_match '^\*$' deploy/compose/full-stack/secrets/.gitignore
echo "PASS: no deployment asset carries a literal Fabric PSK"

if local_tool kubeconform; then
  for overlay in "${overlays[@]}"; do
    kubectl kustomize "$overlay" \
      | kubeconform -strict -summary -skip "$gateway_kinds"
  done
  echo "PASS: kubeconform"
elif [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  for overlay in "${overlays[@]}"; do
    kubectl kustomize "$overlay" \
      | docker run --rm --interactive "$kubeconform_image" \
          -strict -summary -skip "$gateway_kinds"
  done
  echo "PASS: kubeconform container"
else
  skip_check "kubeconform validation requires kubeconform or KXED_DEPLOY_DOCKER=1"
fi

if local_tool yamllint; then
  yamllint \
    --config-data '{extends: default, rules: {document-start: disable, line-length: disable, truthy: disable}}' \
    deploy .github
  echo "PASS: yamllint"
else
  skip_check "yamllint not installed"
fi

if local_tool caddy; then
  caddy validate --config deploy/ec2/caddy/Caddyfile --adapter caddyfile
  caddy fmt deploy/ec2/caddy/Caddyfile | cmp - deploy/ec2/caddy/Caddyfile
  echo "PASS: Caddyfile"
elif [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --volume "$repo_root/deploy/ec2/caddy/Caddyfile:/etc/caddy/Caddyfile:ro" \
    "$(docker_hub_image "$caddy_image")" \
    caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
  echo "PASS: Caddyfile container"
else
  skip_check "Caddyfile validation requires caddy or KXED_DEPLOY_DOCKER=1"
fi

if [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --volume "$repo_root/deploy/ec2/nginx/nginx.conf:/etc/nginx/nginx.conf:ro" \
    "$(docker_hub_image "$nginx_image")" \
    nginx -t
  echo "PASS: nginx.conf container"
else
  skip_check "nginx validation requires KXED_DEPLOY_DOCKER=1"
fi
