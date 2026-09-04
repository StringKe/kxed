#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
cd "$repo_root"

prometheus_image="prom/prometheus@sha256:5ce7540c3c00ef4ab0c9d2c995c6a5b9c421f44b4a115d97a2c7af3b1c21cbb0"
gateway_kinds="GatewayClass,Gateway,HTTPRoute,TCPRoute,UDPRoute"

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

require_command kubectl
require_command cargo
require_command rg

shell_files=(tests/deploy/*.sh deploy/compose/*.sh deploy/compose/*/*.sh)
bash -n "${shell_files[@]}"
if command -v shellcheck >/dev/null 2>&1; then
  shellcheck "${shell_files[@]}"
  echo "PASS: deployment shell scripts pass shellcheck"
else
  echo "SKIP: shellcheck not installed"
fi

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

if docker compose version >/dev/null 2>&1; then
  deploy/compose/validate.sh
else
  echo "SKIP: Docker Compose validation requires Docker Compose v2"
fi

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

if command -v promtool >/dev/null 2>&1; then
  promtool check rules deploy/observability/prometheus-rules.yaml
  promtool test rules deploy/observability/prometheus-rules.test.yaml
elif [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --entrypoint /bin/promtool \
    --volume "$repo_root/deploy/observability/prometheus-rules.yaml:/etc/kxed-rules.yaml:ro" \
    "$prometheus_image" \
    check rules /etc/kxed-rules.yaml
  docker run --rm \
    --entrypoint /bin/promtool \
    --volume "$repo_root:/workspace:ro" \
    --workdir /workspace \
    "$prometheus_image" \
    test rules deploy/observability/prometheus-rules.test.yaml
else
  echo "SKIP: promtool validation requires promtool or KXED_DEPLOY_DOCKER=1"
fi

while IFS= read -r use; do
  action_ref="${use##*@}"
  if ! [[ "$action_ref" =~ ^[0-9a-f]{40}$ ]]; then
    echo "FAIL: GitHub Action is not pinned to a full commit SHA: $use" >&2
    exit 1
  fi
done < <(rg --no-filename --only-matching 'uses:\s+[^[:space:]]+' .github/workflows)
rg -q 'package-ecosystem: github-actions' .github/dependabot.yml
rg -q 'package-ecosystem: docker' .github/dependabot.yml
if rg -n --pcre2 'cargo (?:build|check|clippy|doc|test)(?![^\n]*--locked)' \
  .github examples/full-backend/Dockerfile; then
  echo "FAIL: reproducible Cargo commands must use --locked" >&2
  exit 1
fi
echo "PASS: actions and Dockerfile bases are pinned, Dependabot covers both, and Cargo is locked"

rg -q '^KillSignal=SIGTERM$' deploy/ec2/kxed.service
rg -q '^TimeoutStopSec=20s$' deploy/ec2/kxed.service
rg -q '^LimitNOFILE=65536$' deploy/ec2/kxed.service
rg -q '^ExecStartPre=/usr/bin/sha256sum --check /etc/kxed/kxed.sha256$' deploy/ec2/kxed.service
rg -q '^NoNewPrivileges=true$' deploy/ec2/kxed.service
rg -q '^ProtectSystem=strict$' deploy/ec2/kxed.service
if command -v systemd-analyze >/dev/null 2>&1; then
  systemd_dir="$(mktemp -d "${TMPDIR:-/tmp}/kxed-systemd.XXXXXX")"
  systemd_unit="$systemd_dir/kxed.service"
  sed \
    -e 's/^User=.*/User=root/' \
    -e 's/^Group=.*/Group=root/' \
    -e 's|^EnvironmentFile=|EnvironmentFile=-|' \
    -e 's|^ExecStart=.*|ExecStart=/bin/true|' \
    deploy/ec2/kxed.service >"$systemd_unit"
  systemd-analyze verify "$systemd_unit"
  unlink "$systemd_unit"
  rmdir "$systemd_dir"
  echo "PASS: systemd parsed the EC2 unit"
else
  echo "SKIP: systemd-analyze not installed"
fi

cargo xtask ec2-env-contract
rg -q 'server 127\.0\.0\.1:19443;' deploy/ec2/nginx/nginx.conf
rg -q 'server 127\.0\.0\.1:19444;' deploy/ec2/nginx/nginx.conf
rg -q 'proxy_timeout 60s;' deploy/ec2/nginx/nginx.conf
rg -q '^worker_rlimit_nofile 65536;$' deploy/ec2/nginx/nginx.conf
rg -q '^    worker_connections 16384;$' deploy/ec2/nginx/nginx.conf
rg -q 'location = /metrics' deploy/ec2/nginx/nginx.conf
rg -q '@metrics path /metrics' deploy/ec2/caddy/Caddyfile
rg -q 'respond @metrics 404' deploy/ec2/caddy/Caddyfile
rg -q '^LimitNOFILE=65536$' deploy/ec2/caddy/kxed.conf
if rg -n 'server 127\.0\.0\.1:944[34];' deploy/ec2/nginx/nginx.conf; then
  echo "FAIL: NGINX upstream ports must not conflict with public listen ports" >&2
  exit 1
fi
if rg -n 'value: /metrics|path: /metrics' deploy/k8s/gateway-api deploy/k8s/ingress; then
  echo "FAIL: public Kubernetes routes must not expose /metrics" >&2
  exit 1
fi
rg -q '^USER 10001:10001$' examples/full-backend/Dockerfile
rg -q '^ENTRYPOINT \["/usr/local/bin/kxed-full-backend"\]$' examples/full-backend/Dockerfile
if rg -n '^FROM [^[:space:]@]+(:[^[:space:]@]+)?(?: AS .*)?$' examples/full-backend/Dockerfile; then
  echo "FAIL: Docker base images must be pinned by digest" >&2
  exit 1
fi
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

if rg -n --glob '!static.sh' 'KXED__FABRIC__PSK[[:space:]]*[:=][[:space:]]*[^[:space:]]' deploy; then
  echo "FAIL: the shared Fabric PSK must come from a mounted secret, not an asset literal" >&2
  exit 1
fi
rg -q '^\*$' deploy/compose/split/secrets/.gitignore
rg -q '^\*$' deploy/compose/full-stack/secrets/.gitignore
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
      | docker run --rm --interactive ghcr.io/yannh/kubeconform:v0.8.0 \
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
    caddy:2.10.2-alpine \
    caddy validate --config /etc/caddy/Caddyfile --adapter caddyfile
  echo "PASS: Caddyfile container"
else
  echo "SKIP: caddy not installed"
fi

if [[ "${KXED_DEPLOY_DOCKER:-0}" == "1" ]]; then
  require_command docker
  docker run --rm \
    --volume "$repo_root/deploy/ec2/nginx/nginx.conf:/etc/nginx/nginx.conf:ro" \
    nginx:1.29.1-alpine \
    nginx -t
  echo "PASS: nginx.conf container"
else
  echo "SKIP: nginx validation requires KXED_DEPLOY_DOCKER=1"
fi
