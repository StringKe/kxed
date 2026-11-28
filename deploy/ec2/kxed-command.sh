#!/bin/sh
# 在 shell 里直接执行 binary 读不到 unit 的环境文件与工作目录，命令会连到另一份配置与 Task 存储。
# 命令进程用服务的凭据执行同一份代码，属性与 kxed.service 逐项相同，沙箱不放宽；改 unit 时同步这里。
set -eu

# 密码与 TOTP 提示不依赖控制终端；--pty 另让终端上的命令有自己的伪终端。按 systemd-run 手册，两个开关同用时 stdio 全是终端取 --pty，否则取 --pipe，管道与重定向不变。
exec systemd-run --quiet --pty --pipe --wait \
  --property=User=kxed \
  --property=Group=kxed \
  --property=StateDirectory=kxed \
  --property=StateDirectoryMode=0700 \
  --property=WorkingDirectory=/var/lib/kxed \
  --property=Environment=MALLOC_ARENA_MAX=2 \
  --property=EnvironmentFile=/etc/kxed/kxed.env \
  --property=LimitNOFILE=65536 \
  --property=NoNewPrivileges=true \
  --property=PrivateTmp=true \
  --property=ProtectHome=true \
  --property=ProtectSystem=strict \
  --property=ProtectKernelTunables=true \
  --property=ProtectKernelModules=true \
  --property=ProtectControlGroups=true \
  --property=RestrictSUIDSGID=true \
  --property=LockPersonality=true \
  --property=MemoryDenyWriteExecute=true \
  --property=RestrictRealtime=true \
  --property=SystemCallArchitectures=native \
  --property=UMask=0027 \
  /opt/kxed/bin/kxed-example-full-backend "$@"
