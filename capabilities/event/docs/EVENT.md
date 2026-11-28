# Event

Event 是有界通知 capability：发布方只管投递，不等待订阅方处理完成，投递保障由订阅处的属性决定。它与 Task、result dispatch 的分工见 [SPEC 第 7 节](../../../docs/SPEC.md#7-taskresult-dispatch-和-event)。

> [!NOTE]
> 普通订阅与 `every_process` 订阅是进程内存有界扇出，不存历史、离线不补收；凡是不能丢的业务副作用（发信、扣减、写外部系统），订阅处声明 `#[on(E, durable)]`。

## 1. 发布与投递

### 发布入口与订阅签名

用 `#[event]` 标注载荷结构体后，全框架只有一个发布入口 `ctx.emit(event)`（由 prelude 匿名引入 `AppCtxEvent`）：

- **惰性编码与等待**：调用返回实现 `Future` 的 `Emit<'_, E>`，`.await` 后得到 `Result<(), EmitError>`。不 `.await` 直接丢弃时事件不会发出，`let _ = ctx.emit(e);` 会触发 clippy 的 `let_underscore_future`，从未 poll 就丢弃会写一条带 `event_name` 的 warn。
- **生命周期边界**：`AppState` 未装 `EventService`、处于启动屏障之前或 `EventPlugin` 完成 drain 之后，调用返回 `EmitError::Emit(Reject::Closed)`；`begin_shutdown` 到 drain 之间仍可正常发布。同一进程允许存在多个独立的 `EventService`。
- **拒收提取**：`EmitError::reject()` 取出 Event 自身的同步拒收（`Encode` 与 `Emit` 两个变体）；持久订阅接纳失败时返回 `None`。

用 `#[on(EventType)]` 标注服务端异步订阅函数，签名在编译期校验：

- **上下文参数**：普通订阅写 `async fn h(event: E)` 或 `async fn h(ctx: &AppCtx, event: E)`；`durable` 订阅还可写 `async fn h(ctx: &TaskCtx, event: E)`。
- **返回类型**：支持 `()` 或 `Result<(), E2>`。返回 `Err` 记为一次投递失败（`EventOnOutcome::Failed`）；`durable` 订阅的错误类型 `E2` 必须实现 `CallFailure`。
- **编译期拦截**：按值传上下文、首参末段不是 `AppCtx` 或 `TaskCtx`（不接受类型别名）、非 `durable` 订阅写 `&TaskCtx`、省略事件参数（不读字段应写 `_: E`）或返回其他类型，编译期直接报错并给出正确写法。
- **载荷与注册上限**：载荷用 CBOR 编码，支持 `#[serde(flatten)]` 与 `serde_json::Value`（兼容规则见 [SPEC 第 7.10 节](../../../docs/SPEC.md#710-载荷编码与兼容)）。单个 binary 内 `#[event]` 与 `#[on]` 各至多注册 1024 个（`MAX_EVENT_REGISTRATIONS`），超出时 `EventPlugin` 启动失败。

### 三种投递模式

发布处代码固定写 `ctx.emit(event).await`，实际投递行为完全由订阅声明的 `OnDelivery` 决定：

| 订阅声明 | `OnDelivery` | 执行次数与保障 | `ctx.emit` 的投递路径 |
|---|---|---|---|
| `#[on(E)]` | `Once`（缺省） | 仅在 `emit` 所在进程执行 1 次，至多一次；带 `.within` 时提交后至少一次 | 进入本机 subscriber queue |
| `#[on(E, every_process)]` | `EveryProcess` | 每个活进程各执行 1 次（N 进程跑 N 次），至多一次；带 `.within` 时同上 | 进入本机队列，并经 `KIND_EVENT` 扇出到全部活进程 |
| `#[on(E, durable)]` | `Durable` | 每个订阅者至少执行 1 次，失败按退避重试，用尽进死信 | 为每个订阅者向共享存储写入一条持久 Task（见[第 2 节](#2-持久订阅)） |

进程 A 调用一次 `ctx.emit(event).await` 时，三类订阅各自的数据流向如下：

```mermaid
flowchart TD
    emit["进程 A：ctx.emit(event).await"] --> d{"订阅声明"}
    d -->|"on(E)，缺省"| once["进入 A 的本机队列<br/>只在 A 执行一次，不持久，至多一次"]
    d -->|"on(E, every_process)"| every["进入 A 的本机队列，并经 session 发给每个活进程<br/>N 个进程各执行一次，不持久，至多一次"]
    d -->|"on(E, durable)"| dur["为每个订阅者写一条持久 Task 到共享存储"]
    dur --> run["任一有执行资格的进程领取并执行<br/>至少一次，失败按退避重试，用尽进死信"]
```

选型与演进规则如下：

- **缺省订阅不跨进程**：只在 `emit` 所在进程跑一次，进程数从 1 扩到 N 不会放大副作用次数；事件只有缺省订阅时根本不发跨进程帧。它不用 HRW 选进程（成员变动期会出现 0 次或 2 次），也不走 Resident 路由（不引入 quorum 依赖）。
- **`every_process` 专用于本机状态同步**：随活进程数放大，用于刷新各进程内存缓存或本地索引；队列满或进程离线期间的事件不补收（见 [SPEC 第 1.1 节](../../../docs/SPEC.md#11-能力边界)）。
- **属性互斥**：旧参数 `once` 编译报错并提示删除；`every_process` 与 `durable` 互斥；`name` 与 `aliases` 只能标在 `durable` 订阅上。
- **平滑增挂 `durable` 订阅**：给既有事件新增 `durable` 订阅者无需改动发布处代码；新增后该事件的发布开始要求 Task 存储、载荷上限收紧至 Task 输入上限，详见 [Event 教程的 durable 订阅](../../../docs/guide/07-events.md#durable-订阅)。不带 `.within` 且无 `durable` 订阅者的事件不访问 `TaskService`。
- **底层直调边界**：facade 只导出 `ctx.emit`。直接依赖 `kxed-event` 调用 `EventService::emit` 或 `AppCtxEventFanout::emit_fanout` 时只投递前两类，跳过 `durable` 订阅者会累加 `kxed_event_durable_skip_total{name}` 并限频写 warn。

### 进程内队列预算与返回值

本机投递采用有界预算与零拷贝共享：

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

跨进程信封与编解码保护规则如下：

- **帧头上限预检**：本机扇出前统一校验 65536 字节跨进程帧上限（有效载荷预算为 `MAX_PAYLOAD - 8 - Event::NAME.len()`），超限返回 `Reject::TooLarge`，序列化报错返回 `Reject::Encode`（`category=codec`）。
- **跨进程信封与坏帧隔离**：帧携带 magic 前缀与 `Event::NAME`（开启 `otel` 时另带 25 字节 trace context 并在 `event.handle` span 内执行），接收端独立拷贝入队不占用读缓冲。帧头损坏或名字不符计 `kxed_event_wire_reject_total` 并每 30 秒限频写 `category=decode` 的 warn（不计入 `kxed_fabric_inbound_drop_total`）。
- **解码失败与 panic 隔离**：载荷解码失败不调 handler，计 `kxed_event_decode_reject_total` 并每 30 秒限频写 warn；handler panic 独立捕获隔离并计 `kxed_event_panic_total`。
- **名字唯一性**：`Event::NAME` 同时作为跨进程声明名与 WebSocket JSON 的 `kind`，重名在启动前拦截（见 [SPEC 第 7.12 节](../../../docs/SPEC.md#712-跨进程名字与改名)）；向客户端连接推送事件请用 `push` 或 `broadcast`。

### 防放大闸门

`#[on(E, every_process)]` 会在 N 个活进程上各跑一次，框架在其动态作用域内拦截会产生全集群持久副作用的调用：

- **拦截提交 Task 与 Cron**：调用 `TaskService::submit`、`AppCtxTasks` 或 `schedule_cron` 同步返回 500 `ForbiddenOrigin`（code `task_origin_forbidden`，`Settled`）。
- **拦截再次 `ctx.emit`**：调用 facade `ctx.emit(..)` 同步返回 `EmitError::Submit(ForbiddenOrigin)`；底层 `emit_fanout` 触发的缺省订阅沿用同一来源标记，同样受拦。
- **不拦截项**：缺省 `#[on(E)]` 与 `#[on(E, durable)]` 不受限制；`every_process` 内调用 `ResidentRef`（计 `kxed_resident_call_from_event_total`）、`push` / `broadcast` 或直接写库仍会执行 N 次，由业务自行保证幂等。

---

## 2. 持久订阅

### 链式方法与投递路径

`ctx.emit(event)` 在首次 poll 时编码并发布（`E: Event` 约束直接标在 `emit` 上，漏写 `#[event]` 报错落在调用处），提供三个可选链式修饰方法：

| 链式方法 | 作用与约束 |
|---|---|
| `.key(impl Into<String>)` | 指定稳定业务键（如订单号），`.await` 时按 Task 幂等键规则校验，非法返回 400 `Submit(InvalidOptions(..))`（code `task_invalid_idempotency_key`）；对持久记录去重，不带 `.within` 时缺省与 `every_process` 订阅每次仍会执行 |
| `.maybe_key(Option<impl Into<String>>)` | 可选幂等键（如请求头 `IdempotencyKeyHeader`，已自动带调用方作用域前缀）：`Some` 等同 `.key`，`None` 等同不设键 |
| `.within(&txn)` | 将本次发布并入调用方的 SeaORM `DatabaseTransaction`，全部订阅者在事务提交后才执行，回滚则全部不执行；固定要求 SQL Task 存储（非事务连接编译报错） |

直接发布与带 `.within(&txn)` 事务内发布的两条路径对比如下：

```mermaid
flowchart LR
    subgraph direct["直接 ctx.emit(event).await"]
        e1["并发接纳各 durable 订阅者的持久 Task"] --> e2["接纳成功后再扇出本机与 every_process 队列"]
    end
    subgraph tx["事务内 ctx.emit(event).within(&txn).await"]
        t1["同一数据库事务写入各 durable 记录 + after commit 记录"] --> t2["业务事务提交"]
        t2 --> t3["worker 各自领取 durable 记录执行"]
        t2 --> t4["worker 领取 after commit 记录后派发缺省与 every_process"]
    end
```

持久记录派生与两条路径的执行顺序如下：

- **独立持久记录**：每次发布为每个 `durable` 订阅者接纳一条声明名为 `kxed.event.durable` 的持久 `NormalTask`，由领取记录的 worker 进程执行，不进本机内存队列也不走 `KIND_EVENT`。
- **幂等键派生**：每条投递记录的幂等键为 `blake3(event_id + 订阅者名)`（上下文 `kxed.event.durable.delivery.v1`）。未设 `.key` 时每次随机生成 `event_id`；设了 `.key` 时由 `E::NAME` 与调用方 key 派生固定 `event_id`（上下文 `kxed.event.durable.caller-key.v1`），保留期内同 key 重发按 [TASK 第 4 节](../../task/docs/TASK.md#4-deadlineretry-和幂等) 复用记录，同 key 换内容返回 `Submit(IdempotencyConflict)`。
- **直接发布的先后顺序**：不带 `.within` 时，先并发接纳全部 `durable` 记录（在途上限 8 条，SQLite 4 订阅者延迟见 [BENCH 第 3.9 节](../../../benchmark/docs/BENCH.md#39-性能面) S26），全部成功后再扇出缺省与 `every_process` 队列。一旦 `durable` 接纳失败，其余订阅者不执行；一旦 `durable` 全部接纳成功，即便其余内存队列全满也返回 `Ok(())`（仅计 `kxed_event_drop_total{name}` 或写 debug 日志），防止调用方重发导致无 key 的 `durable` 订阅重复执行。
- **`.within(&txn)` 提交后派发**：事务内除写入各 `durable` 记录外，额外写一条订阅者名为保留值 `after commit` 的记录（持久名不含空格不会撞名，`.key` 同样去重）。事务提交后，领取 `after commit` 的 worker 再按常规规则派发缺省与 `every_process` 订阅（此时已能读到已提交的业务行）；若无任何一方接纳则按 `event_committed_not_executed`（`NotExecuted`）退避重试，使缺省与 `every_process` 在该路径上也获得至少一次投递。滚动升级混跑时旧进程不认识 `after commit` 会触发 `HandlerMissing` 消耗重试，全落旧进程进死信后可在升级完毕后调用 `TaskService::requeue_dead` 重放。

### 异常分类与死信错误码

持久订阅在接纳与执行阶段的各类异常行为如下：

| 阶段与条件 | 框架行为与返回结果 |
|---|---|
| handler 返回 `Err`，`class()` 为 `NotExecuted` 或 `Indeterminate` | 从 500ms 起指数退避重试，最多 10 次，耗尽后进入死信（固定使用 `RetryPolicy::at_least_once()`） |
| handler 返回 `Err`，`class()` 为 `Settled` | 不重试，直接进入死信 |
| handler panic | 按同一指数退避策略重试 |
| 本 binary 未注册该订阅者（`HandlerMissing`）或订阅者改听其他事件（`EventMismatch`） | 归为 `Indeterminate` 退避重试，耗尽进死信；补上 `aliases` 后调 `TaskService::requeue_dead` 重放 |
| 载荷解码失败（`Rejected`） | 归为 `Settled`，直接进入死信 |
| 有 `durable` 订阅者但独立组装的 `TaskPlugin` 未配存储 | 返回 `EmitError::DurableStorageRequired`（`kxed::App` 自动打开存储不会触发） |
| `.within(..)` 遇到 Redis、显式内存模式或未打开存储的 `TaskPlugin` | 返回 `EmitError::TransactionUnsupported`；自建或 `App::task_store` 注入的 SQL 存储均可参事务 |
| 单条记录（含 `after commit`）超出 `min(MAX_TASK_INPUT_BYTES, tasks.ready.bytes)` | 提交前拦截，返回 413 `EmitError::Encode(Reject::TooLarge)`，全部订阅者均不接纳 |
| 编码失败或底层 Task 接纳拒绝 | 分别返回 `EmitError::Encode(Reject)`、`Submit(TaskSubmitError)` |
| 存储提交确认丢失 | 返回 504 `EmitError::Submit(Storage(CommitUnknown(task_id)))`（`Indeterminate`）；带同一 `.key(k)` 重发幂等 |
| 并发接纳部分订阅者成功、后续失败 | 返回 504 `EmitError::PartiallyAdmitted { admitted, error }`（`Indeterminate`）；带同一 `.key(k)` 重发只补投未接纳项 |

死信与失败记录中的机器错误码如下：

| code | 失败分类 | 含义 |
|---|---|---|
| `event_durable_handler_not_registered` | `Indeterminate` | 当前 binary 没有声明该订阅者，退避重试等待新版本进程接手 |
| `event_durable_event_mismatch` | `Indeterminate` | 订阅者改听了另一个事件类型，处理同上 |
| `event_durable_failed` | `Indeterminate` | 订阅者返回可能已执行的失败，按退避策略重试 |
| `event_durable_rejected` | `Settled` | 订阅者无法解码该事件载荷，直接进入死信 |
| `event_durable_settled` | `Settled` | 订阅者返回确定不可恢复的失败，直接进入死信 |
| `event_committed_not_executed` | `NotExecuted` | `.within` 事务提交后，缺省与 `every_process` 订阅无一方接纳，退避重试 |

订阅者编写、死信截断与名字找回约定如下：

- **下游去重键 `ctx.delivery_key()`**：首参写 `ctx: &TaskCtx` 时可取由 `event_id` 与订阅者名派生的稳定 `IdempotencyKey`（改订阅者名会换键），供写库幂等或作为外部请求幂等号（如邮件 Message-ID）。
- **错误状态码习惯**：投递记录走幂等重试档（见 [SPEC 第 12.1 节](../../../docs/SPEC.md#121-跨能力调用一览)），未标记分类的 `AppErr` 5xx（`AppErr::internal`、`From<io::Error>`、`From<String>`）归为 `Indeterminate` 会自动重试；确定不可恢复的业务校验失败应返回 4xx、`Settled` 变体或 `AppErr::invariant` 直接进死信。普通 Task 需要同款策略时声明 `#[task(dead_letter, retry = "at_least_once")]`。
- **死信截断与启动期普查**：投递错误的事件名、订阅者名与 `Display` 文本各按字符边界截断至 1024 字节，总长上限 4 KiB，形如 `durable subscriber <订阅者> of <Event> failed: <原因>`。运行期 `HandlerMissing` 与 `EventMismatch` 共用每 10 秒一条的 warn；服务进程启动 `RuntimeView` 时扫描至多 16 页死信与 512 条未结束记录，对找不回的条目按 `(订阅者, Event)` 分组写 warn（超限附 `truncated = true`）并写入 `kxed_event_durable_handler_missing_records`（改名规则见 [SPEC 第 7.12 节](../../../docs/SPEC.md#712-跨进程名字与改名)）。

### 事务内发布约定

使用 `.within(&txn)` 将事件写入业务事务时，需遵守三条规则：

- **批量写入与错误回滚**：`.within(&txn)` 将全部 `durable` 记录与 `after commit` 一次写入当前事务（语句数见 [Task 存储的事务内接纳](../../task/docs/STORAGE.md#事务内接纳)），失败不会返回 `PartiallyAdmitted`；`EmitError` 可经 `?` 转为 `AppErr`（恢复语义同 [TASK 第 7 节](../../task/docs/TASK.md#7-n1n1fabric-adapter-和-durability)），出错后必须丢弃并回滚该事务，确保 `NotExecuted` 语义成立。
- **使用 `begin_write` 开启事务**：写事务须用 `db.begin_write().await?`（`kxed::task::storage::BeginWrite`）以 IMMEDIATE 模式开启，避免 SQLite 读事务中途升级写锁触发 503 `task_storage_unavailable`。
- **无 `durable` 订阅者时的存储配置**：应用若没有任何 Task 声明与 `durable` 订阅者、仅靠缺省订阅调 `.within(&txn)`，需显式将 `tasks.storage.url` 指向同一业务 SQL 库以打开 Task 存储。
