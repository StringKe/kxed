#!/usr/bin/env bash
# 由 static.sh source：Action 与镜像的固定方式、Dependabot 覆盖、Cargo 锁定、镜像 LABEL、cookie Secure 与 expected_nodes。

# tag 可以被改指向，只有完整 commit SHA 能保证每次运行的是审过的代码。
while IFS= read -r use; do
  action_ref="${use##*@}"
  if [[ "$use" != *@* ]] || ! [[ "$action_ref" =~ ^[0-9a-f]{40}$ ]]; then
    echo "FAIL: GitHub Action is not pinned to a full commit SHA: $use" >&2
    exit 1
  fi
done < <(rg --no-filename --only-matching 'uses:\s+[^[:space:]]+' .github/workflows)
require_match '^  - package-ecosystem: github-actions$' .github/dependabot.yml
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
# 用两遍纯字符串匹配代替 PCRE2 lookahead：未编译 pcre2 的 rg 遇到 `(?!...)` 直接报错，
# 而 `if rg ...; then` 吞掉这个退出码，让检查静默变成误报 PASS。
while IFS= read -r line; do
  if [[ "$line" != *"--locked"* ]]; then
    echo "FAIL: reproducible Cargo command must use --locked: $line" >&2
    exit 1
  fi
done < <(rg -n 'cargo (build|check|clippy|doc|test|nextest)' .github examples/full-backend/Dockerfile || true)
echo "PASS: Actions are SHA-pinned, Dependabot covers Actions and every digest-pinned image, and Cargo is locked"

for key in title source licenses version revision; do
  require_match "org\.opencontainers\.image\.$key=" examples/full-backend/Dockerfile
done
toolchain_channel="$(rg --no-filename --only-matching --replace '$1' '^channel = "([^"]+)"$' rust-toolchain.toml)"
require_match "^FROM rust:${toolchain_channel//./\\.}-bookworm@sha256:" examples/full-backend/Dockerfile
echo "PASS: the image carries OCI labels and builds with the pinned Rust toolchain $toolchain_channel"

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
