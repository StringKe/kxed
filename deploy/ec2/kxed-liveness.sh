#!/bin/sh
# 进程存活但不再应答 /healthz 时重启 kxed。应用不实现 sd_notify，systemd 的 WatchdogSec 无从喂狗。
set -eu

unit=kxed.service
grace_seconds=60

systemctl is-active --quiet "$unit" || exit 0
started="$(systemctl show "$unit" --property=ActiveEnterTimestamp --value)"
[ -n "$started" ] || exit 0
age=$(($(date +%s) - $(date -d "$started" +%s)))
[ "$age" -ge "$grace_seconds" ] || exit 0

# split public 与 background 的 /healthz 只在运维端口，其余 preset 在业务端口。
bind="${KXED__SERVER__MANAGEMENT__BIND:-${KXED__SERVER__HTTP__BIND:-127.0.0.1:8080}}"
if curl --fail --silent --output /dev/null --max-time 3 \
  --retry 2 --retry-delay 2 --retry-all-errors "http://${bind}/healthz"; then
  exit 0
fi
echo "kxed did not answer http://${bind}/healthz after 3 attempts; restarting ${unit}" >&2
# 探测期间运维可能已发起 stop：try-restart 不拉起已停的 unit，job-mode=fail 不取消排队中的 stop。
exec systemctl --job-mode=fail try-restart "$unit"
