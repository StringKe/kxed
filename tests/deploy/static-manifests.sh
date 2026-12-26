#!/usr/bin/env bash
# 由 static.sh source：镜像的固定方式、Cargo 锁定、镜像 LABEL、cookie Secure 与 expected_nodes。

# 脚本镜像按 digest 固定，与 compose 同仓库的引用必须逐字一致，compose 升级时这里随之失败。
while IFS= read -r assignment; do
  pinned="${assignment#*=\"}"
  pinned="${pinned%\"}"
  if [[ "$pinned" != *@sha256:* ]] || { rg -q -F -- "image: ${pinned%%[:@]*}:" deploy && ! rg -q -F -- "image: $pinned" deploy; }; then
    echo "FAIL: $assignment must be pinned by digest and match the compose reference" >&2
    exit 1
  fi
done < <(rg --no-filename '^[a-z]+_image=' tests/deploy/*.sh)
# 用两遍纯字符串匹配代替 PCRE2 lookahead：未编译 pcre2 的 rg 遇到 `(?!...)` 直接报错，
# 而 `if rg ...; then` 吞掉这个退出码，让检查静默变成误报 PASS。
while IFS= read -r line; do
  if [[ "$line" != *"--locked"* ]]; then
    echo "FAIL: reproducible Cargo command must use --locked: $line" >&2
    exit 1
  fi
done < <(rg -n 'cargo (build|check|clippy|doc|test|nextest)' examples/full-backend/Dockerfile || true)
echo "PASS: script images match the compose references, and Cargo is locked"

for key in title source licenses version revision; do
  require_match "org\.opencontainers\.image\.$key=" examples/full-backend/Dockerfile
done
toolchain_channel="$(rg --no-filename --only-matching --replace '$1' '^channel = "([^"]+)"$' rust-toolchain.toml)"
escaped_toolchain="${toolchain_channel//./\\.}"
if ! rg -q -- "^FROM rust:${escaped_toolchain}-bookworm@sha256:" examples/full-backend/Dockerfile \
  && ! { rg -q -- '^FROM rust:[0-9]+\.[0-9]+\.[0-9]+-bookworm@sha256:' examples/full-backend/Dockerfile \
    && rg -q -- "^ARG RUST_TOOLCHAIN=${escaped_toolchain}$" examples/full-backend/Dockerfile \
    && rg -q -- 'rustup toolchain install "\$\{RUST_TOOLCHAIN\}"' examples/full-backend/Dockerfile; }; then
  echo "FAIL: examples/full-backend/Dockerfile must build with pinned Rust toolchain $toolchain_channel" >&2
  exit 1
fi
echo "PASS: the image carries OCI labels and builds with the pinned Rust toolchain $toolchain_channel"

dockerfile=examples/full-backend/Dockerfile
if ! IFS= read -r first_line <"$dockerfile" || [[ "$first_line" != "# syntax=docker/dockerfile:"*@sha256:* ]]; then
  echo "FAIL: $dockerfile must start with a digest-pinned # syntax=docker/dockerfile directive" >&2
  exit 1
fi
for cache in /src/target /usr/local/cargo/registry /usr/local/cargo/git; do
  require_match "--mount=type=cache,target=${cache},sharing=locked" "$dockerfile"
done
if rg -n '^COPY --from=' "$dockerfile" | rg -v -- '--from=builder /out/'; then
  echo "FAIL: the runtime stage must copy build outputs only from /out, the cache-mounted target is not in the builder image" >&2
  exit 1
fi
echo "PASS: the image build uses BuildKit cache mounts and copies only installed outputs"

# 自有应用照抄的模板不 pin digest，但工具链版本、锁定构建与缓存挂载要跟着仓库走，升级工具链时这里随之失败。
template=deploy/template/Dockerfile
require_match "^FROM rust:${toolchain_channel//./\\.}-bookworm AS builder$" "$template"
require_match 'cargo build --locked --release' "$template"
for cache in /src/target /usr/local/cargo/registry /usr/local/cargo/git; do
  require_match "--mount=type=cache,target=${cache},sharing=locked" "$template"
done
if rg -n '^EXPOSE .*9090' "$template" examples/full-backend/Dockerfile; then
  echo "FAIL: the unauthenticated management port 9090 must not be in EXPOSE" >&2
  exit 1
fi
echo "PASS: the Dockerfile template builds with toolchain $toolchain_channel, --locked and cache mounts, and keeps 9090 out of EXPOSE"

# image 里不写 policy 与放行键：漏写的部署不会静默按 peer 或无 SecurityPlugin 运行；两者只出现在构建期预检那一条 RUN 上。
policy_key=KXED__SECURITY__TRUSTED_PROXY__POLICY
if rg -n "^ENV .*$policy_key|^\s+$policy_key=" "$template"; then
  echo "FAIL: $template must not bake $policy_key into the image; SecurityPlugin apps set it only on the config-check RUN line" >&2
  exit 1
fi
require_match '^RUN KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=true /usr/local/bin/my-app config check$' "$template"
if rg -n '^ENV .*ALLOW_WITHOUT_SECURITY|^ +KXED__SERVER__HTTP__ALLOW_WITHOUT_SECURITY=' "$template"; then
  echo "FAIL: $template must not bake server.http.allow_without_security into the image; deploy manifests set it explicitly" >&2
  exit 1
fi
template_ignore=deploy/template/.dockerignore
if [[ ! -f "$template_ignore" ]]; then
  echo "FAIL: $template needs a $template_ignore copied alongside it" >&2
  exit 1
fi
for entry in '^\.git$' '^\*\*/target$' '^\*\*/kxed-tasks\.sqlite\*$' '^\*\*/\.env$' '^\*\*/\.env\.\*$' '^config/environments/local$'; do
  require_match "$entry" "$template_ignore"
done
# 基础配置随 COPY config 进镜像；示例只在 local overlay 里写 policy，照抄的应用才不会把 peer 带进镜像。
for base in examples/*/config/security.toml; do
  [[ -f "$base" ]] || continue
  if rg -n '^\s*policy\s*=' "$base"; then
    echo "FAIL: $base is copied into images; write trusted_proxy.policy in config/environments/local/security.toml instead" >&2
    exit 1
  fi
done
echo "PASS: the Dockerfile template keeps allow_without_security and trusted_proxy.policy out of the image and ships a .dockerignore"

# 公网绑定且 trusted_proxy 未声明时进程拒绝启动；full-backend 每个拓扑的 kxed 容器都写明按对端还是按转发头计限流 key。
# 通用模板不带任何 plugin 的键，没编入 SecurityPlugin 的自有应用才能直接复用；注册了的应用在自己的叠加层里写 policy。
for template in deploy/compose/n1/compose.yaml deploy/k8s/template/workload/deployment.yaml; do
  if rg -n 'KXED__(SECURITY|SESSION|AUTH)__' "$template"; then
    echo "FAIL: $template is a generic template and must not carry plugin configuration" >&2
    exit 1
  fi
done
while IFS= read -r manifest; do
  services="$(rg -c 'image: \$\{KXED_IMAGE' "$manifest" || true)"
  policies="$({ rg --no-filename "^\s+$policy_key: (peer|forwarded_headers)$" "${manifest%/*}" -g '*.yaml' || true; } | wc -l | tr -d ' ')"
  if [[ "${services:-0}" != "${policies:-0}" ]]; then
    echo "FAIL: ${manifest%/*} must set $policy_key on each of its ${services:-0} kxed services" >&2
    exit 1
  fi
done < <(rg --files deploy/compose -g 'compose.yaml')
while IFS= read -r manifest; do
  if ! rg -U -q "name: $policy_key\n\s+value: (peer|forwarded_headers)\n" "$manifest"; then
    echo "FAIL: $manifest must set $policy_key explicitly" >&2
    exit 1
  fi
done < <(rg --files deploy/k8s -g '*deployment.yaml' -g '!**/template/**' && echo deploy/k8s/full-backend/kustomization.yaml)
if rg -n 'SERVER__(TCP|UDP)__BIND|RESOURCES__MODE|resources\.toml|ALLOW_PROCESS_LOCAL_IN_CLUSTER|PER_PROCESS_IN_CLUSTER' deploy tests/deploy -g '!*.md' -g '!static-manifests.sh'; then
  echo "FAIL: deployment assets use retired keys; use server.<tcp|udp>.listeners.main.bind and fabric.allow_process_local" >&2
  exit 1
fi
echo "PASS: every kxed workload declares its trusted proxy policy and no retired configuration key remains"

require_match '^secure = true$' examples/full-backend/config/environments/production/session.toml
echo "PASS: the production config marks the session cookie Secure"

# seeds 非空时 quorum 由 expected_nodes 推出，缺它进程拒绝启动；manifest 只写规模，不另写 quorum，扩缩容只改一个值。
if rg -n 'KXED__FABRIC__PLACEMENT__QUORUM' deploy/compose deploy/k8s deploy/ec2 -g '*.yaml' -g '*.yml' -g '*.env'; then
  echo "FAIL: deploy manifests must derive fabric.placement.quorum from expected_nodes instead of declaring it" >&2
  exit 1
fi
mesh_seeds='([:=][^\S\n]*|\n\s*value:[^\S\n]*)"?[A-Za-z0-9]'
expected_nodes='([:=][^\S\n]*|\n\s*value:[^\S\n]*)"?[1-9]'
while IFS= read -r manifest; do
  rg -U -q "KXED__FABRIC__SEEDS$mesh_seeds" "$manifest" || continue
  if ! rg -U -q "KXED__FABRIC__PLACEMENT__EXPECTED_NODES$expected_nodes" "$manifest"; then
    echo "FAIL: $manifest joins a mesh without declaring fabric.placement.expected_nodes" >&2
    exit 1
  fi
done < <(rg --files deploy/compose deploy/k8s deploy/ec2 -g '*.yaml' -g '*.yml' -g '*.env')
echo "PASS: clustered manifests declare fabric.placement.expected_nodes"
