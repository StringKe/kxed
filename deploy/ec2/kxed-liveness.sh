#!/bin/sh
# 与进程内原生 `sd_notify` `WatchdogSec=30s` 互补：定时探测运维端口 `/healthz`，覆盖 HTTP 监听层假死场景。
set -eu

unit=kxed.service
grace_seconds=60

systemctl is-active --quiet "$unit" || exit 0
started="$(systemctl show "$unit" --property=ActiveEnterTimestamp --value)"
[ -n "$started" ] || exit 0
age=$(($(date +%s) - $(date -d "$started" +%s)))
[ "$age" -ge "$grace_seconds" ] || exit 0

bind="${KXED__SERVER__MANAGEMENT__BIND:?every preset sets KXED__SERVER__MANAGEMENT__BIND}"
if curl --fail --silent --output /dev/null --max-time 3 \
  --retry 2 --retry-delay 2 --retry-all-errors "http://${bind}/healthz"; then
  exit 0
fi
echo "kxed did not answer http://${bind}/healthz after 3 attempts; restarting ${unit}" >&2
# 探测期间运维可能已发起 stop：try-restart 不拉起已停的 unit，job-mode=fail 不取消排队中的 stop。
exec systemctl --job-mode=fail try-restart "$unit"
