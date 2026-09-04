# EC2 部署

这里部署同一个 `kxed-full-backend` 二进制。N=1 和 N>1 的业务代码、API 与 artifact 相同，环境文件只声明监听和私网成员拓扑；新增 EC2 只是在负载均衡器后增加执行面。示例假定 Debian 或 Ubuntu、systemd，以及私有 VPC DNS。

## 安装应用

在发布构建机执行：

```bash
cargo build --locked --release -p kxed-example-full-backend
binary_sha256="$(sha256sum target/release/kxed-full-backend | awk '{print $1}')"
printf '%s  /opt/kxed/bin/kxed-full-backend\n' "$binary_sha256" > kxed.sha256
```

把 `kxed.sha256` 与 binary 一起作为同一 release artifact 发布。systemd 在每次启动前执行 `sha256sum --check`，checksum 不一致或文件缺失时拒绝启动；不要从实例本地重新编译不同产物。

在每台 EC2 创建系统用户并安装相同产物：

```bash
sudo useradd --system --home /nonexistent --shell /usr/sbin/nologin kxed
sudo install -d -o root -g root -m 0755 /opt/kxed/bin /etc/kxed
sudo install -o root -g root -m 0755 target/release/kxed-full-backend /opt/kxed/bin/
sudo install -o root -g root -m 0644 kxed.sha256 /etc/kxed/kxed.sha256
sudo sha256sum --check /etc/kxed/kxed.sha256
sudo install -o root -g root -m 0644 deploy/ec2/kxed.service /etc/systemd/system/
```

选择拓扑和入口后，把下表对应的环境文件安装为 `/etc/kxed/kxed.env`：

| 拓扑 | 进程职责 | 环境文件 | 公网入口 |
|---|---|---|---|
| N=1 | 普通 backend，NGINX | `kxed-n1-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| N=1 | 普通 backend，stock Caddy | `kxed-n1-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| app N>1 | 普通 backend，NGINX | `kxed-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| app N>1 | 普通 backend，stock Caddy | `kxed-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| split | public，NGINX | `kxed-public-nginx.env` | NGINX 代理 HTTP、WS、TCP、UDP |
| split | public，stock Caddy | `kxed-public-caddy.env` | Caddy 代理 HTTP、WS；TCP、UDP 直连或经 NLB |
| split | background | `kxed-background.env` | 不加入公网 target group，不运行 NGINX 或 Caddy |

所有文件都选择 `KXED_ENV=production`，并且只使用统一的 `KXED__<namespace>__<path>` 环境变量。app preset 故意不写 capability 开关，以使用框架的普通 backend 默认值；split preset 的开关如下：

| preset | `server.public.enabled` | `tasks.execution.enabled` | `tasks.scheduling.enabled` |
|---|---|---|---|
| app | 默认 `true` | 默认 `true` | 默认 `true` |
| public | `true` | `false` | `false` |
| background | `false` | `true` | `true` |

每台实例都运行同一个 binary。五个 distributed preset 另外设置 `KXED_CONFIG_DIR=/etc/kxed/config`，Fabric 预共享密钥由运维放进该目录的 TOML 文件，env 文件本身不承载密钥：

```bash
sudo install -d -o root -g kxed -m 0750 /etc/kxed/config
printf 'psk = "%s"\n' "$(openssl rand -hex 32)" \
  | sudo install -o root -g kxed -m 0640 /dev/stdin /etc/kxed/config/fabric.toml
```

同一执行面的全部实例必须写入同一个值。这条路径是 fail-open 的：`kxed.service` 是全部 preset 共用的一份 unit，文件缺失时 config loader 直接跳过该目录，进程照常以没有认证的 mesh 启动。检测依赖 `kxed_fabric_gossip_auth_reject_total` 与对应告警规则，密钥的安全属性、边界与轮换流程见 [`SECURITY.md`](../../SECURITY.md)。

三个拆分角色 preset（`kxed-public-nginx.env`、`kxed-public-caddy.env`、`kxed-background.env`）还设置 `KXED__SERVER__MANAGEMENT__BIND=127.0.0.1:9090`，本机 Prometheus agent 与 target group health check 都改用这个只在 loopback 的运维端口。两个 `public` preset 的业务端口 `8080` 对 `/healthz`、`/readyz`、`/metrics` 返回 404；`kxed-background.env` 关闭了公开连接，它的 `8080` 也绑在 loopback 并同样提供这三个路径。

N=1 文件把 Fabric 和 gossip 留在 loopback，seeds 为空，可以直接作为普通 backend 使用。N>1 文件中的 `10.0.1.10` 必须改为当前实例的私网地址，`kxed-seed.internal` 必须解析到至少一个存活 seed 的私网地址。`KXED__FABRIC__CLUSTER__ADVERTISE` 和 `KXED__FABRIC__GOSSIP__ADVERTISE` 只能发布其他实例可达的私网地址，不能发布 `0.0.0.0`、`127.0.0.1` 或公网反向代理地址。

```bash
sudo install -o root -g kxed -m 0640 deploy/ec2/kxed-n1-nginx.env /etc/kxed/kxed.env
sudo systemctl daemon-reload
sudo systemctl enable --now kxed
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
curl --fail --silent http://127.0.0.1:8080/metrics | grep '^kxed_ready 1$'
systemctl show kxed -p LimitNOFILE -p TimeoutStopUSec
systemctl cat kxed | grep '^KillSignal=SIGTERM$'
systemctl cat kxed | grep '^ExecStartPre=/usr/bin/sha256sum --check /etc/kxed/kxed.sha256$'
```

`LimitNOFILE` 必须是 `65536`，`TimeoutStopUSec` 必须是 `20s`。替换 binary 时必须在同一次维护操作中安装对应的 `/etc/kxed/kxed.sha256`，再 restart；checksum 门禁失败时保留旧进程或保持服务停止，不能跳过 `ExecStartPre`。主机 Prometheus agent 只抓 loopback metrics：`app` 与 N=1 preset 抓 `8080`，三个拆分角色 preset 抓 `9090`；两个端口都不加入公网 Security Group 或 load balancer target group。

普通 `app` preset 不设置 capability 开关，框架默认同时开启公网连接、Task executor 和 Cron scheduler。`split` 中，public preset 通过 `KXED__TASKS__EXECUTION__ENABLED=false` 和 `KXED__TASKS__SCHEDULING__ENABLED=false` 只持有公网协议连接，并已代为设置 `KXED__RESIDENTS__HOSTING__ENABLED=false`；background preset 通过 `KXED__SERVER__PUBLIC__ENABLED=false` 只执行 Task 和 Cron。两组仍运行同一个二进制和同一份业务代码。若要把声明了 `#[resident]` 的应用部署为 public preset 并让 Resident 落在该进程，必须同时打开 `tasks.execution`（否则该进程启动即失败），此时应重新评估是否还需要这套拆分。

N>1 preset 另外显式写出下面这些旋钮，取值就是框架默认值，改动只需要改这里：`KXED__FABRIC__DETECTOR__PHI_THRESHOLD`、`__GOSSIP_INTERVAL_MS` 与 `__DEAD_NODE_GRACE_SECS` 决定判死速度，判死太快会把一次 GC 停顿当成成员离开并触发全量实体迁移，太慢会让接管晚于业务可接受的时延；`KXED__FABRIC__SESSION__RETIRE_DEADLINE_MS` 是退休 mesh session 的清理上界，必须小于本拓扑的停机宽限；托管 Resident 的进程还写出 `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY`，它限制一次接管握手同时探测的前任数，再平衡时大量实体同时冷激活且各自向全部前任扇出，无上界会打爆对端 peer credit。`residents.call_retry.*` 不在部署资产里：它的合理取值由应用自己的调用 deadline 与 `residents.placement.lease_tick` 决定，属于应用配置。

进程内 cache 与 session store 在 N>1 下每个进程各存一份：cache 的命中率按进程数摊薄且一个进程上的失效到不了其他进程，session 更严重：同一个用户落到另一个进程就读不到自己的会话。因此组成 mesh 的 manifest 必须对 `KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER` 与 `KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER` 各写出一个显式取值，`tests/deploy/static.sh` 强制这一条。

EC2 的 `EnvironmentFile` 只接受严格的 `KEY=value`，不能写注释，因此这些取值的含义只在本文件里说明。多实例对外服务 HTTP 的 `kxed-*-nginx.env` 与 `kxed-*-caddy.env` 写 `KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER=false`：接真实流量前必须把 session 切到 `resources.mode=external` 的 Redis store。不对外服务 HTTP 的 `kxed-background.env` 写 `true`。N=1 preset 不加这些键。

## NGINX：HTTP、WebSocket、TCP 和 UDP

NGINX 的 HTTP proxy 自动转发 WebSocket upgrade；`stream` 同时代理业务 TCP 和 UDP。应用的业务 TCP、UDP 分别监听 loopback `19443`、`19444`，NGINX 独占公网 `9443`、`9444`，避免同一主机上的 wildcard/loopback bind 冲突。UDP session 不设置 `proxy_responses` 上限；应用地址映射空闲 30s，NGINX 使用严格更长的 `proxy_timeout 60s` 保持入口映射，因此 `bind_addr` 后的服务端 push 可在应用活动期内返回客户端。配置固定 `worker_rlimit_nofile 65536` 和每 worker 16384 connections，避免 proxy 的 client/upstream 双 fd 在框架 4096 连接上限之前成为单 worker 瓶颈。发行版必须包含 `ngx_stream_proxy_module`，该模块不是所有 NGINX 构建的默认模块。安装后先检查：

```bash
nginx -V 2>&1 | grep -- --with-stream
sudo nginx -t -c "$PWD/deploy/ec2/nginx/nginx.conf"
```

将配置安装后验证并 reload NGINX：

```bash
sudo install -o root -g root -m 0644 deploy/ec2/nginx/nginx.conf /etc/nginx/nginx.conf
sudo nginx -t
sudo systemctl enable nginx
sudo systemctl reload-or-restart nginx
```

公网端口是 `80/tcp`、`9443/tcp`、`9444/udp`；应用 upstream 是 loopback `8080/tcp`、`19443/tcp`、`19444/udp`。公开 `/metrics` 固定返回 404，主机 Prometheus agent 从 `http://127.0.0.1:8080/metrics` 抓取。示例 NGINX 配置是明文 HTTP 和 L4 passthrough。生产 HTTP TLS 必须在 NGINX 或上游 LB 终止；业务 TCP、UDP 的机密性和认证由业务协议或前置 L4 TLS 设施提供。

NGINX stream 官方文档：

- https://nginx.org/en/docs/stream/ngx_stream_core_module.html
- https://nginx.org/en/docs/stream/ngx_stream_proxy_module.html

## Stock Caddy：HTTP 和 WebSocket

Stock Caddy 的 `reverse_proxy` 原生支持 WebSocket，但不提供通用 TCP/UDP L4 proxy。本目录不依赖第三方 Caddy module。Caddy route 对公开 `/metrics` 返回 404，监控仍直接抓 loopback 应用端口。`KXED_SITE_ADDRESS` 默认是可本地验证的 `http://localhost`；生产设为真实 DNS 名，例如 `api.example.com`，Caddy 会自动申请和续期 HTTPS 证书。安装 Caddyfile、环境文件和 systemd drop-in 后执行：

```bash
sudo install -o root -g caddy -m 0640 deploy/ec2/caddy/caddy.env /etc/caddy/kxed.env
sudo install -o root -g root -m 0644 deploy/ec2/caddy/Caddyfile /etc/caddy/Caddyfile
sudo install -d -o root -g root -m 0755 /etc/systemd/system/caddy.service.d
sudo install -o root -g root -m 0644 deploy/ec2/caddy/kxed.conf /etc/systemd/system/caddy.service.d/kxed.conf
sudo systemctl daemon-reload
caddy validate --config deploy/ec2/caddy/Caddyfile --adapter caddyfile
sudo systemctl enable caddy
sudo systemctl reload-or-restart caddy
```

Caddy systemd drop-in 同样固定 `LimitNOFILE=65536`，安装后用 `systemctl show caddy -p LimitNOFILE` 确认生效。

使用 `kxed-n1-caddy.env` 或 `kxed-caddy.env` 时，HTTP 只在 loopback 交给 Caddy，业务 TCP `9443/tcp` 和 UDP `9444/udp` 由应用直接监听实例网卡。多实例时把这两个端口放进 AWS Network Load Balancer 的 TCP、UDP target group。UDP target group 的健康检查必须使用 TCP、HTTP 或 HTTPS，可使用业务 TCP `9443`；HTTP `/readyz` 仅在允许 NLB 到 `8080` 时使用。

Caddy WebSocket 行为见 https://caddyserver.com/docs/caddyfile/directives/reverse_proxy 。AWS NLB 的 TCP/UDP target group 见 https://docs.aws.amazon.com/elasticloadbalancing/latest/network/load-balancer-target-groups.html 。

## Security Group

N>1 应用实例的最小入站规则：

| 端口 | 协议 | 来源 | 用途 |
|---|---|---|---|
| `80` 或 `443` | TCP | ALB、NLB 或允许的客户端 CIDR | HTTP 和 WebSocket |
| `9443` | TCP | NLB security group 或允许的客户端 CIDR | 业务 TCP、UDP target 健康检查 |
| `9444` | UDP | NLB security group 或允许的客户端 CIDR | 业务 UDP |
| `7900` | TCP | kxed 实例 security group 自引用 | Fabric session |
| `7901` | UDP | kxed 实例 security group 自引用 | 成员 gossip |

N=1 环境文件把 `7900/7901` 留在 loopback，不创建这两条入站规则。N>1 的 `7900/7901` 不得对 `0.0.0.0/0` 开放。SSH 只允许管理网段；使用 SSM Session Manager 时不需要入站 SSH。NLB 是否保留客户端 IP 会改变 target security group 的来源匹配，按 target group 配置选择 NLB security group 引用或客户端 CIDR。AWS 规则语义见 https://docs.aws.amazon.com/vpc/latest/userguide/security-group-rules.html 。

## 上线验证

先在实例 loopback 验证应用，再验证公开 proxy。NGINX 和默认本地 Caddy 都监听 `80/tcp`，公开 `/metrics` 必须保持 404：

```bash
curl --fail http://127.0.0.1:8080/healthz
curl --fail http://127.0.0.1:8080/readyz
curl --fail --silent http://127.0.0.1:8080/metrics | grep '^kxed_fabric_live_nodes '
test "$(curl --silent --output /dev/null --write-out '%{http_code}' http://127.0.0.1/metrics)" = 404
sudo ss -lntup | grep -E ':(80|7900|7901|9443|9444|19443|19444)[[:space:]]'
```

NGINX 形状应看到 public `80/9443/9444` 和 loopback upstream `8080/19443/19444`；Caddy 形状应看到 public `80/9443/9444` 和 loopback `8080`。三个拆分角色 preset 另有 loopback `9090`，上面三条 loopback `curl` 需要相应改用 `http://127.0.0.1:9090`。`7900/7901` 可以监听实例网卡，但必须由 Security Group 自引用规则证明只在同一应用执行面可达。target group 的 health check 使用公开 `/readyz` 或受控 health port，不能用 `/healthz` 代替 readiness。

## 发布和退出

发布 app 或 public 实例时，先从所有 target group 注销目标并等待 AWS 把目标置为 draining，确认不再接收新请求后再停止进程。需要保留活动 UDP reply 映射时，等待时间至少覆盖 NGINX 的 60s UDP timeout。background 不在公网 target group，可直接进入进程退出流程。systemd 发送 SIGTERM，应用关闭 admission，在 12 秒绝对窗口内 drain Plugin 与 Task graph，再用独立的 3 秒窗口关闭 Fabric session；未到期的定时项不做跨进程 handoff，越窗才到期的会被结算为 `Cancelled`。`TimeoutStopSec=20s` 比内部最坏 deadline 多 5 秒余量。只有进程正常退出后才能终止EC2：

```bash
sudo systemctl stop kxed
systemctl is-active kxed || true
systemctl show kxed -p Result -p ExecMainStatus
journalctl -u kxed --since "10 minutes ago"
```

## 回到 N=1

N=1 rollback 不切换 binary、业务 API 或 feature。目标状态是一个使用默认 capability 的 app 实例、`KXED__FABRIC__SEEDS=` 为空、没有仍运行的 peer：

1. 先确认要求持久接纳的业务已使用 durable outbox 和幂等键。滚动替换、SIGTERM 超时或实例故障都可能丢失内存态的 Task 与未到期定时项。
2. 从 target group 注销全部实例并等待 draining；选择一个保留实例，停止其余 app、public 和 background 进程，并从 seed DNS 中移除这些 peer。
3. 在保留实例安装与入口匹配的 `kxed-n1-nginx.env` 或 `kxed-n1-caddy.env`。它们依赖默认 capability，使用 loopback Fabric 和空 seeds；split 不能只保留 public 或 background，必须转换为普通 app preset。
4. 重启保留实例，确认 readiness、成员数和 session 数后再把它注册回 target group。

```bash
sudo systemctl restart kxed
curl --fail http://127.0.0.1:8080/readyz
curl --fail http://127.0.0.1:8080/metrics | grep '^kxed_fabric_live_nodes 1$'
curl --fail http://127.0.0.1:8080/metrics | grep '^kxed_fabric_sessions 0$'
```

扩回 N>1 时再恢复私网 seed 记录和非空 `KXED__FABRIC__SEEDS`，启动其他相同 binary，并等待所有实例成员视图收敛后加入 target group。各 env 文件的 `KXED__FABRIC__PLACEMENT__QUORUM` 按同一执行面的实例总数取 `N/2 + 1`：示例 `kxed-caddy.env`、`kxed-nginx.env` 为 `2`（2 到 3 个 app 实例），`kxed-public-*.env` 与 `kxed-background.env` 为 `3`（public 与 background 合计 4 到 5 个实例）。实例数变化时同步改 quorum；quorum 大于实际实例数时放置视图 degraded，Resident 与 Cron owner 判定返回 `Unavailable`。

配置和入口静态校验由 `tests/deploy/static.sh` 执行。Prometheus 抓取、告警规则和处置合同见 [`deploy/observability`](../observability/README.md)。

构建 full-backend image 后，可以真实并行启动应用与 NGINX、stock Caddy，验证 HTTP、WebSocket、TCP、UDP request/reply 与 UDP Presence push、Task push、result dispatch、公开 metrics 拒绝、端口所有权和 SIGTERM：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
tests/deploy/ec2-proxy-smoke.sh
```
