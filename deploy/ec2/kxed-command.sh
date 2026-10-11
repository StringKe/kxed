#!/bin/sh
# 在 shell 里直接执行 binary 读不到 unit 的环境文件与工作目录，命令会连到另一份配置与 Task 存储。
# 这里带上 kxed.service 的运行用户、工作目录与环境文件，命令进程与服务进程读同一份。
set -eu

exec systemd-run --quiet --pipe --wait \
  --property=User=kxed --property=Group=kxed \
  --property=WorkingDirectory=/var/lib/kxed \
  --property=EnvironmentFile=/etc/kxed/kxed.env \
  /opt/kxed/bin/kxed-full-backend "$@"
