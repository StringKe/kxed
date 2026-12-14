# 运行多协议业务后端

先检查健康状态，再签发本地令牌，提交计算任务并向房间发送消息。请预留 HTTP 8080、TCP 9443 和 UDP 9444。

## 启动

`local` 环境使用内存会话、缓存和业务库。后台任务写入 `kxed-tasks.sqlite`，演示密钥仅允许回环地址。

```bash
cargo run --locked -p kxed-example-full-backend
```

要连接共享 Redis 和 PostgreSQL 或 MySQL，按[部署说明](../../deploy/README.md)切到 `external` 环境并配置连接串与密钥。

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__APP__KEY="${APP_KEY:?APP_KEY is required}" \
KXED__AUTH__JWT__SECRET="${AUTH_JWT_SECRET:?AUTH_JWT_SECRET is required}" \
  cargo run --locked -p kxed-example-full-backend
```

## 安全边界

HS256 JWT 的 `iss` 和 `aud` 都是 `kxed-full-backend`。管理路由要求 `role=operator`。TCP 首帧、UDP 载荷也需要有效签名。

| 入口 | 无凭据 | 普通用户 token | `role=operator` token |
| --- | --- | --- | --- |
| `/plugins`、`/openapi.json`、`/healthz`、`/readyz`、`/metrics` | 允许 | 允许 | 允许 |
| `/` | 401 | 允许 | 允许 |
| `/reports`、`/reports/*` | 401 | 只看自己名下的报表 | 全部报表 |
| `/rates/usd` | 401 | 允许 | 允许 |
| `/ws` | 握手 401 | 绑定自己的 `sub` | 绑定自己的 `sub` |
| `/push/*`、`/notify/*`、`/broadcast/*`、`/jobs/*`、`/compute`、`/audit`、`/audit/*`、`/tasks/*`、`/cron/*`、`/rooms/*` | 401 | 403 | 允许 |

## 验证

另开终端，检查就绪状态并生成本机 `operator` 令牌，依次检查探针、会话、审计、计算、延时任务和广播。

```bash
curl --fail http://127.0.0.1:8080/readyz; echo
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

以下命令使用 jq。任务应在约 3 秒后返回 `succeeded` 和 `3000`，随后创建并取消定时计划。重发请求可带 [Idempotency-Key](../../docs/reference/HTTP.md#幂等键请求头)。

```bash
api=http://127.0.0.1:8080
auth="authorization: Bearer $operator"
task_id="$(curl -fsS -H "$auth" -X POST "$api/tasks/sleep?ms=3000" | jq -er .id)"
curl --fail -H "$auth" "$api/tasks/$task_id"; echo
curl --fail -H "$auth" "$api/tasks/$task_id/result"; echo
schedule_id="$(curl -fsS -H "$auth" -X POST "$api/cron/tick" | jq -er .id)"
curl --fail -H "$auth" -X DELETE "$api/cron/$schedule_id"; echo
```

## 分页列表、对象级授权与出站 HTTP

用户 1001 应能查看报表 1，读取他人的报表 2 返回 404。`can_view_report` 同时检查列表和详情的访问范围。`GET /rates/usd` 通过 `ctx.http()` 请求上游汇率。

```bash
user="$(cargo xtask full-backend-token --user 1001)"
curl --fail -H "authorization: Bearer $user" 'http://127.0.0.1:8080/reports?per_page=2'; echo
curl --fail -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/1; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/2
```

## 游戏房间：Resident tick 与放置亲和

`GameRoom` 每秒结算积分，按房间安排 `SettleRoom` 和对账任务。提交 7 分，等待一次结算再查询。

```bash
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"points":7}' http://127.0.0.1:8080/rooms/alpha/score; echo
sleep 1.2
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/rooms/alpha; echo
curl --fail -H "authorization: Bearer $operator" -X POST http://127.0.0.1:8080/rooms/alpha/reconcile; echo
```

运行单进程测试与多进程故障测试，详见 [xtask](../../tools/xtask/README.md)。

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

## 源码

| 要看什么 | 文件 |
| --- | --- |
| 启动与接口 | [main.rs](src/main.rs) · [resources.rs](src/resources.rs) · [access.rs](src/access.rs) · [openapi.rs](src/openapi.rs) |
| 计算和任务 | [compute.rs](src/compute.rs) · [jobs.rs](src/jobs.rs) · [tasks_api.rs](src/tasks_api.rs) · [cron_api.rs](src/cron_api.rs) |
| 业务模块 | [ledger.rs](src/ledger.rs) · [notice.rs](src/notice.rs) · [rooms/](src/rooms) · [reports.rs](src/reports.rs) · [rates.rs](src/rates.rs) |
| 打包与启动 | [Dockerfile](Dockerfile) · [entrypoint.sh](entrypoint.sh) |
