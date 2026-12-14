#!/usr/bin/env bash
# 由 static.sh source：入口代理（NGINX、Caddy、Ingress）的端口、缓冲、停机与上游空闲配置。

require_match 'server 127\.0\.0\.1:19443;' deploy/ec2/nginx/nginx.conf
require_match 'server 127\.0\.0\.1:19444;' deploy/ec2/nginx/nginx.conf
require_match '^        server 127\.0\.0\.1:9090 max_fails=0;$' deploy/ec2/nginx/nginx.conf
require_match 'reverse_proxy @ready 127\.0\.0\.1:9090$' deploy/ec2/caddy/Caddyfile
for nginx_config in deploy/compose/nginx/nginx.conf deploy/compose/full-stack/nginx.conf; do
  require_match '^        server app:9090 resolve;$' "$nginx_config"
done
require_match 'reverse_proxy @ready app:9090$' deploy/compose/caddy/Caddyfile
require_match 'proxy_timeout 60s;' deploy/ec2/nginx/nginx.conf
require_match '^worker_rlimit_nofile 65536;$' deploy/ec2/nginx/nginx.conf
require_match '^    worker_connections 16384;$' deploy/ec2/nginx/nginx.conf
require_match 'location = /metrics' deploy/ec2/nginx/nginx.conf
require_match 'access_log /var/log/nginx/access\.log combined buffer=64k flush=5s;' deploy/ec2/nginx/nginx.conf
for nginx_config in deploy/ec2/nginx/nginx.conf deploy/compose/nginx/nginx.conf deploy/compose/full-stack/nginx.conf; do
  require_match '^        keepalive_timeout 20s;$' "$nginx_config"
  require_match '^        listen 9443 so_keepalive=30s:10s:3;$' "$nginx_config"
  require_match '^            proxy_request_buffering off;$' "$nginx_config"
  require_match '^            proxy_max_temp_file_size 0;$' "$nginx_config"
  require_match '^    limit_conn_zone \x24binary_remote_addr zone=kxed_client:10m;$' "$nginx_config"
  require_match '^    limit_conn_zone \x24binary_remote_addr zone=kxed_tcp_client:10m;$' "$nginx_config"
  require_match '^    limit_conn_status 429;$' "$nginx_config"
  require_match '^            limit_conn kxed_client 256;$' "$nginx_config"
  require_match '^        limit_conn kxed_tcp_client 256;$' "$nginx_config"
done
require_match '^  ingressClassName: traefik$' deploy/k8s/ingress/resources/ingress.yaml
require_match '^    traefik\.ingress\.kubernetes\.io/router\.middlewares: kxed-kxed-client-limit@kubernetescrd$' deploy/k8s/ingress/resources/ingress.yaml
require_match '^    amount: 256$' deploy/k8s/ingress/resources/client-limit.yaml
require_no_match '^\s*(buffering|retry):' deploy/k8s/ingress/resources/client-limit.yaml
require_match 'inFlightReq\.amount: 256' deploy/k8s/README.md
require_match 'server\.http\.max_body_bytes' deploy/k8s/README.md
require_match '@metrics path /metrics' deploy/ec2/caddy/Caddyfile
require_match 'respond @metrics 404' deploy/ec2/caddy/Caddyfile
require_match '^LimitNOFILE=65536$' deploy/ec2/caddy/kxed.conf
require_match '^TimeoutStopSec=30s$' deploy/ec2/caddy/kxed.conf
require_match '^ExecStop=$' deploy/ec2/nginx/kxed.conf
require_match '^KillSignal=SIGQUIT$' deploy/ec2/nginx/kxed.conf
require_match '^TimeoutStopSec=30s$' deploy/ec2/nginx/kxed.conf
require_match '^\tgrace_period 15s$' deploy/ec2/caddy/Caddyfile
require_match '^\tgrace_period 15s$' deploy/compose/caddy/Caddyfile
# HTML 与反射输入同时出现时压缩长度会泄露密文（BREACH），两个 Caddyfile 都只压缩静态与结构化正文。
for caddyfile in deploy/ec2/caddy/Caddyfile deploy/compose/caddy/Caddyfile; do
  require_match '^\tencode zstd gzip \{$' "$caddyfile"
  require_match '^\t\t\theader Content-Type application/json\*$' "$caddyfile"
  require_match '^\t\t\theader Content-Type image/svg\+xml\*$' "$caddyfile"
  require_no_match 'text/html' "$caddyfile"
done

# 应用先关的空闲连接被入口复用时，短于应用的读头时限避免非幂等请求重试。
require_match '^\t\t\t\tkeepalive 20s$' deploy/ec2/caddy/Caddyfile
require_match '^\t\t\t\tkeepalive 20s$' deploy/compose/caddy/Caddyfile
require_match '^        listen \[::\]:9443 so_keepalive=30s:10s:3;$' deploy/ec2/nginx/nginx.conf
if rg -n 'server 127\.0\.0\.1:944[34];' deploy/ec2/nginx/nginx.conf; then
  echo "FAIL: NGINX upstream ports must not conflict with public listen ports" >&2
  exit 1
fi
if rg -n 'fail_duration|max_fails' deploy/ec2/caddy/Caddyfile deploy/compose/caddy/Caddyfile; then
  echo "FAIL: Caddy must not passively eject its single upstream" >&2
  exit 1
fi
require_match 'forwardingTimeouts\.idleConnTimeout: 20s' deploy/k8s/README.md
require_match '^    idleConnTimeout: 20s$' deploy/k8s/ingress/resources/upstream-transport.yaml
