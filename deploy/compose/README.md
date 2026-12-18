# Docker Compose 部署

在仓库根目录用 Bash 运行以下命令。需要 Docker Engine、Compose v2、`openssl` 和 `curl`。签发测试 JWT 或运行全协议测试还需要 Rust 工具链。

初次运行选 [n1](#启动)。要验证后台任务分工选 [split](#能力开关与实际端口)，要连 PostgreSQL 和 Redis 选 [full-stack](#full-stack)。

## 拓扑

| 目录 | 容器组成 | HTTP 与 WebSocket | 业务 TCP | 业务 UDP | Task 与 Cron |
| --- | --- | --- | --- | --- | --- |
| `n1` | 单实例 backend（`n1/compose.yaml` + `n1/full-backend.yaml`） | 应用直连 | 应用直连 | 应用直连 | 同一实例 |
| `nginx` | backend + NGINX | NGINX | NGINX stream | NGINX stream | backend |
| `caddy` | backend + stock Caddy | Caddy | 应用直连 | 应用直连 | backend |
| `split` | `public` + `background` + PostgreSQL 18 | `public` 直连 | `public` 直连 | `public` 直连 | `background` |
| `full-stack` | backend + NGINX + PostgreSQL 18 + Redis | NGINX | NGINX stream | NGINX stream | backend |

- 宿主机默认只监听 `127.0.0.1`。Fabric `7900/tcp` 与 gossip `7901/udp` 不发布到宿主机。
- `n1`、`nginx` 和 `caddy` 将 SQLite 任务库放在 `/var/lib/kxed`。另两种拓扑挂载 `/var/lib/postgresql`，PostgreSQL 18 数据目录为 `/var/lib/postgresql/18/docker`。
- `down` 保留命名卷。`down --volumes` 会清空数据，只适用于可丢弃的测试环境。

自有应用使用 [n1 通用模板](n1/compose.yaml) 和 `KXED_IMAGE`，按[改造清单](../PACKAGING.md#改造清单)补齐插件配置。`cargo xtask compose-contract` 检查通用模板不含示例专用插件和 TCP/UDP 监听。

## 启动

在同一终端执行。临时密钥只供本机演示，生产环境使用[受保护的凭据](../README.md#密钥生成)。

```bash
# 生成测试凭据并启动 n1
key_file="$(mktemp)"
openssl rand -base64 48 | tr -d '\n' >"$key_file"
export KXED__AUTH__JWT__SECRET="$(cat "$key_file")"
export KXED__APP__KEY="$(openssl rand 64 | base64 | tr -d '\n')"
n1=(-f deploy/compose/n1/compose.yaml -f deploy/compose/n1/full-backend.yaml)
docker compose "${n1[@]}" up --build --wait
curl --fail http://127.0.0.1:9090/readyz
```

等待 `up --wait` 成功且就绪探针返回 200。失败时用 `docker compose "${n1[@]}" logs app` 检查缺失的密钥、配置或卷权限。再用同一把密钥请求[受保护接口](../../examples/full-backend/README.md#安全边界)。

```bash
curl --fail -H "authorization: Bearer $(cargo xtask full-backend-token --jwt-key-file "$key_file")" \
  -H 'content-type: application/json' -d '{"text":"hello"}' http://127.0.0.1:8080/broadcast/lobby
```

广播请求应成功。收到 401 时核对签发 JWT 和启动应用用的密钥。验证后关闭服务并移除临时密钥文件。

```bash
rm -f -- "$key_file"
docker compose "${n1[@]}" down
```

### 更换入口或并行运行

保留上一步导出的环境变量。并行运行时给每套拓扑分配不同的宿主机端口。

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

### 端口、凭据与配置覆盖

| 项目 | 处理方式 |
| --- | --- |
| 运维端口 | 容器内 `KXED__SERVER__MANAGEMENT__BIND=0.0.0.0:9090`。仅 `n1` 和 `split` 发布到宿主机回环。代理只转发 `/readyz` |
| JWT 与主密钥 | `n1`、`nginx`、`caddy` 读取同名环境变量。`split` 和 `full-stack` 由 `prepare-secrets.sh` 生成文件 |
| 配置目录 | 只挂载到 `/etc/kxed/environments/production`，不要覆盖 `/etc/kxed` 根目录或改写 `KXED_CONFIG_DIR` |
| Cookie | 本机 HTTP 使用 `secure = false`。切到 HTTPS 后移除该覆盖 |
| Cron 回退 | 需要恢复旧声明时临时设置 `KXED__TASKS__CRON__GENERATION`，按[回退步骤](../RECOVERY.md#回退到上一版-binary)执行 |

`KXED_CREDENTIALS_KEY`、`KXED__AUTH__JWT__SECRET`、`KXED__APP__KEY` 和 `KXED__SESSION__COOKIE__PROTECTION__KEY` 禁止写入清单字面量、非空默认值、`env_file` 或入库的 `.env`。Fabric PSK 仅从 `fabric.toml` 挂载。参见[加密配置](../../docs/reference/CONFIGURATION.md#加密配置文件)。

NGINX 的流式转发使用 `so_keepalive=30s:10s:3`、`proxy_timeout 3600s`、`proxy_request_buffering off` 和 `proxy_max_temp_file_size 0`。Caddy 仅代理 HTTP 与 WebSocket。

## 能力开关与实际端口

`split` 只把 `public` 容器的管理端口映射到宿主机回环。访问宿主机的 `9090` 不能判断 `background` 是否还在领取任务。要检查后台实例，在容器内查询它自己的管理端口。

```bash
docker compose -f deploy/compose/split/compose.yaml exec -T background \
  /usr/local/bin/kxed-example-full-backend drain --status --addr 127.0.0.1:9090
```

需要额外的内部 HTTP 服务时，先按[进程角色](../README.md#角色与实际监听)决定谁绑定。仅在后台容器内调用的服务可以使用回环地址，无需新增宿主机端口。

### 分项配置

`split` 使用同一镜像，按下表分配连接、执行与调度。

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

- **静态节点数与 PSK**：两个服务均设 `KXED__FABRIC__PLACEMENT__EXPECTED_NODES: "2"`（自动推导放置 quorum 为 `2`，禁止另写 `KXED__FABRIC__PLACEMENT__QUORUM`）；`prepare-secrets.sh` 生成 32 字节 PSK 挂载至 `fabric.toml`，轮换见 [Fabric 密钥轮换](../../crates/runtime/docs/FABRIC-TRANSPORT.md#密钥轮换) 与 [`SECURITY.md`](../../SECURITY.md)。
- **Resident 放置与就绪耗时**：`public` 设 `KXED__RESIDENTS__HOSTING__ENABLED=false` 使 Resident 落在 `background`（见 [split 拓扑里的 Resident](../README.md#split-拓扑里的-resident)）；`background` 首次就绪需等待 gossip 汇合加一个接管跨度（默认 7.5s），期间 `/readyz` 返回 503（`reason: resident takeover pending`）。
- **进程内数据面承认**：`split` 未部署 Redis 且仅单 `public` 实例接 HTTP，两服务均显式声明 `KXED__FABRIC__ALLOW_PROCESS_LOCAL: cache,session,rate_limit`（见 [N>1 preset 的共同取值](../README.md#n1-preset-的共同取值)）。

## Full stack

`prepare-secrets.sh` 用 `sh` 和 `openssl` 生成 Redis、业务库、任务、应用、认证和会话配置。`secrets/` 目录权限为 `0700`，挂载文件为 `0644`，容器用户 `10001:10001` 必须能读。

`session`、`cache` 和 `security.rate_limit` 使用 Redis。等外部存储就绪后，验证 HTTP、WebSocket、TCP、UDP 和公网指标隔离。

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

## 容器权限与停机

所有容器默认启用非 root 运行、只读根文件系统、`cap_drop: ALL`（官方 Caddy 因二进制 file capability 仅保留 `NET_BIND_SERVICE`）、`no-new-privileges`、有界 tmpfs 与 `30s` 停机宽限期（构成见 [SPEC 第 13 节](../../docs/reference/SPEC.md#13-生命周期)）。

若要保留在途任务，先确认其他执行节点就绪，并在待退实例完成[任务排空](../../docs/how-to/OPERATIONS.md#任务排空与恢复)。`split` 示例默认只有一个后台容器，停止它期间不会有同组容器接手。

有序停机时先停反向代理（`worker_shutdown_timeout=15s` / `grace_period 15s`），再停应用容器排空连接与插件：

```bash
docker compose -f deploy/compose/nginx/compose.yaml stop --timeout 20 nginx
docker compose -f deploy/compose/nginx/compose.yaml stop --timeout 30 app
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

非交互脚本中执行时加 `-T`（破坏性子命令同步加 `--force`）；服务未启动时改用 `docker compose "${n1[@]}" run --rm app task list` 启动一次性容器执行。完整子命令列表见 [运维命令](../../docs/guide/04-commands.md#内建命令)。

## 验证

先校验配置解析和挂载权限，再按改动范围选择测试。

```bash
deploy/compose/validate.sh
```

下列脚本检查各协议、权限、容器 IP 变化和 SIGTERM 退出。全部检查通过时脚本以 0 退出。

```bash
deploy/compose/smoke.sh n1
deploy/compose/smoke.sh nginx
deploy/compose/smoke.sh caddy
deploy/compose/smoke.sh split
deploy/compose/smoke.sh full-stack
```
