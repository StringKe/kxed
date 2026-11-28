#!/bin/sh
# 轮换 PSK 时把只用于接收的第二把钥（64 位十六进制）写进 secrets/fabric_psk_accept 再运行本脚本，fabric.toml 随之带上 psk_accept；流程见 crates/runtime/docs/FABRIC-TRANSPORT.md「密钥轮换」。
case $0 in */*) here=${0%/*} ;; *) here=. ;; esac
exec "$here/../prepare-secrets.sh" split
