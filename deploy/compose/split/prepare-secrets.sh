#!/usr/bin/env bash
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd)"
cd "$root"
# 轮换 PSK 时把只用于接收的第二把钥（64 位十六进制）写进 secrets/fabric_psk_accept 再运行本脚本，fabric.toml 随之带上 psk_accept；流程见 docs/FABRIC-TRANSPORT.md「密钥轮换」。
exec cargo run --locked --quiet -p xtask -- compose-secrets split
