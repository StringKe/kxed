# Docker Compose 部署

本目录用同一个 `examples/full-backend` image 展示普通单进程 backend、反向代理、执行面拆分和完整数据依赖。应用源码、binary 和 API 不随拓扑改变，也不公开执行类型选择器。

## 拓扑

| 目录 | 进程 | HTTP 和 WebSocket | 业务 TCP | 业务 UDP | Task 和 Cron |
|---|---|---|---|---|---|
| `n1` | 一个普通 backend | 应用直连 | 应用直连 | 应用直连 | 同一进程 |
| `nginx` | backend + NGINX | NGINX | NGINX stream | NGINX stream | backend |
| `caddy` | backend + stock Caddy | Caddy | 应用直连 | 应用直连 | backend |
| `split` | public + background | public 直连 | public 直连 | public 直连 | background |
| `full-stack` | backend + NGINX + PostgreSQL + Redis | NGINX | NGINX stream | NGINX stream | backend |

所有 public 端口默认只发布到 host 的 `127.0.0.1`。需要供局域网访问时，使用受控 firewall 或 load balancer，并在 Compose override 中显式修改 host IP。Fabric `7900/tcp` 和 gossip `7901/udp` 从不发布到 host。

## 启动

需要 Docker Engine 和 Docker Compose v2。每个拓扑从仓库根目录独立启动：

```bash
docker compose -f deploy/compose/n1/compose.yaml up --build --wait
curl --fail http://127.0.0.1:8080/readyz
docker compose -f deploy/compose/n1/compose.yaml down
```

将 `n1` 替换为 `nginx`、`caddy` 或 `split` 即可运行相应拓扑。`split` 与 `full-stack` 先运行各自的 `prepare-secrets.sh`；`deploy/compose/smoke.sh` 与 `validate.sh` 会自动执行这一步。同一时刻运行多个拓扑时，通过环境变量修改 host 端口：

```bash
KXED_HTTP_PORT=18080 \
KXED_TCP_PORT=19443 \
KXED_UDP_PORT=19444 \
docker compose -f deploy/compose/caddy/compose.yaml up --build --wait
```

`stock Caddy` 只代理 HTTP 和 WebSocket。业务 TCP 和 UDP 由应用直接发布，这是标准 Caddy 不安装第三方 L4 module 时的明确边界。NGINX 示例使用官方 stream module 代理 HTTP、WebSocket、TCP 和 UDP。

## Capability 配置

职责由统一 Config Repository 的 typed keys 决定，不向业务暴露节点类型：

| Config key | Environment key | 含义 |
|---|---|---|
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | 接收业务 HTTP、WebSocket、TCP 和 UDP |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | 执行 Normal Task 与 Map child |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | 拥有 At/After/Cron timer 与 Map coordinator |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | HTTP、health、readiness 和 metrics listener |
| `server.tcp.bind` | `KXED__SERVER__TCP__BIND` | 业务 TCP listener |
| `server.udp.bind` | `KXED__SERVER__UDP__BIND` | 业务 UDP listener |

普通 backend 把三个 capability 都设为 `true`。`split` 只把 public capability 放在 `public` 服务，把 Task execution 和 scheduling 放在 `background` 服务。两个服务仍使用相同 image；Event、配置、Plugin lifecycle 和 Fabric 编程模型不分叉。`split` 是两进程拓扑，两个服务都设置 `KXED__FABRIC__PLACEMENT__QUORUM: "2"`：任一进程失联时放置视图 degraded，Resident 与 Cron owner 判定返回 `Unavailable` 而不是制造双 owner。

`split` 另外演示两个生产安全特性。`prepare-secrets.sh` 生成一个 32 字节随机 PSK 并渲染成 `secrets/fabric.toml`，两个服务通过 Compose secret 挂到 `/run/kxed-config/fabric.toml` 并用 `KXED_CONFIG_DIR` 读取；仓库里不出现明文，`secrets/` 目录整体被 Git 忽略。两个服务同时设 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`，把 `/healthz`、`/readyz`、`/metrics` 移到运维端口，healthcheck 打这个端口，host 侧只把 `9090` 发布到 `127.0.0.1`。因此公网端口 `8080` 对这三个路径返回 404。启动前先生成密钥：

```bash
deploy/compose/split/prepare-secrets.sh
docker compose -f deploy/compose/split/compose.yaml up --build --wait
curl --fail http://127.0.0.1:9090/readyz
```

PSK 的安全属性、边界与轮换流程见 [`SECURITY.md`](../../SECURITY.md)。`public` 关掉 `tasks.execution`，因此预设已代为设置 `KXED__RESIDENTS__HOSTING__ENABLED=false`；若要把声明了 `#[resident]` 的应用部署到这套拓扑并让 Resident 落在 `public` 进程，必须同时打开 `tasks.execution`（否则该进程启动即失败），此时应重新评估是否还需要 `public`/`background` 的拓扑拆分。

N>1 preset 另外显式写出下面这些旋钮，取值就是框架默认值，改动只需要改这里：`KXED__FABRIC__DETECTOR__PHI_THRESHOLD`、`__GOSSIP_INTERVAL_MS` 与 `__DEAD_NODE_GRACE_SECS` 决定判死速度，判死太快会把一次 GC 停顿当成成员离开并触发全量实体迁移，太慢会让接管晚于业务可接受的时延；`KXED__FABRIC__SESSION__RETIRE_DEADLINE_MS` 是退休 mesh session 的清理上界，必须小于本拓扑的停机宽限；托管 Resident 的进程还写出 `KXED__RESIDENTS__PLACEMENT__CLAIM_CONCURRENCY`，它限制一次接管握手同时探测的前任数，再平衡时大量实体同时冷激活且各自向全部前任扇出，无上界会打爆对端 peer credit。`residents.call_retry.*` 不在部署资产里：它的合理取值由应用自己的调用 deadline 与 `residents.placement.lease_tick` 决定，属于应用配置。

进程内 cache 与 session store 在 N>1 下每个进程各存一份：cache 的命中率按进程数摊薄且一个进程上的失效到不了其他进程，session 更严重：同一个用户落到另一个进程就读不到自己的会话。因此组成 mesh 的 manifest 必须对 `KXED__CACHE__ALLOW_PROCESS_LOCAL_IN_CLUSTER` 与 `KXED__SESSION__ALLOW_PROCESS_LOCAL_IN_CLUSTER` 各写出一个显式取值，`tests/deploy/static.sh` 强制这一条。

`split` 只有 `public` 一个进程对外服务 HTTP，`background` 关掉了公网面，因此这套 preset 把两个开关都写成 `true`：每进程一份是被承认的语义。

split topology 使用确定的 bridge 地址作为 Fabric advertise 地址，默认 subnet 为 `172.31.0.0/24`。与本机网络冲突时必须同时覆盖 subnet 和两个地址：

```bash
KXED_COMPOSE_SUBNET=172.29.0.0/24 \
KXED_PUBLIC_IP=172.29.0.10 \
KXED_BACKGROUND_IP=172.29.0.11 \
docker compose -f deploy/compose/split/compose.yaml up --build --wait
```

## Full stack

`full-stack` 通过 Docker Compose secrets 向 Redis Plugin、Redis Session、Cache 和 SeaORM PostgreSQL 提供配置。`resources.mode=external` 让同一个 full-backend binary 把默认的 memory Session 与 SQLite 切换为 Redis Session 与 PostgreSQL；其他 topology 使用 `local`。`/plugins` 的路径、JSON shape、Session、Cache 和 database ping 语义不随 topology 改变，只有 `mode` 与 Redis 状态反映真实资源。应用仍只读取统一 Config Repository：`KXED_CONFIG_DIR=/run/kxed-config` 指向分别挂载的 typed TOML 文件，没有伪造的 `KXED_*_FILE` 配置入口。生成器只在 secret 不存在时创建随机值，权限受 `umask 077` 保护，生成文件被 Git 忽略：

```bash
deploy/compose/full-stack/prepare-secrets.sh
docker compose -f deploy/compose/full-stack/compose.yaml up --build --wait
cargo xtask protocol-smoke \
  --public-metrics-denied \
  --http-port 8080 \
  --tcp-port 9443 \
  --udp-port 9444
docker compose -f deploy/compose/full-stack/compose.yaml down
```

应用 image 把 owner 固定为非 root UID/GID `10001:10001`。`validate.sh` 以应用实际 UID 验证挂载文件可读；`smoke.sh full-stack` 还通过两次 `/plugins` 请求验证 Redis Session 从 1 递增到 2，并验证 Cache、Redis pool 和数据库 ping。readiness 只有在外部 plugin 全部 ready 后才通过。

该 topology 使用 tmpfs 数据目录，`down` 后不会保留 PostgreSQL 或 Redis 数据。它用于开发、Plugin contract test 和部署 smoke，不是持久数据库模板。生产环境应使用受管数据库、受管 Redis 和 secret manager，不要复制本机生成的 secret。

## Security 和退出

每个服务都固定非 root 用户、read-only root filesystem、`cap_drop: ALL`、`no-new-privileges`、有界 tmpfs、healthcheck 和 `20s` stop grace period。代理拒绝公开 `/metrics`；监控只能通过受控容器网络或应用内部 listener 抓取。

Compose 停止时先让入口停止接收流量，再向应用发送 SIGTERM。应用必须在 20s 内完成 readiness 下线、连接 drain、Task 接纳关闭和 Plugin 逆序 shutdown；内部 12s Plugin 加 3s Fabric deadline 之外保留 5s 容器调度余量：

```bash
docker compose -f deploy/compose/nginx/compose.yaml stop --timeout 20 nginx
docker compose -f deploy/compose/nginx/compose.yaml stop --timeout 20 app
docker compose -f deploy/compose/nginx/compose.yaml down
```

## 验证

Parser gate 会生成临时 full-stack secrets，再让 Docker Compose 规范化解析全部 topology：

```bash
deploy/compose/validate.sh
```

真实协议 smoke 会启动指定 topology，验证 HTTP、WebSocket、TCP、UDP、公开 metrics 策略和 SIGTERM：

```bash
deploy/compose/smoke.sh n1
deploy/compose/smoke.sh nginx
deploy/compose/smoke.sh caddy
deploy/compose/smoke.sh split
deploy/compose/smoke.sh full-stack
```
