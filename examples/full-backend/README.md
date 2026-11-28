# full-backend

在一个后端 binary 内综合演示多协议接入（HTTP、WebSocket、业务 TCP 与 UDP）、异步任务图（Normal / Map / MapReduce 与动态 Cron）、持久领域事件、有状态游戏房间以及核心官方插件，同时作为 `deploy/` 下 Compose、EC2 与 Kubernetes 生产拓扑的标准运行镜像。

## 核心看点

- **多协议共驻与统一鉴权**：HTTP JSON API（含 `/openapi.json`）、`/ws` WebSocket、`9443` 长度前缀业务 TCP 与 `9444` 业务 UDP 共用同一进程生命周期与 HS256 JWT 身份边界。
- **任务编排与持久事件**：覆盖延时任务、Map / MapReduce 计算图、跨进程 Task / Cron 控制面，以及同时挂载进程内、全进程与两个持久订阅去重账本的 `AuditEvent`。
- **有状态房间与亲和调度**：`#[resident(tick = "1s")]` 游戏房间每秒封盘提交带 `TaskAffinity` 的结算与对账任务，确保计算优先落在房间所在节点并按 `(fence, round)` 幂等入账。
- **全套官方插件与可测外部调用**：组合 Security、Session、Cache、Auth、SeaORM、Redis、Notify 与支持 `HttpFake` 单测替身的 `HttpClientPlugin`。

## 本地运行

默认加载 `local` 环境（内存会话与缓存、内存 SQLite 业务库、工作目录 `kxed-tasks.sqlite` 及仅允许回环绑定的演示密钥），监听 HTTP `8080`、TCP `9443`、UDP `9444`：

```bash
cargo run --locked -p kxed-example-full-backend
```

切到 `KXED_ENV=external` 对接共享 Redis 与外部 PostgreSQL / MySQL 时，必须显式提供全部连接串与生产密钥（容器探针与 `config check` 预检说明见 [deploy 验证](../../deploy/README.md#验证)、[运维端口](../../deploy/README.md#运维端口) 与 [执行运维命令](../../deploy/README.md#执行运维命令)）：

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__APP__KEY="${APP_KEY:?APP_KEY is required}" \
KXED__AUTH__JWT__SECRET="${AUTH_JWT_SECRET:?AUTH_JWT_SECRET is required}" \
  cargo run --locked -p kxed-example-full-backend
```

## 安全边界

`src/access.rs` 以最高优先级配置覆盖强制开启 `AuthPlugin`（HS256 JWT，`iss` 与 `aud` 固定为 `kxed-full-backend`），外部环境变量无法关停鉴权；`ClaimRoles` 提取 `role` claim 保护管理路由。TCP 首帧与 UDP 载荷同样验签并分别绑定至 `tcp:<sub>` 与 `udp:<sub>`。

| 入口 | 无凭据 | 普通用户 token | `role=operator` token |
| --- | --- | --- | --- |
| `/plugins`、`/openapi.json`、`/healthz`、`/readyz`、`/metrics` | 允许 | 允许 | 允许 |
| `/` | 401 | 允许 | 允许 |
| `/reports`、`/reports/*` | 401 | 只看自己名下的报表 | 全部报表 |
| `/rates/usd` | 401 | 允许 | 允许 |
| `/ws` | 握手 401 | bind 到自己的 `sub` | bind 到自己的 `sub` |
| `/push/*`、`/notify/*`、`/broadcast/*`、`/jobs/*`、`/compute`、`/audit`、`/audit/*`、`/tasks/*`、`/cron/*`、`/rooms/*` | 401 | 403 | 允许 |

## 验证请求

另开终端，用 `cargo xtask full-backend-token` 签发本地 `operator` 凭据，依次验证公开探针、会话插件、审计事件、MapReduce 计算、延时任务与频道广播：

```bash
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/; echo
curl --fail -c /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins; echo
curl --fail -b /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins; echo
curl --fail --silent --output /dev/null http://127.0.0.1:8080/openapi.json
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":"login"}' http://127.0.0.1:8080/audit; echo
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":" monthly report "}' http://127.0.0.1:8080/compute; echo
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' 'http://127.0.0.1:8080/jobs/user%3A1001?delay_ms=500'; echo
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":"hello lobby"}' http://127.0.0.1:8080/broadcast/lobby; echo
```

跨进程共享同一 `tasks.storage.url` 时，任意节点均可提交、查询、阻塞等待结果或取消 Task 与动态 Cron（支持可选 `Idempotency-Key` 头，见 [幂等键请求头](../../docs/HTTP.md#幂等键请求头)）：

```bash
auth="authorization: Bearer $(cargo xtask full-backend-token)"
curl --fail -H "$auth" -X POST 'http://127.0.0.1:8080/tasks/sleep?ms=3000'; echo
curl --fail -H "$auth" http://127.0.0.1:8080/tasks/<task-id>; echo
curl --fail -H "$auth" http://127.0.0.1:8080/tasks/<task-id>/result; echo
curl --fail -H "$auth" -X DELETE http://127.0.0.1:8080/tasks/<task-id>; echo
curl --fail -H "$auth" -X POST http://127.0.0.1:8080/cron/tick; echo
curl --fail -H "$auth" -X DELETE http://127.0.0.1:8080/cron/<schedule-id>; echo
```

## 分页列表、对象级授权与出站 HTTP

`GET /reports` 通过 `PageQuery` 与 `Collection::paged` 输出标准分页结构，并用 `ReportPolicy` 裁剪无权记录；`GET /reports/{id}` 对他人报表返回 `Decision::NotFound`（HTTP 404）防枚举，见 [对象级授权](../../docs/guide/13-auth.md#对象级授权)。`GET /rates/usd` 用 `ctx.http()` 请求上游汇率（单测经 `HttpFake` 替身验证，见 [失败分类与状态码](../../plugins/http-client/README.md#失败分类与状态码)）：

```bash
user="$(cargo xtask full-backend-token --user 1001)"
curl --fail -H "authorization: Bearer $user" 'http://127.0.0.1:8080/reports?per_page=2'; echo
curl --fail -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/1; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/2
```

## 游戏房间：Resident tick 与放置亲和

`GameRoom`（`src/rooms/mod.rs`）声明 `#[resident(tick = "1s")]` 每秒封盘积分，按幂等键 `settle-room:{fence}:{round}:{room}` 与 `TaskAffinity` 提交 `SettleRoom` 任务（合同见 [`RESIDENT.md`](../../capabilities/resident/docs/RESIDENT.md)）。`reconcile` 对账任务同样绑定房间亲和，跨暂停恢复后仍在同一节点续跑：

```bash
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"points":7}' http://127.0.0.1:8080/rooms/alpha/score; echo
sleep 1.2
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/rooms/alpha; echo
curl --fail -H "authorization: Bearer $operator" -X POST http://127.0.0.1:8080/rooms/alpha/reconcile; echo
```

运行进程内集成测试，或通过多进程与故障注入门禁核验同一份 binary（判据见 [xtask README](../../tools/xtask/README.md) 与 [`docs/RELIABILITY.md`](../../docs/RELIABILITY.md)）：

```bash
cargo test --locked -p kxed-example-full-backend
```

| 集群与容器门禁命令 | 验证内容 |
| --- | --- |
| `cargo xtask default-process-smoke` | 单进程完整启停、房间周期封盘结算与 Resident 计数器 |
| `cargo xtask task-cluster-smoke` | 双进程共享 SQLite 下的跨节点查询、取消、Cron 换代与 worker `SIGKILL` 接管 |
| `cargo xtask rooms-cluster` | N=1 与 N=3 集群下的房间 tick、亲和结算及 `SIGSTOP` / `SIGKILL` 恢复不重入账 |
| `cargo xtask db-outage` | `external` 模式下数据源停机、冻结与黑洞期间的有界失败、探针翻转与自愈 |
| `tests/deploy/container-smoke.sh` | 生产容器镜像的全协议连通性与 `SIGTERM` 优雅停机冒烟 |

## 关键源码

| 文件或目录 | 职责 |
| --- | --- |
| [src/main.rs](src/main.rs)、[src/resources.rs](src/resources.rs) | 多协议监听、路由挂载、官方 plugin 注册与环境配置校验 |
| [src/access.rs](src/access.rs)、[src/openapi.rs](src/openapi.rs) | 强制 JWT 鉴权边界、回环安全保护、TCP/UDP 令牌核验与 OpenAPI 文档补充 |
| [src/compute.rs](src/compute.rs)、[src/jobs.rs](src/jobs.rs)、[src/ledger.rs](src/ledger.rs) | Map / MapReduce 转换图、延时推送 Task 与 `AuditEvent` 持久订阅去重账本 |
| [src/tasks_api.rs](src/tasks_api.rs)、[src/cron_api.rs](src/cron_api.rs)、[src/notice.rs](src/notice.rs) | 跨进程 Task / Cron 控制面 HTTP 路由与 Notify 在线推送接口 |
| [src/rooms/](src/rooms) | `GameRoom` 周期结算 Resident、去重账本与跨暂停恢复的亲和对账任务 |
| [src/reports.rs](src/reports.rs)、[src/rates.rs](src/rates.rs) | 分页列表、`ReportPolicy` 对象级授权与基于 `ctx.http()` 的汇率查询 |
| [Dockerfile](Dockerfile)、[entrypoint.sh](entrypoint.sh) | 多拓扑通用生产容器镜像与启动前配置预检入口脚本 |
