#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

prometheus_image="prom/prometheus@sha256:5ce7540c3c00ef4ab0c9d2c995c6a5b9c421f44b4a115d97a2c7af3b1c21cbb0"
# Amazon Linux 2023 容器镜像不带 systemd；UBI 9 与 AL2023 同为 systemd 252。
systemd_image="registry.access.redhat.com/ubi9/ubi-init@sha256:762319bbd0b15a4eff9078eb373b1f426de3e8b5560cf314715c62844b7b0fc8"
kubeconform_image="ghcr.io/yannh/kubeconform:v0.8.0@sha256:faffaf43f95aa6425306e1ab8d6fcad72acb9049158f38e574c085ea1ec0f64e"
caddy_image="caddy:2.10.2-alpine@sha256:4c6e91c6ed0e2fa03efd5b44747b625fec79bc9cd06ac5235a779726618e530d"
nginx_image="nginx:1.29.1-alpine@sha256:42a516af16b852e33b7682d5ef8acbd5d13fe08fecadc7ed98605ba5e3b26ab8"
gateway_kinds="GatewayClass,Gateway,HTTPRoute,TCPRoute,UDPRoute,ClientTrafficPolicy,BackendTrafficPolicy"

overlays=(
  deploy/k8s/base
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

require_command kubectl
require_command cargo
require_command rg

shell_files=(tests/deploy/*.sh deploy/compose/*.sh deploy/compose/*/*.sh deploy/ec2/*.sh benchmark/aws/*.sh)
bash -n "${shell_files[@]}"
if command -v shellcheck >/dev/null 2>&1; then
  shellcheck "${shell_files[@]}"
  echo "PASS: deployment shell scripts pass shellcheck"
else
  echo "SKIP: shellcheck not installed"
fi

split_metrics=$'kxed_ready 1\nkxed_connections 0\nkxed_fabric_sessions 1\nkxed_fabric_live_nodes 2\nkxed_task_scheduled_items 0\nkxed_task_started_total 0\nkxed_task_ready_items 0\nkxed_task_running 0\nkxed_task_cron_occurrence_total{outcome="accepted"} 1'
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
cargo xtask yaml-parse "${yaml_files[@]}"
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

rule_tests=(deploy/observability/prometheus-*.test.yaml)
# 版本管理器的 shim 在未选版本时也能被 command -v 找到，只有能实际运行才算本机可用。
if promtool --version >/dev/null 2>&1; then
  promtool check rules deploy/observability/prometheus-rules.yaml deploy/observability/prometheus-overload.yaml
  promtool test rules "${rule_tests[@]}"
elif [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --entrypoint /bin/promtool \
    --volume "$repo_root/deploy/observability/prometheus-rules.yaml:/etc/kxed-rules.yaml:ro" \
    --volume "$repo_root/deploy/observability/prometheus-overload.yaml:/etc/kxed-overload.yaml:ro" \
    "$prometheus_image" \
    check rules /etc/kxed-rules.yaml /etc/kxed-overload.yaml
  docker run --rm \
    --entrypoint /bin/promtool \
    --volume "$repo_root:/workspace:ro" \
    --workdir /workspace \
    "$prometheus_image" \
    test rules "${rule_tests[@]}"
else
  echo "SKIP: promtool validation requires promtool or KXED_DEPLOY_DOCKER=1"
fi

require_match '^  - package-ecosystem: docker$' .github/dependabot.yml
require_match '^  - package-ecosystem: docker-compose$' .github/dependabot.yml
# 按 digest 固定的镜像只有在 Dependabot 覆盖其目录时才会收到安全更新。
while IFS= read -r manifest; do
  if ! rg -q -F -x -- "      - /$(dirname "$manifest")" .github/dependabot.yml; then
    echo "FAIL: $manifest pins an image by digest but its directory is not in .github/dependabot.yml" >&2
    exit 1
  fi
done < <(rg -l '^\s*(image:|(?i:from)\s).*@sha256:' deploy tests/deploy examples -g '*.yaml' -g '*.yml' -g 'Dockerfile')
# Dependabot 不扫描 shell：脚本镜像按 digest 固定，与 compose 同仓库的引用必须逐字一致，compose 升级时这里随之失败。
while IFS= read -r assignment; do
  pinned="${assignment#*=\"}"
  pinned="${pinned%\"}"
  if [[ "$pinned" != *@sha256:* ]] || { rg -q -F -- "image: ${pinned%%[:@]*}:" deploy && ! rg -q -F -- "image: $pinned" deploy; }; then
    echo "FAIL: $assignment must be pinned by digest and match the Dependabot-covered compose reference" >&2
    exit 1
  fi
done < <(rg --no-filename '^[a-z]+_image=' tests/deploy/*.sh)
# 用两遍纯字符串匹配代替 PCRE2 lookahead：rg 的默认正则引擎不支持
# `(?!...)`，未编译 pcre2 支持的环境下 `rg --pcre2` 会直接报错，而
# `if rg ...; then` 吞掉这个退出码，让检查静默变成误报 PASS。
while IFS= read -r line; do
  if [[ "$line" != *"--locked"* ]]; then
    echo "FAIL: reproducible Cargo command must use --locked: $line" >&2
    exit 1
  fi
done < <(rg -n 'cargo (build|check|clippy|doc|test)' examples/full-backend/Dockerfile || true)
echo "PASS: Dependabot covers every digest-pinned image and Cargo is locked"

require_match '^KillSignal=SIGTERM$' deploy/ec2/kxed.service
require_match '^TimeoutStopSec=20s$' deploy/ec2/kxed.service
require_match '^LimitNOFILE=65536$' deploy/ec2/kxed.service
require_match '^MemoryMax=512M$' deploy/ec2/kxed.service
require_match '^Environment=MALLOC_ARENA_MAX=2$' deploy/ec2/kxed.service
require_match '--maxmemory 256mb --maxmemory-policy noeviction' deploy/compose/full-stack/compose.yaml
require_match '^ExecStartPre=/usr/bin/sha256sum --check /etc/kxed/kxed.sha256$' deploy/ec2/kxed.service
require_match '^ExecStartPre=/usr/bin/test -r \$\{KXED_CONFIG_DIR\}/environments/\$\{KXED_ENV\}/tasks\.toml$' deploy/ec2/kxed.service
require_match '^ExecStartPre=/usr/bin/test -r \$\{KXED_CONFIG_DIR\}/environments/\$\{KXED_ENV\}/access\.toml$' deploy/ec2/kxed.service
require_match '^NoNewPrivileges=true$' deploy/ec2/kxed.service
require_match '^ProtectSystem=strict$' deploy/ec2/kxed.service
require_match '^Type=oneshot$' deploy/ec2/kxed-liveness.service
require_match '^ExecStart=/opt/kxed/bin/kxed-liveness\.sh$' deploy/ec2/kxed-liveness.service
require_match '^OnUnitInactiveSec=15s$' deploy/ec2/kxed-liveness.timer
require_match 'http://\$\{bind\}/healthz' deploy/ec2/kxed-liveness.sh
require_match '^exec systemctl --job-mode=fail try-restart "[$]unit"$' deploy/ec2/kxed-liveness.sh
if rg -n '^WatchdogSec=' deploy/ec2/kxed.service; then
  echo "FAIL: kxed.service must not set WatchdogSec: the application does not send sd_notify watchdog pings" >&2
  exit 1
fi
if command -v systemd-analyze >/dev/null 2>&1 || [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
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
  if command -v systemd-analyze >/dev/null 2>&1; then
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
  echo "SKIP: systemd-analyze validation requires systemd-analyze or KXED_DEPLOY_DOCKER=1"
fi

cargo xtask ec2-env-contract
require_match 'server 127\.0\.0\.1:19443;' deploy/ec2/nginx/nginx.conf
require_match 'server 127\.0\.0\.1:19444;' deploy/ec2/nginx/nginx.conf
require_match 'proxy_timeout 60s;' deploy/ec2/nginx/nginx.conf
require_match '^worker_rlimit_nofile 65536;$' deploy/ec2/nginx/nginx.conf
require_match '^    worker_connections 16384;$' deploy/ec2/nginx/nginx.conf
require_match 'location = /metrics' deploy/ec2/nginx/nginx.conf
require_match 'access_log /var/log/nginx/access\.log combined buffer=64k flush=5s;' deploy/ec2/nginx/nginx.conf
require_match '^            proxy_request_buffering off;$' deploy/ec2/nginx/nginx.conf
require_match '^            proxy_max_temp_file_size 0;$' deploy/ec2/nginx/nginx.conf
require_match '^            proxy_request_buffering off;$' deploy/compose/nginx/nginx.conf
require_match '^            proxy_max_temp_file_size 0;$' deploy/compose/nginx/nginx.conf
require_match '^            proxy_request_buffering off;$' deploy/compose/full-stack/nginx.conf
require_match '^            proxy_max_temp_file_size 0;$' deploy/compose/full-stack/nginx.conf
require_match '^    nginx\.ingress\.kubernetes\.io/proxy-request-buffering: "off"$' deploy/k8s/ingress/resources/ingress.yaml
require_match '@metrics path /metrics' deploy/ec2/caddy/Caddyfile
require_match 'respond @metrics 404' deploy/ec2/caddy/Caddyfile
require_match '^LimitNOFILE=65536$' deploy/ec2/caddy/kxed.conf
require_match '^TimeoutStopSec=20s$' deploy/ec2/caddy/kxed.conf
require_match '^\tgrace_period 15s$' deploy/ec2/caddy/Caddyfile
require_match '^\tgrace_period 15s$' deploy/compose/caddy/Caddyfile
if rg -n 'server 127\.0\.0\.1:944[34];' deploy/ec2/nginx/nginx.conf; then
  echo "FAIL: NGINX upstream ports must not conflict with public listen ports" >&2
  exit 1
fi
require_match 'upstream-keepalive-timeout: "20"' deploy/k8s/README.md
if rg -n 'value: /metrics|path: /metrics' deploy/k8s/gateway-api deploy/k8s/ingress; then
  echo "FAIL: public Kubernetes routes must not expose /metrics" >&2
  exit 1
fi
require_match '^USER 10001:10001$' examples/full-backend/Dockerfile
require_match '^ENV MALLOC_ARENA_MAX=2 \\$' examples/full-backend/Dockerfile
require_match '^ENTRYPOINT \["/usr/local/bin/kxed-full-backend"\]$' examples/full-backend/Dockerfile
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

# 进程内 cache 与 session store 在 N>1 下每个进程各存一份：命中率按进程数摊薄，一个进程上的
# 失效或写入到不了其他进程。组成 mesh 的 manifest 必须对两者各写出一个显式取值，让「每进程一份」
# 是被承认的语义而不是没人注意到的降级。
seeds_set='([:=][^\S\n]*|\n\s*value:[^\S\n]*)"?[A-Za-z0-9]'
acknowledged='([:=][^\S\n]*|\n\s*value:[^\S\n]*)"?(true|false)\b'
while IFS= read -r manifest; do
  rg -U -q "KXED__FABRIC__SEEDS$seeds_set" "$manifest" || continue
  for scope in CACHE SESSION; do
    if ! rg -U -q "KXED__${scope}__ALLOW_PROCESS_LOCAL_IN_CLUSTER$acknowledged" "$manifest"; then
      echo "FAIL: $manifest joins a mesh without declaring ${scope}.allow_process_local_in_cluster" >&2
      exit 1
    fi
  done
done < <(rg --files deploy/compose deploy/k8s deploy/ec2 -g '*.yaml' -g '*.yml' -g '*.env')
echo "PASS: clustered manifests declare cache and session process-local scope"

if rg -n --glob '!static.sh' 'KXED__FABRIC__PSK[[:space:]]*[:=][[:space:]]*[^[:space:]]' deploy; then
  echo "FAIL: the shared Fabric PSK must come from a mounted secret, not an asset literal" >&2
  exit 1
fi
require_match '^\*$' deploy/compose/split/secrets/.gitignore
require_match '^\*$' deploy/compose/full-stack/secrets/.gitignore
echo "PASS: no deployment asset carries a literal Fabric PSK"

if command -v kubeconform >/dev/null 2>&1; then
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
  echo "SKIP: kubeconform not installed"
fi

if command -v yamllint >/dev/null 2>&1; then
  yamllint \
    --config-data '{extends: default, rules: {document-start: disable, line-length: disable, truthy: disable}}' \
    deploy .github
  echo "PASS: yamllint"
else
  echo "SKIP: yamllint not installed"
fi

if command -v caddy >/dev/null 2>&1; then
  caddy validate --config deploy/ec2/caddy/Caddyfile --adapter caddyfile
  caddy fmt deploy/ec2/caddy/Caddyfile | cmp - deploy/ec2/caddy/Caddyfile
  echo "PASS: Caddyfile"
elif [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --volume "$repo_root/deploy/ec2/caddy/Caddyfile:/etc/caddy/Caddyfile:ro" \
    "$caddy_image" \
    caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
  echo "PASS: Caddyfile container"
else
  echo "SKIP: caddy not installed"
fi

if [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --volume "$repo_root/deploy/ec2/nginx/nginx.conf:/etc/nginx/nginx.conf:ro" \
    "$nginx_image" \
    nginx -t
  echo "PASS: nginx.conf container"
else
  echo "SKIP: nginx validation requires KXED_DEPLOY_DOCKER=1"
fi
