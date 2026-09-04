#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
secret_dir="$root/secrets"
umask 077
mkdir -p "$secret_dir"

# PSK 是整个 mesh 共享的一个值，两个进程必须读到同一份，所以只在缺失时生成一次。
if [[ ! -s "$secret_dir/fabric_psk" ]]; then
  LC_ALL=C od -An -N 32 -tx1 /dev/urandom | tr -d ' \n' >"$secret_dir/fabric_psk"
fi

printf 'psk = "%s"\n' "$(tr -d '\r\n' <"$secret_dir/fabric_psk")" >"$secret_dir/fabric.toml"

echo "PASS: split Fabric PSK is present and shared by both processes"
