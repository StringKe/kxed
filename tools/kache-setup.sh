#!/usr/bin/env bash
# 本机接入 kache 编译缓存，与 growth-workspace 共用同一份用户级配置（~/.config/kache/config.toml）与同一个 R2 桶。
# 已在 growth-workspace 跑过 `mise run rust:cache:setup` 的机器只会核对一遍。取不到 R2 凭据时只配本地缓存，构建照常。
set -euo pipefail

version="2.5.1"
op_item="op://auim42fnzcejxrjs6zm4uwohsm/gfjyd34msiwxkrvh4jpav7upn4"
profile="kache-r2"

if command -v mise >/dev/null 2>&1; then
  mise use -g "github:kunobi-ninja/kache@${version}"
  kache="$(mise where "github:kunobi-ninja/kache@${version}")/kache"
elif command -v cargo-binstall >/dev/null 2>&1; then
  cargo binstall -y --locked "kache@${version}"
  kache="$(command -v kache)"
else
  cargo install --locked "kache@${version}"
  kache="$(command -v kache)"
fi

if [[ "$("$kache" config get --global cache.remote.bucket 2>/dev/null || true)" == "" ]]; then
  access="" secret="" bucket="" endpoint=""
  for op in opx op; do
    command -v "$op" >/dev/null 2>&1 || continue
    if access="$("$op" read "$op_item/username" 2>/dev/null)" && secret="$("$op" read "$op_item/credential" 2>/dev/null)"; then
      bucket="$("$op" read "$op_item/bucket")"
      endpoint="$("$op" read "$op_item/endpoint")"
      break
    fi
    access="" secret=""
  done

  if [[ -n "$access" && -n "$secret" ]]; then
    credentials="${AWS_SHARED_CREDENTIALS_FILE:-$HOME/.aws/credentials}"
    mkdir -p "$(dirname "$credentials")"
    touch "$credentials"
    chmod 600 "$credentials"
    kept="$(awk -v p="[$profile]" '/^\[/{skip=($0==p)} !skip' "$credentials")"
    {
      [[ -n "$kept" ]] && printf '%s\n\n' "$kept"
      printf '[%s]\naws_access_key_id = %s\naws_secret_access_key = %s\n' "$profile" "$access" "$secret"
    } >"$credentials"
    "$kache" config set --global cache.remote.type s3
    "$kache" config set --global cache.remote.bucket "$bucket"
    "$kache" config set --global cache.remote.endpoint "$endpoint"
    "$kache" config set --global cache.remote.region auto
    "$kache" config set --global cache.remote.profile "$profile"
  else
    echo "1Password 里读不到 kache 的 R2 凭据，只用本地缓存" >&2
  fi
fi

"$kache" init --yes --no-shell --no-service
# init 写的是裸名 kache，会经 mise shim 解析；Cargo 在依赖源码目录里调 wrapper，带 mise.toml 的 crate（如 snow）会让 shim 报「未信任」，所以换成绝对路径。
cargo_config="${CARGO_HOME:-$HOME/.cargo}/config.toml"
sed -E -i.bak \
  -e "s#^(rustc-wrapper[[:space:]]*=[[:space:]]*\")[^\"]*\"#\1${kache}\"#" \
  -e "s#^(HOST_CC[[:space:]]*=[[:space:]]*\")[^\" ]* cc\"#\1${kache} cc\"#" \
  -e "s#^(HOST_CXX[[:space:]]*=[[:space:]]*\")[^\" ]* c\+\+\"#\1${kache} c++\"#" \
  "$cargo_config"
rm -f "$cargo_config.bak"
"$kache" doctor
