# Docker Compose 部署

本目录使用同一个 `examples/full-backend` 镜像在单机提供单进程直连、反向代理、执行面拆分与完整外部存储五套参考拓扑，其中 `n1/compose.yaml` 可直接作为自有应用的通用单进程模板。

## 拓扑

| 目录 | 容器组成 | HTTP 与 WebSocket | 业务 TCP | 业务 UDP | Task 与 Cron |
| --- | --- | --- | --- | --- | --- |
| `n1` | 单进程 backend（`n1/compose.yaml` + `n1/full-backend.yaml`） | 应用直连 | 应用直连 | 应用直连 | 同一进程 |
| `nginx` | backend + NGINX | NGINX | NGINX stream | NGINX stream | backend |
| `caddy` | backend + stock Caddy | Caddy | 应用直连 | 应用直连 | backend |
| `split` | `public` + `background` + PostgreSQL 18 | `public` 直连 | `public` 直连 | `public` 直连 | `background` |
| `full-stack` | backend + NGINX + PostgreSQL 18 + Redis | NGINX | NGINX stream | NGINX stream | backend |

端口暴露与数据卷约定：

- **默认仅绑回环**：所有业务端口默认绑定宿主机 `127.0.0.1`（对外开放需在 override 显式改宿主机 IP 并配合防火墙）；Fabric `7900/tcp` 与 gossip `7901/udp` 从不发布到宿主机。
- **通用模板边界**：自有应用设置 `KXED_IMAGE` 后可直接复用 `n1/compose.yaml`（见 [改造清单](../README.md#改造清单)）；`cargo xtask compose-contract` 单独校验该模板不得混入 `security`、`session`、`auth` 键或具名 TCP/UDP 监听。
- **持久化命名卷**：`n1`、`nginx`、`caddy` 将命名卷挂在 `/var/lib/kxed` 保存 `tasks.sqlite`；`split` 与 `full-stack` 将命名卷挂在 `/var/lib/postgresql`（PostgreSQL 18 数据目录为 `/var/lib/postgresql/18/docker`，支持同卷 `pg_upgrade`）。执行 `down` 保留数据，`down --volumes` 会清空全部卷，仅用于测试清理。

## 启动

前置条件：已安装 Docker Engine、Docker Compose v2 与 `openssl`。在仓库根目录生成必填密钥并拉起拓扑：

```bash
# 1. 生成 JWT 密钥与应用主密钥，启动 n1 拓扑并验证就绪
key_file="$(mktemp)"
openssl rand -base64 48 | tr -d '\n' >"$key_file"
export KXED__AUTH__JWT__SECRET="$(cat "$key_file")"
export KXED__APP__KEY="$(openssl rand 64 | base64 | tr -d '\n')"
n1=(-f deploy/compose/n1/compose.yaml -f deploy/compose/n1/full-backend.yaml)
docker compose "${n1[@]}" up --build --wait
curl --fail http://127.0.0.1:9090/readyz

# 2. 用同一把密钥签发测试 JWT 请求受保护接口（见 full-backend 安全边界）
curl --fail -H "authorization: Bearer $(cargo xtask full-backend-token --jwt-key-file "$key_file")" \
  -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/broadcast/lobby

# 3. 停止并移除容器（保留命名卷数据）
docker compose "${n1[@]}" down
```

切换其他拓扑或并行运行多个拓扑：

```bash
# nginx 与 caddy 使用单文件启动，并经入口 8080 端口验证 /readyz
docker compose -f deploy/compose/nginx/compose.yaml up --build --wait
curl --fail http://127.0.0.1:8080/readyz

# 同机并行运行多个拓扑时覆盖宿主机端口（KXED_MANAGEMENT_PORT 仅对 n1 与 split 生效）
KXED_HTTP_PORT=18080 \
KXED_TCP_PORT=19443 \
KXED_UDP_PORT=19444 \
docker compose -f deploy/compose/caddy/compose.yaml up --build --wait
```

配置注入与网关转发约束：

- **运维端口隔离**：各服务统一设 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`；`n1` 与 `split` 将 `9090` 发布到宿主机 `127.0.0.1`，代理拓扑不发布 `9090` 且入口仅转发 `/readyz`（访问控制见 [full-backend 安全边界](../../examples/full-backend/README.md#安全边界)）。
- **密钥提供方式**：`n1`、`nginx`、`caddy` 从宿主同名环境变量读取 `KXED__AUTH__JWT__SECRET` 与 `KXED__APP__KEY`；`split` 与 `full-stack` 先运行各自的 `prepare-secrets.sh` 生成 `secrets/` 文件并挂载至 `/etc/kxed/environments/production`。
- **禁止破坏基础配置层**：严禁设置 `KXED_CONFIG_DIR`，也严禁将卷、secret、config 或 tmpfs 挂到 `/etc/kxed` 根目录或 production overlay 之外的路径。
- **密钥注入限制**：`KXED_CREDENTIALS_KEY`（见 [加密配置文件](../../docs/CONFIGURATION.md#加密配置文件)）、`KXED__AUTH__JWT__SECRET`、`KXED__APP__KEY`、`KXED__SESSION__COOKIE__PROTECTION__KEY` 禁止写字面量、非空默认值或经 `env_file`/入库 `.env` 赋值，Fabric PSK 仅能经挂载 `fabric.toml` 提供（由 `cargo xtask compose-contract` 强制检查）。
- **本地明文 Cookie 与 Cron 代次**：本机演示走明文 HTTP，因此显式覆盖 `secure = false`（接入 HTTPS 入口后必须删去该覆盖）；回退上一版镜像需恢复上一版 `App::cron` 声明时临时设置 `KXED__TASKS__CRON__GENERATION` 为当前 `date +%s`，再次升级前移除，见 [回退到上一版 binary](../README.md#回退到上一版-binary) 与 [TASK 第 5 节](../../capabilities/task/docs/TASK.md#5-trigger-和-cron-occurrence)。
- **NGINX 与 Caddy 转发细节**：标准 Caddy 仅代理 HTTP/WS（TCP/UDP 由应用直连）；NGINX 代理全协议，开启 `so_keepalive=30s:10s:3`、`proxy_timeout 3600s` 以及 `proxy_request_buffering off`、`proxy_max_temp_file_size 0` 直通流式收发，避免慢盘落盘阻塞 worker。

## Capability 配置

进程职责通过统一配置键切换，不区分二进制或业务 API：

| Config key | Environment key | 作用 |
| --- | --- | --- |
| `server.public.enabled` | `KXED__SERVER__PUBLIC__ENABLED` | 接收公网 HTTP、WebSocket、业务 TCP 与 UDP |
| `tasks.execution.enabled` | `KXED__TASKS__EXECUTION__ENABLED` | 执行 Normal Task 与 Map 子任务 |
| `tasks.scheduling.enabled` | `KXED__TASKS__SCHEDULING__ENABLED` | 扫描持久 Cron 与领取 Map/MapReduce 根任务 |
| `server.http.bind` | `KXED__SERVER__HTTP__BIND` | 业务 HTTP 与 WebSocket 监听地址 |
| `server.management.bind` | `KXED__SERVER__MANAGEMENT__BIND` | `/healthz`、`/readyz` 与 `/metrics` 监听地址 |
| `server.tcp.listeners.main.bind` | `KXED__SERVER__TCP__LISTENERS__MAIN__BIND` | `full-backend` 名为 `main` 的业务 TCP 监听地址 |
| `server.udp.listeners.main.bind` | `KXED__SERVER__UDP__LISTENERS__MAIN__BIND` | `full-backend` 名为 `main` 的业务 UDP 监听地址 |
| `security.trusted_proxy.policy` | `KXED__SECURITY__TRUSTED_PROXY__POLICY` | 直连拓扑设 `peer`，代理拓扑设 `forwarded_headers`，见 [来源地址与限流](../README.md#来源地址与限流) |
| `server.connections.exempt_sources` | `KXED__SERVER__CONNECTIONS__EXEMPT_SOURCES` | 代理拓扑填入代理网络固定子网（`172.31.1.0/24`..`172.31.3.0/24`），见 [来源地址与限流](../README.md#来源地址与限流) |

生成 `split` 拓扑凭据并启动双进程集群：

```bash
deploy/compose/split/prepare-secrets.sh
docker compose -f deploy/compose/split/compose.yaml up --build --wait
curl --fail http://127.0.0.1:9090/readyz
```

若默认子网 `172.31.0.0/24` 与本机网络冲突，必须同时覆盖子网与两个节点的固定 advertise IP：

```bash
KXED_COMPOSE_SUBNET=172.29.0.0/24 \
KXED_PUBLIC_IP=172.29.0.10 \
KXED_BACKGROUND_IP=172.29.0.11 \
docker compose -f deploy/compose/split/compose.yaml up --build --wait
```

`split` 拓扑组网与门控要点：

- **静态节点数与 PSK**：两个服务均设 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES: "2"`（自动推导放置 quorum 为 `2`，禁止另写 `KXED__FABRIC__PLACEMENT__QUORUM`）；`prepare-secrets.sh` 生成 32 字节 PSK 挂载至 `fabric.toml`，轮换见 [Fabric 密钥轮换](../../crates/fabric/docs/FABRIC-TRANSPORT.md#密钥轮换) 与 [`SECURITY.md`](../../SECURITY.md)。
- **Resident 放置与就绪耗时**：`public` 设 `KXED__RESIDENTS__HOSTING__ENABLED=false` 使 Resident 落在 `background`（见 [split 拓扑里的 Resident](../README.md#split-拓扑里的-resident)）；`background` 首次就绪需等待 gossip 汇合加一个接管跨度（默认 7.5s），期间 `/readyz` 返回 503（`reason: resident takeover pending`）。
- **进程内数据面承认**：`split` 未部署 Redis 且仅单 `public` 实例接 HTTP，两服务均显式声明 `KXED__FABRIC__ALLOW_PROCESS_LOCAL: cache,session,rate_limit`（见 [N>1 preset 的共同取值](../README.md#n1-preset-的共同取值)）。

## Full stack

`full-stack` 演示接入外部 PostgreSQL 与 Redis 的生产配置形态：先用 `prepare-secrets.sh`（仅依赖 `sh` 与 `openssl`，目录权限 `0700`、挂载文件 `0644` 供容器非 root UID `10001:10001` 读取）生成 `redis.toml`、`database.toml`、`tasks.toml`、`app.toml`、`auth.toml` 与 `session.toml`，并将 `session`、`cache`、`security.rate_limit` 后端统一设为 `redis`。

启动并运行全协议冒烟验证：

```bash
deploy/compose/full-stack/prepare-secrets.sh
docker compose -f deploy/compose/full-stack/compose.yaml up --build --wait
cargo xtask protocol-smoke \
  --jwt-key-file deploy/compose/full-stack/secrets/jwt_secret \
  --public-metrics-denied \
  --http-port 8080 \
  --tcp-port 9443 \
  --udp-port 9444
docker compose -f deploy/compose/full-stack/compose.yaml down
```

PostgreSQL 使用命名卷保留数据，Redis 使用 tmpfs（容器重建清空会话与缓存）；`/readyz` 在全部外部插件连接就绪后才返回 200。生产上线须改用受控数据库备份、Redis 持久化与 secret manager，切勿直接复用本机脚本生成的凭据。

## 内存上限

各容器均配置 `mem_limit` 隔离故障半径，以下数值为示例起点，上线前须按压测峰值 RSS 加余量调整：

| 服务 | `mem_limit` | 设定依据 |
| --- | --- | --- |
| `app`、`public`、`background` | `512m` | 对齐 [`deploy/k8s/README.md`](../k8s/README.md#内存上限) 示例值；多项容量预算与 `tasks.concurrency=256` 同时打满会超出该值，须按内存公式与压测调大 |
| `postgres` | `512m` | 对齐测试基座限制，覆盖示例连接数与 shared buffers |
| `redis` | `384m` | 覆盖 `maxmemory 256mb`、`/data` tmpfs `64m` 及约 `64m` 进程与碎片开销 |
| `nginx`、`caddy` | `128m` | 仅承担无落盘反向代理，连接表开销远低于该上限 |

调整大文件上传与 Redis 容量的配套动作：

- **HTTP 在途请求体**：调大 `server.http.max_body_bytes` 时，按「并发上传数 × `max_body_bytes`」同步设置 `server.http.max_in_flight_body_bytes`（默认 64MiB）并上调应用 `mem_limit`。
- **Redis 不淘汰策略**：`redis` 固定 `--maxmemory 256mb --maxmemory-policy noeviction`，写满时让请求明确返回带 `Retry-After: 1` 的 `503`（累加 `kxed_session_backend_error_total`）而非静默踢掉已登录用户；扩容 `maxmemory` 时保持 `mem_limit` 至少高出 25% 加 tmpfs。

## Security 和退出

所有容器默认启用非 root 运行、只读根文件系统、`cap_drop: ALL`（官方 Caddy 因二进制 file capability 仅保留 `NET_BIND_SERVICE`）、`no-new-privileges`、有界 tmpfs 与 `30s` 停机宽限期（构成见 [SPEC 第 13 节](../../docs/SPEC.md#13-生命周期)）。

有序停机时先停反向代理（`worker_shutdown_timeout=15s` / `grace_period 15s`），再停应用容器排空连接与插件：

```bash
docker compose -f deploy/compose/nginx/compose.yaml stop --timeout 20 nginx
docker compose -f deploy/compose/nginx/compose.yaml stop --timeout 20 app
docker compose -f deploy/compose/nginx/compose.yaml down
```

单独滚动重建应用容器（`docker compose up -d app`）时无需重启代理：

- **动态 DNS 跟随**：NGINX 经共享内存 zone 与 Docker 内置 DNS `127.0.0.11` 每 5s 重解析 `app` 新容器 IP（覆盖 HTTP/WS/TCP/UDP）；Caddy 每次拨号实时解析（TCP/UDP 由应用直连）。
- **不摘除单上游**：NGINX 与 Caddy 均关闭单 upstream 被动健康摘除，防止应用连接数打满「接入即关」或局部依赖断连（`/readyz` 变 503）时误把唯一后端彻底摘死；摘流统一由外层负载均衡按 `/readyz` 执行。

## 执行运维命令

通过 `docker compose exec` 进入运行中的容器执行运维子命令（`split` 拓扑下服务名为 `public` 或 `background`，其余拓扑为 `app`）：

```bash
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend about
docker compose -f deploy/compose/n1/compose.yaml exec app /usr/local/bin/kxed-example-full-backend task dead list --json
docker compose -f deploy/compose/split/compose.yaml exec background /usr/local/bin/kxed-example-full-backend cron list
```

非交互脚本中执行时加 `-T`（破坏性子命令同步加 `--force`）；服务未启动时改用 `docker compose run --rm app task list` 启动一次性容器执行。完整子命令列表见 [运维命令](../../docs/guide/09-commands.md#内建命令)。

## 验证

执行全部拓扑静态配置解析与挂载可读性门禁：

```bash
deploy/compose/validate.sh
```

按拓扑运行真实全协议、权限边界、容器换 IP 不断流与 SIGTERM 优雅退出冒烟测试：

```bash
deploy/compose/smoke.sh n1
deploy/compose/smoke.sh nginx
deploy/compose/smoke.sh caddy
deploy/compose/smoke.sh split
deploy/compose/smoke.sh full-stack
```
