# Full backend

给要看各项能力怎样放进同一个应用的开发者：一个 binary 组合 kxed 的主要产品表面，也是 `deploy/` 下 Compose、EC2 与 Kubernetes 全部拓扑运行的 image。

## 演示的能力

- HTTP 路由和 JSON extractor
- WebSocket bind、join、push、broadcast
- `u32le` length-prefix 业务 TCP 与业务 UDP request/reply
- `#[task]` 的 Normal、Map、MapReduce 与 Now、At、After、Cron，有界 Map/MapReduce child 与按序 reduce
- `#[event]` 和在发布进程执行一次的 `#[on]`，两个 durable 订阅者
- `#[resident(tick = "1s")]` 的游戏房间实体、周期结算与放置亲和结算 Task
- 跨进程 Task lookup、status、result、cancel 与 Cron 计划的创建、取消和同内容重建
- `ConfigRepository`、Auth（HS256 JWT）、Security、Session、Cache、SeaORM 和 Redis plugin
- `PageQuery` 与 `Collection` 的分页列表，`Policy` 与 `ctx.authorize`、`ctx.can` 的对象级授权
- `HttpClientPlugin` 与 `ctx.http()` 的出站 HTTP，测试用 `HttpFake` 替换上游
- `router.api(routes!(..))` 一处登记路由与 OpenAPI 文档，`OpenApiPlugin` 生成 `/openapi.json`
- 应用指标追加到核心 `/metrics`，`TestApp` 加 `TestResponse` 的测试写法（`src/tests/`）

不在这个 binary 里的能力，按任务找 [示例索引](../README.md)。

## 配置

`ConfigLoader` 统一加载 `config/**/*.toml`（文件路径即 namespace）、`config/environments/{KXED_ENV}`、`.env`、`.env.{KXED_ENV}` 和 `KXED__...` process environment。未设置 `KXED_ENV` 时使用 `local` 环境：signed cookie、容量受限的 memory session、SQLite memory database，以及 `config/environments/local/` 下 `app.toml` 的演示 `app.key` 与 `auth.toml` 的演示 JWT 签名密钥，不需要外部服务。

`app.key` 是应用主密钥，标准 base64，解码后至少 64 字节；session cookie 的签名密钥按用途从它派生，不另外配置。`auth.jwt.secret` 是受保护路由的 HS256 签名密钥，标准 base64，解码后至少 32 字节。两者只有 `local` 环境带演示值，基础配置不带；其他环境缺少或为空时进程拒绝启动。它们分别由 `KXED__APP__KEY`、`KXED__AUTH__JWT__SECRET` 注入，或由配置目录里的 `app.toml`（`key = ".."`）、`auth.toml`（`[jwt] secret = ".."`）提供；显式写 `session.cookie.protection.key` 时 session 只用它。

`RedisPlugin`、`SessionPlugin::new()`、`CachePlugin::new()` 与 `SecurityPlugin::new()` 总是注册，后端由配置显式选择：`session.backend`、`cache.backend` 与 `security.rate_limit.backend` 缺省是进程内实现 `memory`，external 环境 overlay 把三者都写成 `redis`，共用 `redis.url` 指向的同一个 Redis。cache key 形如 `kxed:cache:default:<gen>:*`，带 PX 过期，部署时按 cache 与 session 的总量设置该 Redis 的 `maxmemory`，`maxmemory-policy` 设为 `noeviction`，见 [cache README 的 Redis 后端](../../plugins/cache/README.md#redis-后端)。

`config/fabric.toml` 设了 `allow_process_local = ["rate_limit"]`：没有 Redis 的集群里整体限流上限是配置值乘以进程数，示例承认这一点；session 与 cache 没有列入，集群里没有 Redis 时启动失败。`trusted_proxy.policy = "peer"` 只写在 `config/environments/local/security.toml`，本机按直连取连接对端作限流来源；local overlay 不进 image，每个部署清单按拓扑写这个键。

`KXED_ENV=external` 切换到 Redis session 和外部 PostgreSQL 或 MySQL database。external overlay 将 database URL 与 Redis URL 留空，也不带 `app.key`，缺少 secret 时启动失败。调用方必须注入以下配置：

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__APP__KEY="${APP_KEY:?APP_KEY is required}" \
KXED__AUTH__JWT__SECRET="${AUTH_JWT_SECRET:?AUTH_JWT_SECRET is required}" \
  cargo run --locked -p kxed-example-full-backend
```

这些值由 secret 管理设施提供，`config/environments/local/` 中的固定密钥只用于本机。选中 `local` 环境而任一对外监听（`server.http.bind`、`server.websocket.bind`、`server.tcp.bind`、`server.udp.bind`、`server.tcp.listeners.<name>.bind` 与 `server.udp.listeners.<name>.bind`）不是回环地址时，`access.rs` 经 `App::config_rule` 登记的判定让进程以配置错误拒绝启动，[预检](../../docs/CONFIGURATION.md#配置预检)执行同一判定，公开的演示密钥不会出现在对外端口上。

## 运行

```bash
cargo run --locked -p kxed-example-full-backend
```

进程占用 `127.0.0.1` 上的 HTTP `8080`、业务 TCP `9443`、业务 UDP `9444`，以及 `config/fabric.toml` 固定的 Fabric `7900/tcp` 与 `7901/udp`；同机还要跑其他 kxed 进程时，给它们换用别的端口，或用 `KXED__FABRIC__CLUSTER__BIND`、`KXED__FABRIC__GOSSIP__BIND` 等变量改这里的端口。

`/plugins`、`/openapi.json` 与运维路径不需要凭据，其余路由要求 `Authorization: Bearer <JWT>`，访问控制见后文「安全边界」。`cargo xtask full-backend-token` 用 local 演示密钥签发 operator token，`--user <uid>` 签发普通用户 token，`--jwt-key-file <path>` 改用文件里的密钥。

```bash
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/
curl --fail -c /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
curl --fail -b /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
curl --fail --silent --output /dev/null http://127.0.0.1:8080/openapi.json
```

预期输出依次是首页文本与两次 `/plugins`；`visits` 是 session 计数，`backend` 是 cache 的实际后端，`redis` 表示是否配置了 `redis.url`：

```text
kxed full backend: HTTP + WebSocket + TCP + UDP + Task + Event
{"visits":1,"backend":"process_local","cache":"ready","database":"ready","redis":"not_configured"}
{"visits":2,"backend":"process_local","cache":"ready","database":"ready","redis":"not_configured"}
```

`/openapi.json` 由 `OpenApiPlugin` 从 handler 上的 `#[utoipa::path]` 生成：路由都用 `router.api(routes!(..))` 登记，路径与方法只写在注解里；`src/openapi.rs` 的 `ApiDoc` 只补 bearer 安全方案与标签说明，标题取 `config/openapi.toml`。WebSocket、业务 TCP 与 UDP 不在其中。

### Task、Event 与推送

```bash
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":"login"}' \
  http://127.0.0.1:8080/audit
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":" monthly report "}' \
  http://127.0.0.1:8080/compute
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' \
  'http://127.0.0.1:8080/jobs/user%3A1001?delay_ms=500'
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":"hello lobby"}' \
  http://127.0.0.1:8080/broadcast/lobby
```

预期输出：

```text
accepted
MONTHLY REPORT
queued
accepted
```

- `POST /audit` 发布 `AuditEvent`：本地订阅者把 `full_backend_audit_events_total` 加一，`every_process` 订阅者在每个进程各把 `full_backend_audit_every_process_total{source="request"}` 加一（每 30s 的 Cron 心跳发出的 `AuditEvent` 记在 `source="cron"`），`ledger` 与 `archive` 两个 durable 订阅者按投递键各写一行 `full_backend_audit_deliveries`，`GET /audit/login` 返回两者的行数。它接受 `Idempotency-Key`，503 或 504 之后按原 key 重发不会重复投递。
- `POST /compute` 去掉首尾空白后接受最多 1024 个 Unicode character，每个字符一个 Normal child，先完成一次 Map，再完成一次 MapReduce，按输入顺序拼回大写文本；响应头 `x-kxed-mapper-pids` 是实际参与执行的 OS PID 数。超过 1024 个字符在提交前返回 413，`tasks.map.per_root_in_flight = 32` 限制每张图同时运行的子任务。
- `POST /jobs/{uid}` 不带 `delay_ms` 时立即提交（Now），带 `delay_ms`（1..=60000）时按相对时长提交（After），再加 `at=true` 时换算成绝对时刻提交（At）；`delay_ms` 越界返回 400，report 编码后超过 4096 字节返回 413。到点后 Task 把报表推给 uid `user:1001` 的 WebSocket 连接。
- `POST /push/{uid}` 向一个 uid 推送，路径里的 `:` 写成 `%3A`（`/push/user%3A1001`），这个 uid 没有绑定 WebSocket 连接时返回 404；`POST /broadcast/{topic}` 向 topic 广播。
- `POST /notify/{subject}` 给默认 guard 下的 `subject` 发一条在线推送通知：通知在业务库事务里写进 notify outbox，后台 relay 按租约推给 `/ws` 上绑定同一 uid 的连接，响应体是通知 id；业务库不可用时 503，没有写入。`NotifyStore::migrations()` 并入 `SeaOrmPlugin` 的迁移，`cargo xtask db-outage` 的 postgres 与 mysql 格子用它证明业务库中断下通知不丢，见 [C4](../../docs/RELIABILITY.md#c4-数据源断连与恢复)。

WebSocket endpoint 是 `ws://127.0.0.1:8080/ws`，握手必须带 `Authorization: Bearer <JWT>`。连接建立后 handler 把 `identity.uid()` bind 为 uid（`<guard>:<sub>`，用户 JWT 落在缺省 guard `user`，`sub = 1001` 时是 `user:1001`）、加入 `lobby` 并回一帧 `bound to uid and joined lobby`；之后每一帧 `{"text":"..."}` broadcast 到所有已加入的连接。

Task 与 Cron 提交错误的状态码与重发规则见 [后台任务教程的提交与读取结果的错误](../../docs/guide/04-tasks.md#提交与读取结果的错误)：带 `Idempotency-Key` 的提交在 504 之后用原键重提，不带键的只能查询。`/tasks/sleep`、`/jobs/{uid}` 与 `/compute` 都接受这个请求头，格式见 [教程的幂等键请求头](../../docs/guide/02-http.md#幂等键请求头)。

每 30 秒的心跳 Cron 用 `App::cron` 登记，启动时排程，排程失败则启动失败。Task 重试在提交点用 `.retry(RetryPolicy::..)` 设置，业务副作用使用稳定幂等键（`.key(..)`）处理恢复和重试。

### 业务 TCP 与 UDP

业务 TCP 与 UDP 各注册一个名为 `main` 的监听（`App::tcp("main", ..)`、`App::udp("main", ..)`）。TCP 每帧为 `u32le length + payload`，第一帧 payload 是与 HTTP 相同的 JWT，验过签名、`iss`、`aud` 与 `exp` 后连接 bind 到 uid `tcp:<sub>`，后续帧原样 echo；验不过的连接照常 echo，但不 bind。UDP 数据报 payload 是 JWT，验过后 handler 把来源地址绑定到 uid `udp:<sub>` 再原样 reply，因此 `/push/udp%3A<sub>` 能写回该活动 UDP mapping；验不过的数据报只在 3 倍回复预算内 reply，不 bind。

### 日志与错误

`run()` 按默认设置安装进程日志：默认输出 info 及以上，`RUST_LOG` 可覆盖，`KXED_LOG_FORMAT=json` 改为 JSON 行，两者取值非法时进程拒绝启动；写满 8192 行缓冲时丢弃新行而不阻塞请求线程，丢弃行数是 `/metrics` 的 `kxed_log_line_drop_total`。取舍见 [`DESIGN.md`](../../docs/DESIGN.md) 的 Logging 一节。

HTTP handler 把 `Reject` 转成 `AppErr`，过载、关闭、无路由和 payload 超限使用框架定义的 503、404 或 413。`/plugins` 在数据库 ping 失败、session backend 故障或超时时返回带 `Retry-After: 1` 的 503，session 记录编解码失败与缓存自检失败返回 500。

## 安全边界

`access.rs` 安装 `AuthPlugin`，只接受用 `auth.jwt.secret` 签名的 HS256 JWT：`iss` 与 `aud` 都是 `kxed-full-backend`，`exp` 必填，`sub` 是十进制正整数（默认 `audit.actor_id_type = bigint`），可选 claim `role`。`with_access(ClaimRoles)` 把 `role` claim 作为角色，`main.rs` 把 operator 入口放进一个路由组并写 `.layer(require_role("operator"))`，缺少角色时在解析请求体之前返回 403 `forbidden`，写法与 [认证教程的角色与权限](../../docs/guide/13-auth.md#角色与权限) 相同。JWT 校验参数与路径策略（`auth.default_policy = "required"`，只把 `/plugins` 与 `/openapi.json` 列为公开）以最高优先级的 override 写入，任何配置文件或环境变量都不能关闭它们；配置目录只挂载部分文件时同样生效。

| 入口 | 无凭据 | 普通用户 token | `role=operator` token |
| --- | --- | --- | --- |
| `/plugins`、`/openapi.json`、`/healthz`、`/readyz`、`/metrics` | 允许 | 允许 | 允许 |
| `/` | 401 | 允许 | 允许 |
| `/reports`、`/reports/*` | 401 | 只看自己名下的报表 | 全部报表 |
| `/rates/usd` | 401 | 允许 | 允许 |
| `/ws` | 握手 401 | bind 到自己的 `sub` | bind 到自己的 `sub` |
| `/push/*`、`/notify/*`、`/broadcast/*`、`/jobs/*`、`/compute`、`/audit`、`/audit/*`、`/tasks/*`、`/cron/*`、`/rooms/*` | 401 | 403 | 允许 |

WebSocket 的 uid 只来自已验证 JWT 的 guard 与 subject，客户端无法在帧里声称别人的 uid。推送、广播和重型 Task 入口只接受 operator token，普通用户拿到自己的 token 也不能向其他 uid 推送或提交 Task 图。业务 TCP、UDP 没有 HTTP 认证层，`access::verified_subject` 用同一把部署密钥校验第一帧或数据报里的 JWT，验过才 `bind`。UDP 上的 JWT 只证明发包人持有 token，不证明来源地址归属，示例没有做 [`SECURITY.md`](../../SECURITY.md#连接与-udp) 所说的 nonce 质询应答，公网部署要先补上；它们的 uid 落在 `tcp:`、`udp:` 前缀下，与 WebSocket 的 `user:<sub>` uid 分开。TCP 连接不加入 `lobby`，收不到只面向 WebSocket 用户的 topic 广播。签名密钥是对称密钥，持有者能签发任意身份，只能由签发 token 的服务与本应用持有。示例不做按身份限流，公网部署仍需在入口或业务层限制 operator 调用频率。

## 分页列表、对象级授权与出站 HTTP

`src/reports.rs` 是一份写死在进程内的报表目录，演示列表分页与按对象授权；真实应用把目录换成数据库查询，分页写法见 [关系数据库教程](../../docs/guide/16-database.md#增删改查与分页)。

```bash
user="$(cargo xtask full-backend-token --user 1001)"
curl --fail -H "authorization: Bearer $user" 'http://127.0.0.1:8080/reports?per_page=2'
curl --fail -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/1
curl --silent --output /dev/null --write-out '%{http_code}\n' -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/2
```

用户 `1001` 名下有三份报表，第一页取两份，`meta` 与 `links` 给出总数 3 与下一页；第二条返回自己的报表；第三条是别人的报表，得到 404：

```text
{"data":[{"id":1,"owner":"1001","title":"January sales"},{"id":3,"owner":"1001","title":"February sales"}],"meta":{...},"links":{...}}
{"id":1,"owner":"1001","title":"January sales"}
404
```

- `GET /reports` 的参数是 `PageQuery`（`?page=&per_page=`），返回 `Collection::paged(rows, total, &page)` 即 `{data, meta, links}`；`per_page` 越界返回 400 `invalid_page`。列表逐条用 `ctx.can("view", &report)` 过滤，只含 Policy 放行的报表，`total` 也只数这些。
- `GET /reports/{id}` 先取出报表再 `ctx.authorize("view", &report).await?`。`ReportPolicy` 让 operator 看全部报表、其他人只看自己名下的；别人的报表返回 `Decision::NotFound`，与不存在的 id 同为 404 `not_found`，调用方无法据此探测 id。Policy 在 `App::policy::<Report>(ReportPolicy)` 登记，写法见 [认证教程的对象级授权](../../docs/guide/13-auth.md#对象级授权)。

`src/rates.rs` 注册 `HttpClientPlugin`，`GET /rates/usd` 用 `ctx.http()?.get(..).retry(3, 200ms).receive_json()` 读第三方汇率。上游地址 `rates.example.com` 只是演示值，部署时换成真实服务。上游不可达、503 或 429 转 503（重试用完之后），超时转 504，其余 4xx、5xx 与回包格式不对转 502，分类表见 [http-client README](../../plugins/http-client/README.md#失败分类与状态码)。`src/tests/rates.rs` 把 `HttpFake` 经 `App::provide` 交给应用，断言回包、重发次数与状态码，测试不碰真实网络。

两个模块都没有进程内状态：N>1 时每个进程独立回答，Policy 判定只依赖身份与报表本身，出站连接池各进程一份。

## 游戏房间：Resident tick 与放置亲和

`src/rooms/mod.rs` 与回合去重账本 `src/rooms/ledger.rs` 是「上万个房间、每个房间定时结算、房间状态唯一归属一个进程」这类业务的最小完整形态，Resident 的声明与生命周期见 [`RESIDENT.md`](../../docs/RESIDENT.md)。

```bash
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' -d '{"points":7}' http://127.0.0.1:8080/rooms/alpha/score
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/rooms/alpha
```

第一条累计本回合得分；第二条在下一次 tick 之前是第一行的样子，tick 封盘并结算之后是第二行的样子，`fence` 是当前激活的值：

```text
accepted
round=0 pending=7 settled=0 fence=<n>
round=1 pending=0 settled=7 fence=<n>
```

看什么：

- `GameRoom` 声明 `tick = "1s"`，owner 进程每秒调用一次 `Resident::tick`，它与消息处理走同一条 actor loop，独占 `&mut self`。`pending` 非零时 tick 把回合号加一、封进这一回合，并提交一个 `SettleRoom` Task。
- 结算 Task 带 `.affinity(TaskAffinity::new(GameRoom::NAME, room_id))`，框架用与 Resident 相同的 HRW 判据算出目标进程，结算与房间落在同一个进程，回写不跨进程。
- 幂等键 `settle-room:{fence}:{round}:{room}`：提交失败时下一次 tick 用同一个键重交，回执 `Settled { fence, round, amount }` 按 `(fence, round)` 精确去重，重放、未知回合与其他激活的回执被忽略。房间 id 最多 200 字节，保证幂等键不超过 256 字节。
- `SettleRoom` 配置 `RetryPolicy::fixed(5, 1s).idempotent()`；超过 30 次 tick 仍无回执的回合按同一幂等键重交，每次 tick 最多重交一个。
- HTTP handler 与结算 Task 都直接 `call`，没有重试循环：成员变化窗口里的 `Unavailable` 与 `Busy` 由 `residents.call_retry`（`config/residents.toml`）在调用 deadline 内吸收。到达 handler 的 `Unavailable`、`Busy`、`Superseded`、`Closed` 返回 503，`Timeout` 返回 504，`Interrupted` 与 `ReplyUndeliverable` 返回 502；`score` 没有幂等键，客户端不要对 502、504 重发。
- 房间状态只在内存里：`N=1` 下房间在本进程激活、tick 在本进程触发；`N>1` 下放置视图变化时房间以 `Relocated` 停用，新 owner 从零开始，真实业务在 `activate` 里从存储读回当前回合，写法见 [resident-sql](../resident-sql/README.md)。

`/metrics` 上 `kxed_resident_tick_total`、`kxed_resident_tick_error_total`、`kxed_resident_call_retry_total` 与 `kxed_placement_primed` 覆盖这条链路。

`src/rooms/reconcile.rs` 的对账 Task 同样带房间的亲和：第一次运行用 `ctx.checkpoint` 记下自己的进程号后 `ctx.snooze_for(200ms)`，推迟后的那次运行用 `ctx.last_checkpoint` 读回它。领取记录的进程与房间所在进程不同时这次执行经 Fabric 转发，检查点送回领取进程写进记录，推迟随应答带回，两次运行都落在房间所在进程，所以两个进程号相同：

```bash
curl --fail -H "authorization: Bearer $operator" -X POST http://127.0.0.1:8080/rooms/alpha/reconcile
```

```text
{"checkpointed_by":<pid>,"resumed_by":<pid>}
```

Task 失败（声明不重试）时返回 500。

## 跨进程 Task 与 Cron 控制面

`src/tasks_api.rs` 与 `src/cron_api.rs` 使用同一套 Task API（`ctx.submit`、`ctx.lookup_task`、`ctx.schedule_cron` 与 `ctx.lookup_cron`）提交、查询和取消任务。所有实例配置相同的 `tasks.storage.url` 与 `tasks.storage.namespace` 后，共享任务、Cron、状态和结果。本示例的 `database.url` 是内存 SQLite，Task 存储不沿用业务库，没写 `tasks.storage.url` 时落到进程工作目录下的 `sqlite://kxed-tasks.sqlite?mode=rwc`（选择规则见 [配置参考](../../docs/CONFIGURATION.md) 的 `tasks.storage.url` 行）；跨主机部署需显式配置共享 PostgreSQL、MySQL、TiDB、Redis 或 Valkey。

```bash
auth="authorization: Bearer $(cargo xtask full-backend-token)"
curl --fail -H "$auth" -X POST 'http://127.0.0.1:8080/tasks/sleep?ms=3000'
curl --fail -H "$auth" http://127.0.0.1:8080/tasks/<task-id>
curl --fail -H "$auth" http://127.0.0.1:8080/tasks/<task-id>/result
curl --fail -H "$auth" -X DELETE http://127.0.0.1:8080/tasks/<task-id>
curl --fail -H "$auth" -X POST http://127.0.0.1:8080/cron/tick
curl --fail -H "$auth" -X DELETE http://127.0.0.1:8080/cron/<schedule-id>
```

`SleepTask` 只 sleep `ms` 毫秒并返回它，所以 3 秒内查到 `running`，结果是 `{"outcome":"succeeded","value":3000}`；在它结束前 `DELETE` 得到 `{"cancel":"cancelled"}`。

| 方法与路径 | 成功响应 | 错误映射 |
| --- | --- | --- |
| `POST /tasks/sleep?ms=<0..=60000>` | `200 {"id":"<TaskId>"}` | `ms` 或 `Idempotency-Key` 非法 400；幂等键冲突 409；接纳被拒或存储不可用 503；提交确认丢失 504 `{"error":"task_commit_unknown","message":"task commit outcome is unknown","task_id":"<TaskId>"}` |
| `GET /tasks/{id}` | `200 {"status":"running"}` 等小写状态名 | id 非法 400；查无记录或 id 属于其他 Task 类型 404 `task_not_found`；结果过期 410；存储或执行进程不可用 503 |
| `GET /tasks/{id}/result` | `200 {"outcome":"succeeded","value":N}`、`{"outcome":"cancelled"}` 等 | id 非法 400；查无记录或 id 属于其他 Task 类型 404 `task_not_found`；结果过期 410；存储或执行进程不可用 503；结果解码失败 500 |
| `DELETE /tasks/{id}` | `200 {"cancel":"cancelled"}` 或 `{"cancel":"too_late","status":"..."}` | id 非法 400；查无记录或 id 属于其他 Task 类型 404 `task_not_found`；结果过期 410；存储不可用、执行进程不可达或控制面已关闭 503；控制超时或取消写入确认丢失 504 |
| `POST /cron/tick` | `200 {"id":"<CronScheduleId>"}` | 表达式或 options 非法 400；存储不可用、无执行进程或接纳超时 503；写入确认丢失 504（原样重提幂等）；声明被拒 500 |
| `DELETE /cron/{id}` | `200 {"cancel":"cancelled"}`、`already_cancelled` 或 `superseded`（旧代次已被同 id 新代次取代，计划仍在触发） | id 非法 400；查无计划或 id 属于其他 Task 类型 404 `task_not_found`；存储或控制面不可用 503 |
| `GET /cron/{id}/runs` | `200 {"runs":[{"occurrence":"..","task_id":".."}]}` | 业务库不可用 503 |
| `GET /audit/{action}` | `200 {"ledger":n,"archive":n}` | 业务库不可用 503 |
| `POST /notify/{subject}` | `200` 通知 id | 业务库不可用 503；超过 handler 期限 504 |

`GET /tasks/{id}/result` 会长轮询到终态，长任务先用 `GET /tasks/{id}` 确认状态，否则先撞上 `server.http.handler_timeout`（默认 30s，到期返回 504）。停机时仍在长轮询的请求（包括等待 MapReduce 结果的 `POST /compute`）按 [SPEC 第 13 节](../../docs/SPEC.md#13-生命周期)计为退出错误，滚动发布前先让客户端停止发起长轮询。取消写入存储后，runtime 在下一次状态轮询终止业务 future，handler 无需重复实现取消轮询。

执行进程退出不影响其他实例查询已接纳的任务；租约到期后存活执行进程重新领取，最终结果继续由同一个 TaskId 查询。执行至少一次，业务写入必须保证幂等。`CronScheduleId` 由 `(声明, 规范化表达式, payload, options)` 派生，重复 `POST /cron/tick` 拿到同一个 id，取消之后用同样内容重建会开出新的一代；`CronTick` 每次触发把 `full_backend_cron_ticks_total` 加一并按 TaskId 写一行 `full_backend_cron_runs`。

## 镜像

这个 binary 是 `deploy/` 全部拓扑使用的 image：构建与本机单容器运行见 [deploy README 的验证](../../deploy/README.md#验证)，运维端口见 [运维端口](../../deploy/README.md#运维端口)，[`entrypoint.sh`](entrypoint.sh) 启动前的预检见 [执行运维命令](../../deploy/README.md#执行运维命令)。

## 测试与验证

```bash
cargo test --locked -p kxed-example-full-backend
```

`src/tests/` 用 `TestApp` 覆盖业务 TCP、UDP 只 bind 验过的身份、local 演示密钥拒绝非回环监听、OpenAPI 文档、分页与授权、出站 HTTP，以及 durable 订阅与 Cron 的去重账本，`src/resources.rs` 的单元测试覆盖各环境的配置 overlay。下面几条在真实进程上验证同一个 binary，判据见各命令在 [xtask README](../../tools/xtask/README.md) 与 [`docs/RELIABILITY.md`](../../docs/RELIABILITY.md) 里的条目：

| 命令 | 验证什么 |
| --- | --- |
| `cargo xtask default-process-smoke` | 单进程启动到退出，房间结算结果与 Resident 计数器 |
| `cargo xtask task-cluster-smoke` | 两个进程共享 SQLite 文件时的跨进程状态、取消、结果与 Cron 新代次，执行进程被 SIGKILL 后的接管 |
| `cargo xtask rooms-cluster` | N=1 与 N=3 下的 tick、结算亲和，以及 owner SIGSTOP、SIGCONT、SIGKILL 后不重复入账 |
| `cargo xtask db-outage` | external 模式下数据源停止、暂停与黑洞时的有界失败、readiness 翻转与无重启恢复（[RELIABILITY 的 C4](../../docs/RELIABILITY.md#c4-数据源断连与恢复)） |
| `tests/deploy/container-smoke.sh` | 同一 image 的全协议与 SIGTERM 冒烟 |

## 相关教程

- [上手教程](../../docs/guide/README.md)：第 2 到 10 篇的能力都在这个 binary 里
- [扩容指南](../../docs/SCALING.md)
