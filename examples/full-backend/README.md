# Full backend

一个二进制覆盖 kxed 的完整产品表面：

- HTTP 路由和 JSON extractor
- WebSocket bind、join、push、broadcast
- `u32le` length-prefix 业务 TCP
- 业务 UDP request/reply
- `#[task]` 的 Normal、Map、MapReduce 与 Now、At、After、Cron
- 有界 Map/MapReduce child 与按序 reduce
- `#[event]` 和每进程 `#[on]`
- `#[resident(tick = "1s")]` 的游戏房间实体、周期结算与放置亲和结算 Task
- 跨进程 Task lookup、status、result、cancel 与 Cron 计划的创建、取消和同内容重建
- `#[local]` 显式本机 handler
- `ConfigRepository`、Security、Session、Cache、SeaORM 和可选 Redis plugin
- 应用指标追加到核心 `/metrics`

这个普通示例主要依赖便利 facade crate `kxed`；tokio、axum、serde 和 metrics 均通过 facade 使用。放置亲和的 `TaskAffinity` 由 capability crate `kxed-task` 拥有，示例直接依赖它取用该类型；仓库不限制应用只能走 facade。

## 配置

`ConfigLoader` 统一加载 `config/*.toml`、`config/environments/{KXED_ENV}`、`.env`、`.env.{KXED_ENV}` 和 `KXED__...` process environment。示例以自身目录作为配置根，所以可从 workspace 任意目录启动。local 配置使用 signed cookie、容量受限的 memory session 和 SQLite memory database，不需要外部服务。

`KXED_ENV=external` 切换到 Redis session 和外部 database。external overlay 将 database URL、Redis URL 和 signed-cookie key 留空，缺少 secret 时启动失败。调用方必须注入以下配置：

```bash
KXED_ENV=external \
KXED__DATABASE__URL="${DATABASE_URL:?DATABASE_URL is required}" \
KXED__REDIS__URL="${REDIS_URL:?REDIS_URL is required}" \
KXED__SESSION__COOKIE__PROTECTION__KEY_BASE64="${SESSION_KEY_BASE64:?SESSION_KEY_BASE64 is required}" \
  cargo run --locked -p kxed-example-full-backend
```

这些值由 secret 管理设施提供。local 配置中的固定 key 只保护本机示例 cookie，不是部署 secret。

## 运行

```bash
cargo run --locked -p kxed-example-full-backend
```

HTTP 验证：

```bash
curl --fail http://127.0.0.1:8080/
curl --fail -c /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
curl --fail -b /tmp/kxed-full-backend.cookie http://127.0.0.1:8080/plugins
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"login"}' \
  http://127.0.0.1:8080/audit
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":" monthly report "}' \
  http://127.0.0.1:8080/compute
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' \
  http://127.0.0.1:8080/jobs/alice
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"monthly report"}' \
  'http://127.0.0.1:8080/jobs/alice?delay_ms=500'
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"hello alice"}' \
  http://127.0.0.1:8080/push/alice
curl --fail \
  -H 'content-type: application/json' \
  -d '{"text":"hello lobby"}' \
  http://127.0.0.1:8080/broadcast/lobby
```

WebSocket endpoint 是 `ws://127.0.0.1:8080/ws`。第一帧发送 `{"text":"alice"}` 完成 uid bind 并加入 `lobby`；后续同结构消息 broadcast 到所有已加入的连接。

`/compute` 去掉首尾空白后接受最多 1024 个 Unicode character，每个字符一个 Normal child，不足 64 个时补空 child，先完成一次 Map，再完成一次 MapReduce。1024 与 `config/tasks.toml` 的 `tasks.map.per_root_children = 1024` 一致，Task 的 `max_input` 与 `max_result` 按 1024 个 4 字节字符及其大写展开留足；超过 1024 个字符在提交前返回 413。两次图任务都使用持久 Task API，`tasks.map.per_root_in_flight = 32` 限制每张图同时运行的子任务。MapReduce 按输入顺序组合文本，响应的 `x-kxed-mapper-pids` header 给出实际参与子任务执行的不同 OS PID 数。`/jobs/{uid}` 缺省即时排队；`delay_ms=1..=60000` 使用一次延时调度并在接纳后返回 `queued`，`delay_ms=0` 与超过 60000 的值返回 400，report 编码后超过 `DeliverReport` 的 4096 字节上限返回 413。

Task 提交错误按类别映射：参数或触发器非法 400，超出声明容量 413，幂等键冲突 409，接纳关闭、接纳超时与存储不可用 503。只有 503 表示可以重试。

Cron schedule 通过 `TaskService::schedule_cron` 持久接纳；重启后从已提交游标继续。Task 重试由 `TaskOptions` 配置，业务副作用使用稳定幂等键处理恢复和重试。`/metrics` 还包含 `full_backend_audit_events_total`。

HTTP handler 把 `Reject` 转成 `AppErr`，因此过载、关闭、无路由和 payload 超限使用框架定义的 503、404 或 413，而不是返回伪成功的 200 文本。Path、WebSocket login 和 TCP login 中已经拥有的 `String` 或 `Bytes` 直接移入 `Uid`；只有 UDP bind 与 reply 同时持有同一 payload 时执行一次 O(1) `Bytes` clone，不复制业务 body。

业务 TCP 默认监听 `127.0.0.1:9443`。每帧为 `u32le length + payload`，第一帧 payload 是 uid，后续帧原样 echo。业务 UDP 默认监听 `127.0.0.1:9444`，数据报 payload 是 uid；handler 把来源地址绑定到该 uid 后原样 reply，因此 `/push/{uid}` 也能写回该活动 UDP mapping。

## 安全边界

这个示例没有认证。WebSocket 与 TCP 把客户端第一帧、UDP 把数据报内容与源地址直接 bind 为 uid，任何客户端都能声称任意 uid 并收到发给它的推送；`/push/{uid}`、`/broadcast/{topic}`、`/jobs/{uid}`、`/compute`、`/tasks/*`、`/cron/*` 与 `/rooms/*` 都接受匿名请求，其中 `/compute` 每次请求写入两张持久 Task 图。这些入口只用于本机与冒烟验证，不能原样暴露到公网。真实部署要接入 `AuthPlugin`：bind 前从已认证身份取 uid，推送、广播与重型 Task 入口要求授权，并按身份限流。

## 游戏房间：Resident tick 与放置亲和

`src/rooms.rs` 是「上万个房间、每个房间定时结算、房间状态唯一归属一个进程」这类业务的最小完整形态。

```bash
curl --fail -H 'content-type: application/json' -d '{"points":7}' http://127.0.0.1:8080/rooms/alpha/score
curl --fail http://127.0.0.1:8080/rooms/alpha
```

`POST /rooms/{room}/score` 累计本回合得分，`GET /rooms/{room}` 返回 `round=已封盘回合 pending=本回合待结算 settled=已落账` 三个计数。

`GameRoom` 声明 `tick = "1s"`：owner 进程每秒调用一次 `Resident::tick`，它与 `handle` 走同一条 actor loop，因此独占 `&mut self`、不与调用并发，也只在当前 owner 上触发。`pending` 非零时 tick 把回合号加一、把 `pending` 封进这一回合，并提交一个 `SettleRoom` Task。

提交失败（接纳关闭、接纳超时、存储不可用或提交结果未知）时，封盘的回合留在房间里，下一次 tick 用同一回合号、同一金额和同一幂等键 `settle-room:{round}:{room}` 重交；已经提交成功的那次由幂等键复用，不会产生第二个结算。提交成功后该回合进入待回执集合。

`SettleRoom` 的 `TaskOptions` 带 `with_affinity(TaskAffinity::new(GameRoom::NAMESPACE, room_id))`：namespace 取该 Resident 的 `NAMESPACE`、key 取房间 id，框架用与 Resident 相同的 HRW 判据算出目标进程，于是结算 Task 与房间落在同一个进程，回写房间状态不跨进程。Task 回写用 `RoomCall::Settled { round, amount }`，房间按回合号精确去重：待回执集合里的回合入账一次并移出，迟到的旧回合照常入账，重放与未知回合被忽略，入账金额取房间自己记下的值。`SettleRoom` 配置 `RetryPolicy::fixed(5, 1s)`，`call` 在重试预算内仍失败时 Task 以 Failed 结束，该回合留在待回执集合里，`settled` 不包含它；真实业务应把回合持久化并由补偿流程重交。房间 id 最多 200 字节，保证幂等键不超过 256 字节。

两类调用方都没有重试循环：HTTP handler 与结算 Task 都是直接 `call`。成员变化窗口里的 `Unavailable` 与 `Busy` 由 `residents.call_retry`（见 `config/residents.toml`）在同一个调用 deadline 内吸收；重试次数没用完也不会为了重试而超时。到达 handler 的 `Unavailable` 因此是「当前确实没有可用 owner」，按 503 交给调用方退避。

`N=1`（默认配置）下候选集恒为本机：房间在第一次调用时本地激活，tick 在本进程触发，affinity 算出的目标也是本机，结算 Task 走本地执行。`kxed_placement_primed` 立即为 `1`，不存在归属迁移。

`N>1` 下同一份代码不变：每个 `(namespace, room_id)` 由放置视图上的 HRW 决定归属，只有 owner 进程激活该房间并触发它的 tick；带 affinity 的结算 Task 被路由到同一个进程。放置视图变化时房间以 `Relocated` 停用，新 owner 重跑 `activate` 从业务存储重建状态。框架不搬运内存，这个示例没有持久层，所以重建就是从零开始。视图 degraded 或 quorum 不成立时，激活与调用一律 `Unavailable`，重试预算耗尽后 HTTP 返回 503。

`/metrics` 上 `kxed_resident_tick_total`、`kxed_resident_tick_error_total`、`kxed_resident_call_retried_total` 与 `kxed_placement_primed` 覆盖这条链路；`cargo xtask default-process-smoke` 在真实进程上断言结算结果与这几个计数器。

## 跨进程 Task 与 Cron 控制面

`src/tasks_api.rs` 与 `src/cron_api.rs` 使用同一套 `TaskService` API 提交、查询和取消任务。所有实例配置相同的 `tasks.storage.url` 与 `tasks.storage.namespace` 后，共享任务、Cron、状态和结果。默认 URL 为 `sqlite://kxed-tasks.sqlite?mode=rwc`，文件位于进程工作目录；跨主机部署需显式配置共享 PostgreSQL 或 MySQL。

```bash
curl --fail -X POST 'http://127.0.0.1:8080/tasks/sleep?ms=3000'
curl --fail http://127.0.0.1:8080/tasks/<task-id>
curl --fail http://127.0.0.1:8080/tasks/<task-id>/result
curl --fail -X DELETE http://127.0.0.1:8080/tasks/<task-id>
curl --fail -X POST http://127.0.0.1:8080/cron/tick
curl --fail -X DELETE http://127.0.0.1:8080/cron/<schedule-id>
```

| 方法与路径 | 成功响应 | 错误映射 |
| --- | --- | --- |
| `POST /tasks/sleep?ms=<0..=60000>` | `200 {"id":"<TaskId>"}` | `ms` 超限 400；接纳被拒 503 |
| `GET /tasks/{id}` | `200 {"status":"running"}` 等小写状态名 | id 非法 400；查无记录 404；存储不可用 503；声明不匹配 409 |
| `GET /tasks/{id}/result` | `200 {"outcome":"succeeded","value":N}`、`{"outcome":"cancelled"}` 等 | id 非法 400；声明不匹配 409；结果过期 410；查无记录 404；存储不可用 503；解码失败 500 |
| `DELETE /tasks/{id}` | `200 {"cancel":"cancelled"}` 或 `{"cancel":"too_late","status":"..."}` | 存储不可用 503；控制超时 504；查无记录 404 |
| `POST /cron/tick` | `200 {"id":"<CronScheduleId>"}` | 表达式或 options 非法 400；存储不可用或接纳超时 503；声明被拒 500 |
| `DELETE /cron/{id}` | `200 {"cancel":"cancelled"}` 或 `already_cancelled` | id 非法 400；查无计划 404；声明不匹配 409；存储不可用 503 |

`GET /tasks/{id}/result` 会长轮询到终态，调用方要么先用 `GET /tasks/{id}` 确认状态，要么只对短任务直接取结果，否则先撞上 `security.request_timeout_ms`。`SleepTask` 的 `run` 只是一个 sleep。取消写入存储后，runtime 在下一次状态轮询终止业务 future，handler 无需重复实现取消轮询。

执行进程退出不影响其他实例查询已接纳的任务。租约到期后，存活执行进程重新领取并运行任务，最终结果继续由同一个 TaskId 查询。执行至少一次，业务写入必须保证幂等。

`CronScheduleId` 由 `(声明, 版本, 规范化表达式, payload, options)` 派生，所以重复 `POST /cron/tick` 拿到同一个 id，取消之后用同样内容重建会开出新的一代。`CronTick` 每次触发把 `full_backend_cron_ticks_total` 加一，该 counter 与 `full_backend_audit_events_total` 一起出现在 `/metrics`。

`cargo xtask task-cluster-smoke` 启动两个真实进程（HTTP `18281`/`18282`，`placement.quorum=2`，互为 seed），显式连接同一个临时 SQLite 文件。验证跨进程状态、取消、结果、未知 id、成功后取消与 Cron 新代次；随后确认实际执行进程并发送 SIGKILL，验证存活进程接管 Task、返回真实结果并继续运行和取消持久 Cron。

## Docker

build context 必须是仓库根目录，以便 Cargo workspace path dependency 可见：

```bash
docker build -f examples/full-backend/Dockerfile -t kxed-full-backend:local .
docker run --rm \
  --mount type=volume,source=kxed-example-tasks,target=/var/lib/kxed \
  -p 8080:8080 \
  -p 9443:9443 \
  -p 9444:9444/udp \
  kxed-full-backend:local
```

image 的工作目录是 `/var/lib/kxed`，上面的 volume 保存默认 Task 数据库。image 默认只把公网协议绑定到 `0.0.0.0`，Fabric 仍使用回环默认值，因此单容器可直接作为 N=1 backend。多实例部署必须按 [`deploy/ec2`](../../deploy/ec2/README.md) 或 [`deploy/k8s`](../../deploy/k8s/README.md) 设置共享 Task 数据源、私网 Fabric bind、advertise 和 seed。

`kxed-full-backend:local` 只用于本机验证。推送到 registry 后，生产 Kubernetes workload 必须引用 registry 返回的 `@sha256:` digest；具体命令和验证见 Kubernetes 部署文档。

仓库提供同一 image 的全协议和 SIGTERM 冒烟：

```bash
tests/deploy/container-smoke.sh
```
