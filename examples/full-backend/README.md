# 运行多协议业务后端

先检查健康状态，再签发本地令牌，提交计算任务并向房间发送消息。请预留 HTTP 8080、TCP 9443 和 UDP 9444。

房间部分见[有状态房间教程](../../docs/guide/14-residents.md)和 [Resident 手册](../../crates/runtime/docs/RESIDENT.md)，站内信见[通知手册](../../crates/plugins/docs/NOTIFY.md)。

## 启动

在仓库根目录使用 `local` 环境启动。会话、缓存和业务库在内存中，后台任务写入当前目录的 `kxed-tasks.sqlite`。重启后任务记录可能保留，业务行和会话会丢失。演示密钥公开，所有监听地址都必须是回环地址。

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

HS256 JWT 的 `iss` 和 `aud` 都是 `kxed-full-backend`。管理路由要求 `role=operator`。本机签发命令只适用于示例的本机密钥，外部环境要使用与部署配置一致的令牌。

| 入口 | 无凭据 | 普通用户 token | `role=operator` token |
| --- | --- | --- | --- |
| `/plugins`、`/openapi.json`、`/healthz`、`/readyz`、`/metrics` | 允许 | 允许 | 允许 |
| `/` | 401 | 允许 | 允许 |
| `/reports`、`/reports/*` | 401 | 只看自己名下的报表 | 全部报表 |
| `/rates/usd` | 401 | 允许 | 允许 |
| `/ws` | 握手 401 | 绑定自己的 `sub` | 绑定自己的 `sub` |
| `/push/*`、`/notify/*`、`/broadcast/*`、`/jobs/*`、`/compute`、`/audit`、`/audit/*`、`/tasks/*`、`/cron/*`、`/rooms/*` | 401 | 403 | 允许 |

[传输测试](src/tests/transport.rs)会单独核对身份绑定。回显成功不能证明已经登录。

- WebSocket 握手通过后绑定 `<guard>:<subject>` 并加入 `lobby`，收到 `bound to uid and joined lobby` 后再发送 JSON 消息。
- TCP 首帧是 JWT，签名和声明验证通过后才绑定 `tcp:<subject>`。首帧无效时，后续帧仍可回显，但定向推送找不到这个连接。
- UDP 在数据报中携带有效 JWT 时绑定 `udp:<subject>`。未验证的来源只能收到受限回显。

## 验证

另开终端，检查就绪状态并生成本机 `operator` 令牌，依次检查探针、会话、审计、计算、延时任务和广播。

```bash
curl --fail http://127.0.0.1:8080/readyz; echo
cookie_dir="$(mktemp -d)"
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/; echo
curl --fail -c "$cookie_dir/session.cookie" http://127.0.0.1:8080/plugins; echo
curl --fail -b "$cookie_dir/session.cookie" http://127.0.0.1:8080/plugins; echo
curl --fail --silent --output /dev/null http://127.0.0.1:8080/openapi.json
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":"login"}' http://127.0.0.1:8080/audit; echo
curl --fail -i -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":" monthly report "}' http://127.0.0.1:8080/compute; echo
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' 'http://127.0.0.1:8080/jobs/user%3A1001?delay_ms=500'; echo
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' \
  -d '{"text":"hello lobby"}' http://127.0.0.1:8080/broadcast/lobby; echo
```

- 两次 `/plugins` 使用相同 Cookie，`visits` 应递增。`/compute` 去除首尾空白后返回 `MONTHLY REPORT`。响应头 `x-kxed-mapper-pids` 是参与计算的进程数。去空白后超过 1024 个字符会在提交前返回 413。
- `/jobs` 的 `delay_ms` 范围为 1 到 60000。`queued` 仅表示任务入队。要观察实际投递，先用用户 1001 建立 WebSocket 连接，再向 `user:1001` 发任务或向 `lobby` 广播。
- 要核对离线通知，使用 `POST /notify/1001` 和 `GET /notify/1001`。前者提交站内信和推送，后者读取收件箱。在线定向推送 `/push/user%3A1001` 在没有对应连接时返回 404。

以下命令使用 jq。状态查询可能先返回运行中，结果查询等待任务结束。约 3 秒后应返回 `outcome = succeeded` 和 `value = 3000`，随后创建并取消定时计划。重发同一请求可带 [Idempotency-Key](../../docs/reference/HTTP.md#幂等键请求头)。

```bash
api=http://127.0.0.1:8080
auth="authorization: Bearer $operator"
task_id="$(curl -fsS -H "$auth" -X POST "$api/tasks/sleep?ms=3000" | jq -er .id)"
curl --fail -H "$auth" "$api/tasks/$task_id"; echo
curl --fail -H "$auth" "$api/tasks/$task_id/result"; echo
schedule_id="$(curl -fsS -H "$auth" -X POST "$api/cron/tick" | jq -er .id)"
curl --fail -H "$auth" -X DELETE "$api/cron/$schedule_id"; echo
```

`/tasks/sleep` 接受 0 到 60000 毫秒，超出上限返回 400。对已完成的任务请求取消，应看到 `cancel = too_late` 和最终状态。取消仍可撤销的任务时，查看返回的 `cancel` 是否为 `cancelled`。

```bash
curl --fail -H "$auth" -X DELETE "$api/tasks/$task_id"; echo
curl --fail -H "$auth" -H 'content-type: application/json' \
  -d '{"text":"report ready"}' "$api/notify/1001"; echo
curl --fail -H "$auth" "$api/notify/1001"; echo
```

## 分页列表、对象级授权与出站 HTTP

用户 1001 应能查看报表 1，读取他人的报表 2 返回 404。`can_view_report` 同时检查列表和详情的访问范围。`GET /rates/usd` 使用示例上游地址。要复现汇率成功和拒绝响应，请运行使用 `HttpFake` 的[出站请求测试](src/tests/rates.rs)。

```bash
user="$(cargo xtask full-backend-token --user 1001)"
curl --fail -H "authorization: Bearer $user" 'http://127.0.0.1:8080/reports?per_page=2'; echo
curl --fail -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/1; echo
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/2
```

用户 1001 有 3 条可见报表。第一页应为 1 和 3，第二页为 4。`per_page=101` 返回 400 `invalid_page`，管理账号能看到全部 5 条。再用普通用户请求 `GET /rooms/alpha`，应返回 403。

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

房间接口返回 `round`、`pending`、`settled` 与 `fence`。若计分尚未结算，重复 GET，避免重复计分。全新房间结算后应看到 `pending=0` 和 `settled=7`。对账任务保存检查点后暂停，再恢复执行。响应中的 `checkpointed_by` 和 `resumed_by` 分别标识两次执行的进程。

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
