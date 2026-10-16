# Full backend

一个二进制组合 kxed 的主要产品表面：

- HTTP 路由和 JSON extractor
- WebSocket bind、join、push、broadcast
- `u32le` length-prefix 业务 TCP
- 业务 UDP request/reply
- `#[task]` 的 Normal、Map、MapReduce 与 Now、At、After、Cron
- 有界 Map/MapReduce child 与按序 reduce
- `#[event]` 和在发布进程执行一次的 `#[on]`
- `#[resident(tick = "1s")]` 的游戏房间实体、周期结算与放置亲和结算 Task
- 跨进程 Task lookup、status、result、cancel 与 Cron 计划的创建、取消和同内容重建
- `ConfigRepository`、Auth（HS256 JWT）、Security、Session、Cache、SeaORM 和 Redis plugin
- `PageQuery` 与 `Collection` 的分页列表，`Policy` 与 `ctx.authorize`、`ctx.can` 的对象级授权
- `HttpClientPlugin` 与 `ctx.http()` 的出站 HTTP，测试用 `HttpFake` 替换上游
- `router.api(routes!(..))` 一处登记路由与 OpenAPI 文档，`OpenApiPlugin` 生成 `/openapi.json`
- 应用指标追加到核心 `/metrics`
- `TestApp` 加 `TestResponse` 断言的测试写法（`src/tests/`）

不在这个 binary 里的能力各有可运行的出处：自定义运维命令见 [运维命令教程](../../docs/guide/09-commands.md) 与 [mailer 示例](../mailer/README.md)，Result dispatch 见 [result-dispatch 示例](../result-dispatch/README.md)，站内信与在线通知见 [通知教程](../../docs/guide/17-notifications.md)，全文检索见 [Search 教程](../../docs/guide/12-search.md) 与 [search 示例](../search/README.md)，SSE、上传、静态文件、多语言文案与模板见 [http-features 示例](../http-features/README.md)，加密签名、对象存储与按账户限流见 [签名与 webhook 教程](../../docs/guide/18-signing-webhooks.md)、[HTTP 扩展教程](../../docs/guide/14-http-extras.md) 与 [plugin-stack 示例](../plugin-stack/README.md)，带租户的 CRUD 见 [关系数据库教程](../../docs/guide/16-database.md) 与 [fly-tenant 示例](../fly-tenant/README.md)。

这个普通示例只依赖便利 facade crate `kxed`；tokio、axum、serde、tracing、metrics、utoipa 与 `kxed::task::{TaskAffinity, RetryPolicy}` 等 Task 类型均通过 facade 使用。仓库不限制应用只能走 facade，也可以直接依赖 capability crate。

## 配置

`ConfigLoader` 统一加载 `config/**/*.toml`（文件路径即 namespace）、`config/environments/{KXED_ENV}`、`.env`、`.env.{KXED_ENV}` 和 `KXED__...` process environment。示例以编译期的自身目录（`CARGO_MANIFEST_DIR`）作为配置根，所以可从 workspace 任意目录启动；这是仓库内示例专用的写法，image 用 `KXED_CONFIG_DIR=/etc/kxed` 指定配置目录，自己的应用不调用 `App::config`，缺省按工作目录读取。未设置 `KXED_ENV` 时使用 `local` 环境：signed cookie、容量受限的 memory session、SQLite memory database，以及 `config/environments/local/` 下 `app.toml` 的演示 `app.key` 与 `auth.toml` 的演示 JWT 签名密钥，不需要外部服务。

`app.key` 是应用主密钥，标准 base64，解码后至少 64 字节；session cookie 的签名密钥按用途从它派生，不另外配置。`auth.jwt.secret` 是受保护路由的 HS256 签名密钥，标准 base64，解码后至少 32 字节。两者只有 `local` 环境带演示值，基础配置不带；其他环境缺少或为空时进程拒绝启动。它们分别由 `KXED__APP__KEY`、`KXED__AUTH__JWT__SECRET` 注入，或由配置目录里的 `app.toml`（`key = ".."`）、`auth.toml`（`[jwt] secret = ".."`）提供；显式写 `session.cookie.protection.key` 时 session 只用它。

`RedisPlugin`、`SessionPlugin::new()`、`CachePlugin::new()` 与 `SecurityPlugin::new()` 总是注册，后端由配置显式选择：`session.backend`、`cache.backend` 与 `security.rate_limit.backend` 缺省是进程内实现 `memory`，external 环境 overlay 把三者都写成 `redis`，共用 `redis.url` 指向的同一个 Redis。cache key 形如 `kxed:cache:default:<gen>:*`，带 PX 过期，部署时要核对该 Redis 的 maxmemory 与淘汰策略。`config/fabric.toml` 设了 `allow_process_local = ["rate_limit"]`：没有 Redis 的集群里整体限流上限是配置值乘以进程数，示例承认这一点；session 与 cache 没有列入，集群里没有 Redis 时启动失败。`trusted_proxy.policy = "peer"` 只写在 `config/environments/local/security.toml`，本机按直连取连接对端作限流来源；local overlay 不进 image，每个部署清单按拓扑写这个键。

`KXED_ENV=external` 切换到 Redis session 和外部 PostgreSQL 或 MySQL database。external overlay 将 database URL 与 Redis URL 留空，也不带 `app.key`，缺少 secret 时启动失败。调用方必须注入以下配置：

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__APP__KEY="${APP_KEY:?APP_KEY is required}" \
KXED__AUTH__JWT__SECRET="${AUTH_JWT_SECRET:?AUTH_JWT_SECRET is required}" \
  cargo run --locked -p kxed-example-full-backend
```

这些值由 secret 管理设施提供。`config/environments/local/` 中的固定 `app.key` 与 JWT 签名密钥只用于本机示例，不是部署 secret；image 默认 `KXED_ENV=production`，构建时经 `.dockerignore` 排除 local overlay，因此两把密钥都必须由部署注入。选中 `local` 环境而任一对外监听（`server.http.bind`、`server.websocket.bind`、业务 TCP 与 UDP 的 `server.tcp.bind`、`server.udp.bind`、`server.tcp.listeners.<name>.bind` 与 `server.udp.listeners.<name>.bind`）不是回环地址时，`access.rs` 经 `App::config_rule` 登记的判定让进程以配置错误拒绝启动（[预检](../../docs/CONFIGURATION.md#配置预检)执行同一判定），公开的演示密钥不会出现在对外端口上。

`cargo xtask db-outage` 以 external 模式连接自建的专用 PostgreSQL、MySQL、TiDB、Redis 与 Valkey 容器，在 N=1 与 N=3 下注入数据源停止、暂停与黑洞（iptables 丢包，需 `KXED_DB_OUTAGE_NETFILTER_IMAGE`），验证请求有界失败、readiness 翻转与无重启恢复，判据见 [`docs/RELIABILITY.md`](../../docs/RELIABILITY.md#c4-数据源断连与恢复) 的 C4。

## 运行

```bash
cargo run --locked -p kxed-example-full-backend
```

进程占用 `127.0.0.1` 上的 HTTP `8080`、业务 TCP `9443`、业务 UDP `9444`，以及 `config/fabric.toml` 固定的 Fabric `7900/tcp` 与 `7901/udp`；同机还要跑其他 kxed 进程时，给它们换用别的端口，或用 `KXED__FABRIC__CLUSTER__BIND`、`KXED__FABRIC__GOSSIP__BIND` 等变量改这里的端口。

`/plugins`、`/openapi.json` 与运维路径不需要凭据。其余路由（包括首页 `/` 与以后新增的路由）要求 `Authorization: Bearer <JWT>`，访问控制见后文「安全边界」。`cargo xtask full-backend-token` 用 local 演示密钥签发 operator token，`--user <uid>` 签发普通用户 token，`--jwt-key-file <path>` 改用文件里的密钥：

```bash
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/
curl --fail http://127.0.0.1:8080/openapi.json
curl --fail -c /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
curl --fail -b /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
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
  http://127.0.0.1:8080/jobs/1001
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' \
  'http://127.0.0.1:8080/jobs/1001?delay_ms=500'
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' \
  'http://127.0.0.1:8080/jobs/1001?delay_ms=500&at=true'
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":"hello 1001"}' \
  http://127.0.0.1:8080/push/1001
curl --fail \
  -H "authorization: Bearer $operator" \
  -H 'content-type: application/json' \
  -d '{"text":"hello lobby"}' \
  http://127.0.0.1:8080/broadcast/lobby
```

WebSocket endpoint 是 `ws://127.0.0.1:8080/ws`，握手必须带 `Authorization: Bearer <JWT>`。连接建立后 handler 把 JWT 的 `sub` bind 为 uid、加入 `lobby` 并回一帧 `bound to uid and joined lobby`；之后每一帧 `{"text":"..."}` broadcast 到所有已加入的连接。

`/jobs/{uid}` 不带 `delay_ms` 时立即提交（Now）；带 `delay_ms`（1..=60000）时按相对时长提交（After），再加 `at=true` 时换算成绝对时刻提交（At）。

`/compute` 去掉首尾空白后接受最多 1024 个 Unicode character，每个字符一个 Normal child，不足 64 个时补空 child，先完成一次 Map，再完成一次 MapReduce。1024 与 `config/tasks.toml` 的 `tasks.map.per_root_children = 1024` 一致，Task 的 `max_input` 与 `max_result` 按 1024 个 4 字节字符及其大写展开留足；超过 1024 个字符在提交前返回 413。两次图任务都使用持久 Task API，`tasks.map.per_root_in_flight = 32` 限制每张图同时运行的子任务。MapReduce 按输入顺序组合文本，响应的 `x-kxed-mapper-pids` header 给出实际参与子任务执行的不同 OS PID 数。`/jobs/{uid}` 缺省即时排队；`delay_ms=1..=60000` 使用一次延时调度并在接纳后返回 `queued`，`delay_ms=0` 与超过 60000 的值返回 400，report 编码后超过 `DeliverReport` 的 4096 字节上限返回 413。

Task 提交错误按类别映射：参数或触发器非法 400，超出声明容量 413，幂等键冲突 409，接纳关闭、接纳超时与存储不可用 503（带 `Retry-After: 1`）。只有 503 表示这次提交确定没有写入、可以直接重试。

存储确认丢失（`CommitUnknown`）时 Task 可能已经接纳，返回不带 `Retry-After` 的 504，响应体是 `{"error":"task_commit_unknown","message":"task commit outcome is unknown","task_id":"<TaskId>"}`。`GET /tasks/{task_id}` 查到即已接纳，但确认未知的窗口内 404 不是最终结论：SQLite group commit 中已经开始的批次会等落盘恢复后才提交，这时才查得到。

504 之后的处理：

- 带键的提交在 504 后直接用原 `Idempotency-Key` 重提即可，存储按键返回已落盘的 Task，不会产生第二个；原写入确实没有落盘时，重提接纳一个新 TaskId，此后原 id 一直 404。
- 键已经落在某个 Task 上时，再次提交得到的 504 里的 `task_id` 只是这次提交的候选 id，`GET` 一直 404，原 Task 要用同键重提取回。
- `/tasks/sleep`、`/jobs/{uid}` 与 `/compute` 都接受可选的 `Idempotency-Key` 请求头（可见 ASCII，按 Task 声明分域，`IdempotencyKeyHeader` 按调用方加作用域前缀，格式与长度上限见 [教程的幂等键请求头](../../docs/guide/02-http.md#幂等键请求头)，非法时 400）；不带它的提交在 504 后只能查询，盲目重发可能执行两次。
- Cron 的 `CronCommitUnknown` 同样回 504，schedule id 由内容派生，原样重提是幂等的。

每 30 秒的心跳 Cron 用 `App::cron` 登记，启动时排程，排程失败则启动失败；`/cron/tick` 在运行中用 `ctx.schedule_cron("* * * * * *", CronTick)` 排程并返回 schedule id。两者都持久接纳，重启后从已提交游标继续。Task 重试在提交点用 `.retry(RetryPolicy::..)` 设置，业务副作用使用稳定幂等键（`.key(..)`）处理恢复和重试。`AuditEvent` 的订阅者把 `full_backend_audit_events_total` 加一，这个 counter 在本进程首次计数后出现在 `/metrics`。另有 `ledger` 与 `archive` 两个 durable 订阅者按投递键各写一行 `full_backend_audit_deliveries`；`POST /audit` 接受 `Idempotency-Key`，503 或 504 之后按原 key 重发不会重复投递。`CronTick` 每次触发按 TaskId 写一行 `full_backend_cron_runs`。两张表在首次读写时建。

`run()` 按默认设置安装进程日志：默认输出 info 及以上，`RUST_LOG` 可覆盖，`KXED_LOG_FORMAT=json` 改为 JSON 行，两者取值非法时进程拒绝启动；日志经非阻塞写入器写 stdout，缓冲 8192 行，写满时丢弃新行而不阻塞请求线程，丢弃行数是 `/metrics` 的 `kxed_log_line_drop_total`。启动时 target `kxed::config` 的 info「configuration loaded」列出所选环境、配置目录与读到的文件。取舍见 [`DESIGN.md`](../../docs/DESIGN.md) 的 Logging 一节。

HTTP handler 把 `Reject` 转成 `AppErr`，因此过载、关闭、无路由和 payload 超限使用框架定义的 503、404 或 413，而不是返回伪成功的 200 文本。

`/plugins` 读写 session 计数、做一次 cache 写读并 ping 数据库，返回 `{"visits":N,"backend":"process_local"|"shared","cache":"ready","database":"ready","redis":"ready"|"not_configured"}`：`backend` 是 cache 的实际后端，`redis` 表示是否配置了 `redis.url`。`/openapi.json` 由 `OpenApiPlugin` 从 handler 上的 `#[utoipa::path]` 生成：HTTP 路由都用 `router.api(routes!(..))` 登记，路径与方法只写在注解里，路由表与文档不会各自漏项；`src/openapi.rs` 的 `ApiDoc` 只补 bearer 安全方案与标签说明，标题取 `config/openapi.toml`。WebSocket、业务 TCP 与 UDP 不在其中。数据库 ping 失败、session backend 故障或超时返回带 `Retry-After: 1` 的 503，与 Task 接口的暂时不可用同口径；session 记录编解码失败与缓存自检失败返回 500。

业务 TCP 与 UDP 各注册一个名为 `main` 的监听（`App::tcp("main", ..)`、`App::udp("main", ..)`）。业务 TCP 默认监听 `127.0.0.1:9443`。每帧为 `u32le length + payload`，第一帧 payload 是与 HTTP 相同的 JWT，验过签名、`iss`、`aud` 与 `exp` 后连接 bind 到 uid `tcp:<sub>`，不加入任何 topic，后续帧原样 echo；验不过的连接照常 echo，但不 bind。业务 UDP 默认监听 `127.0.0.1:9444`，数据报 payload 是 JWT；验过后 handler 把来源地址绑定到 uid `udp:<sub>` 再原样 reply，因此 `/push/udp%3A<sub>` 能写回该活动 UDP mapping；验不过的数据报只在 3 倍回复预算内 reply，不 bind。

## 安全边界

`access.rs` 安装 `AuthPlugin`，只接受用 `auth.jwt.secret` 签名的 HS256 JWT：`iss` 与 `aud` 都是 `kxed-full-backend`，`exp` 必填，`sub` 是十进制正整数（默认 `audit.actor_id_type = bigint`），可选 claim `role`。`with_access(ClaimRoles)` 把 `role` claim 作为角色，`main.rs` 把 operator 入口放进一个路由组并写 `.layer(require_role("operator"))`，缺少角色时在解析请求体之前返回 403 `forbidden`，写法与 [认证教程的角色与权限](../../docs/guide/13-auth.md#角色与权限) 相同。JWT 校验参数与路径策略（`auth.default_policy = "required"`，只把 `/plugins` 与 `/openapi.json` 列为公开）以最高优先级的 override 写入，任何配置文件或环境变量都不能关闭它们；配置目录只挂载部分文件时同样生效。

| 入口 | 无凭据 | 普通用户 token | `role=operator` token |
| --- | --- | --- | --- |
| `/plugins`、`/openapi.json`、`/healthz`、`/readyz`、`/metrics` | 允许 | 允许 | 允许 |
| `/` | 401 | 允许 | 允许 |
| `/reports`、`/reports/*` | 401 | 只看自己名下的报表 | 全部报表 |
| `/rates/usd` | 401 | 允许 | 允许 |
| `/ws` | 握手 401 | bind 到自己的 `sub` | bind 到自己的 `sub` |
| `/push/*`、`/broadcast/*`、`/jobs/*`、`/compute`、`/audit`、`/audit/*`、`/tasks/*`、`/cron/*`、`/rooms/*` | 401 | 403 | 允许 |

WebSocket 的 uid 只来自 JWT subject，客户端无法在帧里声称别人的 uid。推送、广播和重型 Task 入口只接受 operator token，普通用户拿到自己的 token 也不能向其他 uid 推送或提交 Task 图。业务 TCP、UDP 没有 HTTP 认证层，`access::verified_subject` 用同一把部署密钥校验第一帧或数据报里的 JWT，验过才 `bind`。UDP 上的 JWT 只证明发包人持有 token，不证明来源地址归属，示例没有做 [`SECURITY.md`](../../SECURITY.md#连接与-udp) 所说的 nonce 质询应答，公网部署要先补上；它们的 uid 落在 `tcp:`、`udp:` 前缀下，与 WebSocket 的数字 uid 分开。TCP 连接不加入 `lobby`，收不到只面向 WebSocket 用户的 topic 广播。签名密钥是对称密钥，持有者能签发任意身份，只能由签发 token 的服务与本应用持有。示例不做按身份限流，公网部署仍需在入口或业务层限制 operator 调用频率。

## 分页列表、对象级授权与出站 HTTP

`src/reports.rs` 是一份写死在进程内的报表目录，演示列表分页与按对象授权；真实应用把目录换成数据库查询，分页写法见 [关系数据库教程](../../docs/guide/16-database.md#增删改查与分页)。

```bash
user="$(cargo xtask full-backend-token --user 1001)"
curl --fail -H "authorization: Bearer $user" 'http://127.0.0.1:8080/reports?per_page=2'
curl --fail -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/1
curl -H "authorization: Bearer $user" http://127.0.0.1:8080/reports/2
```

- `GET /reports` 的参数是 `PageQuery`（`?page=&per_page=`），返回 `Collection::paged(rows, total, &page)` 即 `{data, meta, links}`；`per_page` 越界返回 400 `invalid_page`。列表逐条用 `ctx.can("view", &report)` 过滤，只含 Policy 放行的报表，`total` 也只数这些。
- `GET /reports/{id}` 先取出报表再 `ctx.authorize("view", &report).await?`。`ReportPolicy` 让 operator 看全部报表、其他人只看自己名下的；别人的报表返回 `Decision::NotFound`，与不存在的 id 同为 404 `not_found`，调用方无法据此探测 id。Policy 在 `App::policy::<Report>(ReportPolicy)` 登记，写法见 [认证教程的对象级授权](../../docs/guide/13-auth.md#对象级授权)。

`src/rates.rs` 注册 `HttpClientPlugin`，`GET /rates/usd` 用 `ctx.http()?.get(..).retry(3, 200ms).receive_json()` 读第三方汇率。上游地址 `rates.example.com` 只是演示值，部署时换成真实服务。上游不可达、503 或 429 转 503（重试用完之后），超时转 504，其余 4xx、5xx 与回包格式不对转 502，分类表见 [http-client README](../../plugins/http-client/README.md#失败分类与状态码)。`src/tests/rates.rs` 把 `HttpFake` 经 `App::provide` 交给应用，断言回包、重发次数与状态码，测试不碰真实网络。

两个模块都没有进程内状态：N>1 时每个进程独立回答，Policy 判定只依赖身份与报表本身，出站连接池各进程一份。

## 游戏房间：Resident tick 与放置亲和

`src/rooms/mod.rs` 与回合去重账本 `src/rooms/ledger.rs` 是「上万个房间、每个房间定时结算、房间状态唯一归属一个进程」这类业务的最小完整形态。

```bash
operator="$(cargo xtask full-backend-token)"
curl --fail -H "authorization: Bearer $operator" -H 'content-type: application/json' -d '{"points":7}' http://127.0.0.1:8080/rooms/alpha/score
curl --fail -H "authorization: Bearer $operator" http://127.0.0.1:8080/rooms/alpha
```

`POST /rooms/{room}/score` 累计本回合得分，`GET /rooms/{room}` 返回 `round=已封盘回合 pending=本回合待结算 settled=已落账 fence=当前激活`。房间状态只在内存里，归属迁到别的进程后新激活从空账本开始，`fence` 变化即表示换了一次激活；真实业务在 `activate` 里从存储读回当前回合。

`GameRoom` 声明 `tick = "1s"`：owner 进程每秒调用一次 `Resident::tick`，它与各 `Handles` 的消息处理走同一条 actor loop，因此独占 `&mut self`、不与调用并发，也只在当前 owner 上触发。`pending` 非零时 tick 把回合号加一、把 `pending` 封进这一回合，并提交一个 `SettleRoom` Task。

提交失败（接纳关闭、接纳超时、存储不可用或提交结果未知）时，封盘的回合留在房间里，下一次 tick 用同一回合号、同一金额和同一幂等键 `settle-room:{fence}:{round}:{room}` 重交；已经提交成功的那次由幂等键复用，不会产生第二个结算。`fence` 取 `ResidentCtx::fence()`：回合号每次激活从 1 重来，fence 让新激活的回合不会撞上前一次激活在结果保留期内的记录。提交成功后该回合进入待回执集合。

`SettleRoom` 提交时带 `.affinity(TaskAffinity::new(GameRoom::NAME, room_id))`：namespace 取该 Resident 的名字 `NAME`（缺省是类型名 `GameRoom`）、key 取房间 id，框架用与 Resident 相同的 HRW 判据算出目标进程，于是结算 Task 与房间落在同一个进程，回写房间状态不跨进程。

Task 回写用 `Settled { fence, round, amount }` 消息（`GameRoom` 为 `Score`、`Settled`、`Snapshot` 三种消息各实现一个 `Handles`，`call(Snapshot)` 直接拿到 `RoomSnapshot`），房间按 `(fence, round)` 精确去重：待回执集合里的回合入账一次并移出，迟到的旧回合照常入账，重放、未知回合与其他激活的回执被忽略，入账金额取房间自己记下的值。

`SettleRoom` 配置 `RetryPolicy::fixed(5, 1s).idempotent()`：确定未执行的失败与结果未知的失败都重试（房间按 `(fence, round)` 去重，重复回执被忽略），`call` 在重试预算内仍失败时 Task 以 Failed 结束，该回合留在待回执集合里；房间 id 非法（400）与 Resident 返回的其他 `Settled` 错误首次即结算，不耗尽重试预算。

tick 对超过 30 次 tick 仍无回执的回合按同一幂等键重交，每次 tick 最多重交一个：结果保留期（`tasks.results.ttl`）内重交只拿回已失败的旧句柄，保留期过后才真正重跑，回执到达后该回合移出集合。房间归属迁移后这些内存记账随旧激活一起丢失；真实业务应把回合持久化，由新激活从存储读回。房间 id 最多 200 字节，保证幂等键不超过 256 字节。

两类调用方都没有重试循环：HTTP handler 与结算 Task 都是直接 `call`。成员变化窗口里的 `Unavailable` 与 `Busy` 由 `residents.call_retry`（见 `config/residents.toml`）在同一个调用 deadline 内吸收；重试次数没用完也不会为了重试而超时。到达 handler 的 `Unavailable` 因此是「当前确实没有可用 owner」，与 `Busy`、`Superseded`、`Closed` 一样按 503 交给调用方退避，这些错误都证明本次调用没进 handler。`Timeout` 返回 504，`Interrupted` 与 `ReplyUndeliverable` 返回 502：owner 可能已经执行，`score` 没有幂等键，客户端按 503 重发会让同一笔得分入账两次，滚动发布时的在途请求正是这种情况。

`N=1`（默认配置）下候选集恒为本机：房间在第一次调用时本地激活，tick 在本进程触发，affinity 算出的目标也是本机，结算 Task 走本地执行。`kxed_placement_primed` 立即为 `1`，不存在归属迁移。

`N>1` 下同一份代码不变：每个 `(GameRoom::NAME, room_id)` 由放置视图上的 HRW 决定归属，只有 owner 进程激活该房间并触发它的 tick；带 affinity 的结算 Task 被路由到同一个进程。放置视图变化时房间以 `Relocated` 停用，新 owner 重跑 `activate` 从业务存储重建状态。框架不搬运内存，这个示例没有持久层，所以重建就是从零开始。视图 degraded 或 quorum 不成立时，激活与调用一律 `Unavailable`，重试预算耗尽后 HTTP 返回 503。

`/metrics` 上 `kxed_resident_tick_total`、`kxed_resident_tick_error_total`、`kxed_resident_call_retry_total` 与 `kxed_placement_primed` 覆盖这条链路；`cargo xtask default-process-smoke` 在真实进程上断言结算结果与这几个计数器。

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

`GET /tasks/{id}/result` 会长轮询到终态，调用方要么先用 `GET /tasks/{id}` 确认状态，要么只对短任务直接取结果，否则先撞上 `server.http.handler_timeout`（默认 30s，到期返回 504）。停机时仍在长轮询的请求（包括等待 MapReduce 结果的 `POST /compute`）在 HTTP drain 切片（总窗口的 10%）到期后被取消，按 [SPEC](../../docs/SPEC.md) 第 13 节计为退出错误，进程以非零状态退出；滚动发布前先让客户端停止发起长轮询，或接受这次非零退出。`SleepTask` 的 `run` 只是一个 sleep。取消写入存储后，runtime 在下一次状态轮询终止业务 future，handler 无需重复实现取消轮询。

执行进程退出不影响其他实例查询已接纳的任务。租约到期后，存活执行进程重新领取并运行任务，最终结果继续由同一个 TaskId 查询。执行至少一次，业务写入必须保证幂等。

`CronScheduleId` 由 `(声明, 规范化表达式, payload, options)` 派生，所以重复 `POST /cron/tick` 拿到同一个 id，取消之后用同样内容重建会开出新的一代。`CronTick` 每次触发把 `full_backend_cron_ticks_total` 加一，这两个 counter 都用 `kxed::metrics::counter!` 记录，在本进程首次计数后出现在 `/metrics`，读取方把缺失的序列按 0 计。

`cargo xtask task-cluster-smoke` 启动两个真实进程（HTTP `18281`/`18282`，`placement.quorum=2`，互为 seed），显式连接同一个临时 SQLite 文件。验证跨进程状态、取消、结果、未知 id、成功后取消与 Cron 新代次；随后确认实际执行进程并发送 SIGKILL，验证存活进程接管 Task、返回真实结果并继续运行和取消持久 Cron。

## Docker

build context 必须是仓库根目录，以便 Cargo workspace path dependency 可见：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
export KXED__AUTH__JWT__SECRET="$(head -c 48 /dev/urandom | base64)"
export KXED__APP__KEY="$(head -c 64 /dev/urandom | base64 | tr -d '\n')"
docker run --rm \
  --env KXED__AUTH__JWT__SECRET \
  --env KXED__APP__KEY \
  --env KXED__SECURITY__TRUSTED_PROXY__POLICY=peer \
  --mount type=volume,source=kxed-example-tasks,target=/var/lib/kxed \
  -p 8080:8080 \
  -p 9090:9090 \
  -p 9443:9443 \
  -p 9444:9444/udp \
  kxed-full-backend:local
```

image 默认 `KXED_ENV=production`，不加载 local 演示密钥，未注入 `auth.jwt.secret` 或 `app.key` 时拒绝启动；`security.trusted_proxy.policy` 同样不在 image 里，直连运行写 `peer`，放在改写 `X-Forwarded-For` 的代理后面写 `forwarded_headers`，不写时 HTTP 绑在 `0.0.0.0` 的进程拒绝启动；对这个容器签发 token 用 `cargo xtask full-backend-token --jwt-key-file <保存同一密钥的文件>`。image 的工作目录是 `/var/lib/kxed`，上面的 volume 保存默认 Task 数据库。容器里 HTTP 绑定 `0.0.0.0`，运维端点 `/healthz`、`/readyz` 与 `/metrics` 只在 management 端口 9090 上应答，8080 上没有它们，所以本机探测走 `http://127.0.0.1:9090/healthz`。image 默认只把公网协议绑定到 `0.0.0.0`，Fabric 仍按 `config/fabric.toml` 绑定回环 `127.0.0.1:7900` 与 `127.0.0.1:7901`（`seeds` 为空，框架自身的缺省是内核分配的回环端口），因此单容器可直接作为 N=1 backend。多实例部署必须按 [`deploy/ec2`](../../deploy/ec2/README.md) 或 [`deploy/k8s`](../../deploy/k8s/README.md) 设置共享 Task 数据源、私网 Fabric bind、advertise 和 seed。

image 的 `ENTRYPOINT` 是 [`entrypoint.sh`](entrypoint.sh)。参数里没有命令词（什么都不带，或只有 `--env staging`、`-v` 这类全局选项）或命令词是 `serve` 时，它先用这组全局选项运行 `config check`，通过后再启动服务：`serve --env staging` 与 `--env staging` 预检的都是 staging。`--json` 与 `--color` 只作用于命令结果，`serve` 不接受：启动服务的参数里带了它们时入口脚本不预检，直接以 64 退出。带其他命令词时直接执行这条运维命令，不预检，stdout 只有命令的结果，例如在上面的 `docker run` 末尾加 `task dead list --json` 或 `--env staging task list`；`--help` 与 `--version` 同样不预检。在运行中的容器里执行命令的写法见 [执行运维命令](../../deploy/README.md#执行运维命令)。

`kxed-full-backend:local` 只用于本机验证。推送到 registry 后，生产 Kubernetes workload 必须引用 registry 返回的 `@sha256:` digest；具体命令和验证见 Kubernetes 部署文档。

仓库提供同一 image 的全协议和 SIGTERM 冒烟：

```bash
tests/deploy/container-smoke.sh
```
