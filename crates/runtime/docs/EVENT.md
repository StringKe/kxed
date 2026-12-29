# Event 订阅与投递

[运行时](../README.md)

用 `#[event]` 标记载荷，发布时写 `ctx.emit(event).await?`。发布成功时订阅者可能还没有执行。需要等待处理结果时，先看 [Task、结果派发与 Event 的区别](../../../docs/reference/SPEC.md#7-taskresult-dispatch-和-event)。向客户端推送消息用 [Presence](PRESENCE.md)。

## 1. 发布与投递

### 三种投递模式

| 订阅声明 | 适用场景 | 直接发布时的投递保证 |
| --- | --- | --- |
| `#[on(E)]` | 本机通知 | `Once` 只投递到发布进程，至多一次 |
| `#[on(E, every_process)]` | 刷新各节点缓存 | `EveryProcess` 经 `KIND_EVENT` 发给每个在线实例，各至多一次 |
| `#[on(E, durable)]` | 发送邮件、写外部系统 | `Durable` 为每个订阅写一条[持久任务](#2-持久订阅)，至少一次，重试耗尽进入死信 |

前两种模式使用内存队列，离线或队列满时不补发。持久订阅需要[持久 Task 存储](TASK-STORAGE.md#facade-配置)。主包检测到持久订阅但配置了内存模式或内存 SQLite 时，配置预检和启动都会失败。

例如，订单付款后立即发送通知，可以用 `ctx.emit(paid).key("order-paid-71").await?`。若订阅者必须能读取刚写入的订单，把 `.within(&txn)` 放在 `.await` 前，并在同一业务事务中提交。见[事务内发布](#事务内发布约定)和[提交、回滚测试](../../kxed/tests/durable_event/durable_event/after_commit.rs)。

### 发布入口与订阅签名

- 用 `ctx.emit(e).await` 发布。`Emit<'_, E>` 实现 `Future`，结果是 `Result<(), EmitError>`。
- 未轮询就丢弃时，事件不会发出，运行时写一条含 `event_name` 的 warn。`let _ = ctx.emit(e);` 会触发 Clippy 的 `let_underscore_future`。
- **生命周期边界**：`AppState` 未装 `EventService`、处于启动屏障之前或 `EventPlugin` 完成 drain 之后，调用返回 `EmitError::Emit(Reject::Closed)`；`begin_shutdown` 到 drain 之间仍可正常发布。同一进程允许存在多个独立的 `EventService`。
- **拒收提取**：`EmitError::reject()` 取出 Event 自身的同步拒收（`Encode` 与 `Emit` 两个变体）；持久订阅接纳失败时返回 `None`。

用 `#[on(EventType)]` 标注服务端异步订阅函数，签名在编译期校验：

- **上下文参数**：普通订阅写 `async fn h(event: E)` 或 `async fn h(ctx: &AppCtx, event: E)`；`durable` 订阅还可写 `async fn h(ctx: &TaskCtx, event: E)`。
- **返回类型**：支持 `()` 或 `Result<(), E2>`。返回 `Err` 记为一次投递失败（`EventOnOutcome::Failed`）；`durable` 订阅的错误类型 `E2` 必须实现 `CallFailure`。
- **编译期拦截**：按值传上下文、首参末段不是 `AppCtx` 或 `TaskCtx`（不接受类型别名）、非 `durable` 订阅写 `&TaskCtx`、省略事件参数（不读字段应写 `_: E`）或返回其他类型，编译期直接报错并给出正确写法。
- **载荷**。CBOR 支持 `#[serde(flatten)]` 和 `serde_json::Value`。见 [SPEC 第 7.10 节](../../../docs/reference/SPEC.md#710-载荷编码与兼容)。
- **注册上限**。每个二进制中 `#[event]` 与 `#[on]` 各限 1024 个（`MAX_EVENT_REGISTRATIONS`）。超限时 `EventPlugin` 启动失败。

- **属性互斥**：旧参数 `once` 编译报错并提示删除；`every_process` 与 `durable` 互斥；`name` 与 `aliases` 只能标在 `durable` 订阅上。
- 给既有事件[增加持久订阅](../../../docs/guide/12-events.md#durable-订阅与业务事务同提交)时，发布代码不变。先配置 Task 存储，并将载荷控制在 Task 输入上限内。
- 无 `durable` 订阅且未用 `.within` 的事件不访问 `TaskService`。
- **底层直调边界**：facade 只导出 `ctx.emit`。直接依赖 `kxed-runtime` 调用 `EventService::emit` 或 `AppCtxEventFanout::emit_fanout` 时只投递前两类，跳过 `durable` 订阅者会累加 `kxed_event_durable_skip_total{name}` 并限频写 warn。

### 进程内队列预算与返回值

- **双层容量**：每个 subscriber queue 上限为 256 条与 1 MiB，全部本地订阅者共享 64 MiB 进程级载荷预算（当前用量见 `kxed_event_in_flight_bytes`）。
- **O(1) 扇出与分片快照**：同一次 `emit` 的进程级配额只占一份，各订阅者共享 `Bytes` 与 lease，另各自持有队内配额直到 handler 结束。订阅表按事件名分 64 个分片，扇出前只克隆不可变 `Arc` 快照，不持锁执行，大事件不阻塞其他事件。
- **满载丢弃计数**：任一配额不足时丢弃对应本地投递，递增 `kxed_event_drop_total{name}`（另含已关闭队列与 drain 放弃项，本机注册名 0 值也输出）及 `kxed_event_admission_reject_total`：

| 拒绝 scope | 计数粒度 |
|---|---|
| `process_bytes` | 扇出前整次拒绝，按该事件的本地订阅者数计入 |
| `subscriber_bytes`、`subscriber_items` | 按每个被拒的本地订阅者计 1 |

事件没有 `durable` 订阅者时，`emit` 的返回值只看「本机或远端是否有任意一方接纳」（下表错误均包在 `EmitError::Emit(..)` 中）：

| 接纳结果 | `emit` 返回 | 指标记录 |
|---|---|---|
| 本机至少 1 个订阅者接纳，跨进程投递全部 `Busy`、断连或被拒 | `Ok` | 对端失败计入 `kxed_topic_partial_busy_total` |
| 本机已接纳，但本机 Fabric 在发送前关闭 | `Ok` | 计入 `kxed_fabric_tell_reject_total` |
| 本机未接纳、无任何对端接纳，且至少一个对端 `Busy` | `Busy`（503 `busy`，`NotExecuted`） | 无 |
| 本机未接纳，全部对端已断连 | `PeerDead`（`NotExecuted`） | `kxed_fabric_tell_reject_total{reason="peer_dead"}`（不计 `kxed_fabric_tell_busy_total`） |
| 本机有订阅者且全部拒收，无可用对端（N=1 或无 `every_process` 对端） | `Busy`（503 `busy`，`NotExecuted`） | `kxed_event_drop_total` 与 `kxed_event_admission_reject_total` |
| 本机无订阅者且无对端 | `Ok` | 无 |

只要返回 `Busy` 或 `PeerDead`，就证明没有任何订阅者接纳，调用方退避重发不会造成重复执行。

- **帧头上限预检**：本机扇出前统一校验 65536 字节跨进程帧上限（有效载荷预算为 `MAX_PAYLOAD - 8 - Event::NAME.len()`），超限返回 `Reject::TooLarge`，序列化报错返回 `Reject::Encode`（`category=codec`）。
- **跨进程投递**。帧头含 magic 前缀和 `Event::NAME`。启用 `otel` 后额外携带 25 字节 trace context，处理函数在 `event.handle` span 内执行。接收端复制帧入队，释放读缓冲。
- **坏帧**。帧头损坏或名称不符时只计 `kxed_event_wire_reject_total`，不计 `kxed_fabric_inbound_drop_total`。`category=decode` 的 warn 每 30 秒最多一条。
- **解码失败与 panic 隔离**：载荷解码失败不调 handler，计 `kxed_event_decode_reject_total` 并每 30 秒限频写 warn；handler panic 独立捕获隔离并计 `kxed_event_panic_total`。
- **名字唯一性**：`Event::NAME` 同时作为跨进程声明名与 WebSocket JSON 的 `kind`，重名在启动前拦截（见 [SPEC 第 7.12 节](../../../docs/reference/SPEC.md#712-跨进程名字与改名)）；向客户端连接推送事件请用 `push` 或 `broadcast`。

### 防放大闸门

`#[on(E, every_process)]` 会在 N 个活实例上各跑一次，框架在其动态作用域内拦截会产生全集群持久副作用的调用：

- **拦截提交 Task 与 Cron**：调用 `TaskService::submit`、`AppCtxTasks` 或 `schedule_cron` 同步返回 500 `ForbiddenOrigin`（code `task_origin_forbidden`，`Settled`）。
- **拦截再次 `ctx.emit`**：调用 facade `ctx.emit(..)` 同步返回 `EmitError::Submit(ForbiddenOrigin)`；底层 `emit_fanout` 触发的缺省订阅沿用同一来源标记，同样受拦。
- **不拦截项**：缺省 `#[on(E)]` 与 `#[on(E, durable)]` 不受限制；`every_process` 内调用 `ResidentRef`（计 `kxed_resident_call_from_event_total`）、`push` / `broadcast` 或直接写库仍会执行 N 次，由业务自行保证幂等。

### 级联跳数与处理超时

订阅函数里再发事件，会形成一条事件链。链上每往下一层，跳数加一。跳数达到上限后再发布，`ctx.emit` 返回 `EmitError::MaxHopsExceeded`，事件不投递。这道限制用来切断两个订阅者互相触发的死循环。

上限由 `event.max_hops` 设置，缺省 8，取值 1 到 32。确实需要更长的链时再调大。

缺省订阅和 `every_process` 订阅的单次执行受 `event.handler_timeout` 限制，缺省 30 秒。超时的调用被取消，计入 `kxed_event_handler_timeout_total{name}`，不会重试。耗时或必须完成的处理改用 `durable` 订阅，它按 Task 的超时和重试执行。

### 插件发出的事件

插件不知道应用里的事件类型，只能按名字发 JSON。要接收，在应用里声明同名的 `#[event]`，字段按需挑选。例如订阅[统一身份](../../plugins/docs/IDENTITY.md)的账号合并事件。

<!-- 不编译：需要 identity 插件与持久 Task 存储，move_orders 的处理逻辑由应用填写 -->
```rust,ignore
#[event(name = "identity.user.merged")]
struct AccountMerged {
    realm_id: String,
    from_user_id: i64,
    to_user_id: i64,
}

#[on(AccountMerged, durable)]
async fn move_orders(event: AccountMerged) {
    // 把 from_user_id 名下的订单改到 to_user_id
}
```

- 名字写错或没有声明时，事件被直接丢弃，发布方仍得到成功。
- 身份插件发事件时不等待结果，发布失败不会报错。不能漏掉的数据迁移，要另有定时核对。

编写插件时用 `kxed_core::event_bus::PluginEventBus`。`EventPlugin` 把它放进应用状态，`PluginEventBus::from_state` 在没有 `EventPlugin` 时返回 `None`。`emit(name, &payload)` 立即发布。和数据库事务配合时，先把事件收进 `PendingEvents`，事务提交后调用 `pending.dispatch(&bus)`。回滚时丢掉它即可。提交后、派发前进程退出会丢事件，不能丢的事件改用事务内发布。

直接依赖 `kxed-runtime` 的代码还能取 `RuntimeEventEmitter`。它提供 `emit_within(event, &tx, options)`，在事务内发布类型化事件。主包 `kxed` 没有导出这两个类型。

---

## 2. 持久订阅

### 链式方法与投递路径

`ctx.emit(event)` 在首次 poll 时编码并发布（`E: Event` 约束直接标在 `emit` 上，漏写 `#[event]` 报错落在调用处），提供三个可选链式修饰方法：

| 链式方法 | 作用与约束 |
|---|---|
| `.key(impl Into<String>)` | 指定稳定业务键（如订单号），`.await` 时按 Task 幂等键规则校验，非法返回 400 `Submit(InvalidOptions(..))`（code `task_invalid_idempotency_key`）；对持久记录去重，不带 `.within` 时缺省与 `every_process` 订阅每次仍会执行 |
| `.maybe_key(Option<impl Into<String>>)` | 可选幂等键（如请求头 `IdempotencyKeyHeader`，已自动带调用方作用域前缀）：`Some` 等同 `.key`，`None` 等同不设键 |
| `.within(&txn)` | 将本次发布并入调用方的 SeaORM `DatabaseTransaction`，全部订阅者在事务提交后才执行，回滚则全部不执行；固定要求 SQL Task 存储（非事务连接编译报错） |

```mermaid
flowchart LR
    subgraph direct["直接 ctx.emit(event).await"]
        e1["整批接纳各 durable 订阅者的持久 Task"] --> e2["接纳成功后再扇出本机与 every_process 队列"]
    end
    subgraph tx["事务内 ctx.emit(event).within(&txn).await"]
        t1["同一数据库事务写入各 durable 记录 + after commit 记录"] --> t2["业务事务提交"]
        t2 --> t3["worker 各自领取 durable 记录执行"]
        t2 --> t4["worker 领取 after commit 记录后派发缺省与 every_process"]
    end
```

- **独立持久记录**：每次发布为每个 `durable` 订阅者接纳一条声明名为 `kxed.event.durable` 的持久 `NormalTask`，由领取记录的 worker 进程执行，不进本机内存队列也不走 `KIND_EVENT`。
- **幂等键**。每条记录用 `blake3(event_id + 订阅者名)`，派生上下文为 `kxed.event.durable.delivery.v1`。
  - 未设 `.key` 时，每次发布随机生成 `event_id`。
  - 设置 `.key` 后，`event_id` 由 `E::NAME` 和调用方的键派生，上下文为 `kxed.event.durable.caller-key.v1`。
  - [保留期内](TASK.md#4-deadlineretry-和幂等)同键重发复用记录。内容不同则返回 `Submit(IdempotencyConflict)`。
- **直接发布**。不传 `.within` 时先接纳 `durable` 记录。内置 SQL 在一个事务内写入，Redis 用一次脚本写入。按[批量提交](TASK.md#批量提交)限制，一次直接发布最多接纳 1000 条持久记录。SQLite 4 个订阅者的延迟见 [BENCH 第 3.9 节 S26](../../../benchmark/docs/BENCH.md#39-性能面)。
  - 整批明确拒绝时不写入任何新增记录，跳过普通与 `every_process` 订阅。若存储返回 `UnsupportedBackend`，改为逐条接纳，最多并发 8 条。首次失败后停止启动新请求，等待在途请求结束，保留已接纳的记录。见[整批拒绝和回退测试](../../kxed/tests/durable_event/durable_event/lossy_store/batch.rs)。
  - 全部接纳后才向内存队列派发。即使所有队列都满也返回 `Ok(())`，仅计 `kxed_event_drop_total{name}` 或写 debug 日志，避免无键重发导致重复执行。
  - 命令进程不加入集群。直接发布混合订阅事件时，它接纳持久记录，跳过其余订阅并写警告。需要服务进程在提交后投递时用 `.within(&txn)`。
- **事务提交后派发**。`.within(&txn)` 除写入 `durable` 订阅外，另写一条保留名为 `after commit` 的记录。`.key` 同样生效。
  - 提交后由领取记录的 worker 派发普通和 `every_process` 订阅。此时订阅者能读到已提交的业务行。
  - 无人接纳时返回 `event_committed_not_executed`（`NotExecuted`），退避重试。订阅方须处理重复投递。
  - 混用旧进程时，`HandlerMissing` 可能耗尽重试次数。等升级完成后调用 `TaskService::requeue_dead` 重放死信。

### 异常分类与死信错误码

| 阶段与条件 | 框架行为与返回结果 |
|---|---|
| handler 返回 `Err`，`class()` 为 `NotExecuted` 或 `Indeterminate` | 从 500ms 起指数退避，最多尝试 10 次（含首次，最多再试 9 次），耗尽后进入死信（固定使用 `RetryPolicy::at_least_once()`） |
| handler 返回 `Err`，`class()` 为 `Settled` | 不重试，直接进入死信 |
| handler panic | 按同一指数退避策略重试 |
| 本 binary 未注册该订阅者（`HandlerMissing`）或订阅者改听其他事件（`EventMismatch`） | 归为 `Indeterminate` 退避重试，耗尽进死信；补上 `aliases` 后调 `TaskService::requeue_dead` 重放 |
| 载荷解码失败（`Rejected`） | 归为 `Settled`，直接进入死信 |
| 有 `durable` 订阅者但独立组装的 `TaskPlugin` 使用内存模式 | 返回 `EmitError::DurableStorageRequired` |
| `.within(..)` 遇到 Redis、显式内存模式或未打开存储的 `TaskPlugin` | 返回 `EmitError::TransactionUnsupported`；自建或 `App::task_store` 注入的 SQL 存储均可参事务 |
| 单条记录（含 `after commit`）超出 `min(MAX_TASK_INPUT_BYTES, tasks.ready.bytes)` | 提交前拦截，返回 413 `EmitError::Encode(Reject::TooLarge)`，全部订阅者均不接纳 |
| 编码失败或底层 Task 接纳拒绝 | 分别返回 `EmitError::Encode(Reject)`、`Submit(TaskSubmitError)` |
| 存储提交确认丢失 | 返回 504 `EmitError::Submit(Storage(CommitUnknown(task_id)))`（`Indeterminate`）；带同一 `.key(k)` 重发幂等 |
| 存储不支持批量，逐条接纳时部分成功 | 返回 504 `EmitError::PartiallyAdmitted { admitted, error }`（`Indeterminate`）。`admitted` 按订阅顺序列出已接纳者 |

遇到 `CommitUnknown` 或 `PartiallyAdmitted`，在幂等键保留期内用原键和相同载荷重发，已接纳的持久记录会复用。首次未指定键时，重发会产生新的事件 ID，应先核对已有记录。直接发布时，普通订阅不按键去重。消费端另用 `ctx.delivery_key()` 保护写库或外部调用。参见[同键重发测试](../../kxed/tests/durable_event/keyed_delivery.rs)。

查询死信或失败记录时，用 code 区分失败原因。

| code | 失败分类 | 含义 |
|---|---|---|
| `event_durable_handler_not_registered` | `Indeterminate` | 当前 binary 没有声明该订阅者，退避重试等待新版本进程接手 |
| `event_durable_event_mismatch` | `Indeterminate` | 订阅者改听了另一个事件类型，处理同上 |
| `event_durable_failed` | `Indeterminate` | 订阅者返回可能已执行的失败，按退避策略重试 |
| `event_durable_rejected` | `Settled` | 订阅者无法解码该事件载荷，直接进入死信 |
| `event_durable_settled` | `Settled` | 订阅者返回确定不可恢复的失败，直接进入死信 |
| `event_committed_not_executed` | `NotExecuted` | `.within` 事务提交后，缺省与 `every_process` 订阅无一方接纳，退避重试 |

编写持久订阅时，按错误是否可以重试选择返回值。

- **下游去重键 `ctx.delivery_key()`**：首参写 `ctx: &TaskCtx` 时可取由 `event_id` 与订阅者名派生的稳定 `IdempotencyKey`（改订阅者名会换键），供写库幂等或作为外部请求幂等号（如邮件 Message-ID）。
- **自动重试**。未显式分类的 `AppErr` 按状态码推导。503 为 `NotExecuted`，其余 5xx 为 `Indeterminate`。持久订阅处理函数返回的这两类错误都包装为 `event_durable_failed`，按 `Indeterminate` 处理。处理函数应能识别重复投递，见[重试分类](../../../docs/reference/SPEC.md#121-跨能力调用一览)。
- **直接进死信**。不可恢复的校验失败返回 4xx、`Settled` 变体或 `AppErr::invariant`。普通 Task 可用 `#[task(dead_letter, retry = "at_least_once")]` 启用相同策略。
- **死信长度**。事件名、订阅者名和 `Display` 文本各按字符边界截断至 1024 字节，总长最多 4 KiB。错误格式为 `durable subscriber <订阅者> of <Event> failed: <原因>`。
- **找不到处理函数**。`HandlerMissing` 与 `EventMismatch` 共用每 10 秒一条的告警。应用启动时最多检查 16 页死信和 512 条未结束记录。
- 按 `(订阅者, Event)` 查告警和 `kxed_event_durable_handler_missing_records`。`truncated = true` 表示超出扫描范围。参见[改名规则](../../../docs/reference/SPEC.md#712-跨进程名字与改名)。

### 事务内发布约定

在业务事务内发布事件时，按以下顺序处理。

- **配置存储**。应用仅用普通订阅调用 `.within(&txn)`，且没有任何 Task 声明或 `durable` 订阅者时，须显式将 `tasks.storage.url` 指向同一业务 SQL 库。
- **开启写事务**。调用 `db.begin_write().await?`（`kxed::task::storage::BeginWrite`）以 IMMEDIATE 模式开启，避免 SQLite 读事务升级写锁时触发 503 `task_storage_unavailable`。
- **写入和回滚**。`.within(&txn)` 把全部 `durable` 记录和 `after commit` 一起[写入事务](TASK-STORAGE.md#事务内接纳)。失败不返回 `PartiallyAdmitted`。
  - 出错时必须回滚并丢弃事务，才能保证 `NotExecuted`。可用 `?` 把 `EmitError` 转为 `AppErr`，恢复规则见 [TASK 第 7 节](TASK.md#7-n1n1fabric-adapter-和-durability)。
