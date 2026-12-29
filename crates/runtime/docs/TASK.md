# Task 后台任务与定时调度

[运行时](../README.md) · [任务队列示例](../../../examples/task-queues/README.md)

把耗时操作交给后台执行时，用 `ctx.submit(task).await?` 取得句柄。[任务教程](../../../docs/guide/10-tasks.md)提供可运行示例。仅需通知订阅方时先看 [Task 与 Event 的区别](../../../docs/reference/SPEC.md#7-taskresult-dispatch-和-event)。

| 要做什么 | 参考 |
| --- | --- |
| 查询状态、取结果或取消 | [句柄和状态](#2-taskidhandle状态和结果) |
| 设置超时，避免重复执行副作用 | [重试与幂等](#4-deadlineretry-和幂等) |
| 同一业务对象只排一条，或同时只执行一条 | [互斥与唯一](#互斥与唯一) |
| 定时运行、修改或取消计划 | [Cron](#5-trigger-和-cron-occurrence) |
| 暂停一个计划，核对成功执行记录 | [暂停和恢复](#暂停和恢复计划) · [Cron 心跳](#按执行结果报告心跳) |
| 滚动升级时停止领取新任务 | [管理端口预排空](#96-双-admission-gatedrain-和恢复) |
| 共享队列、重放死信 | [持久化](TASK-STORAGE.md) · [队列与死信](#8-死信优先级与队列分组) |

## 1. 封闭类型和声明

`TaskMode` 有三种模式。`Normal` 执行一次处理函数，`Map` 拆成子任务后生成 `MapReport`，`MapReduce` 逐步归并子任务结果。详见[模式与后继](#3-normalmap-和-mapreduce)。

一次性触发用 `InstanceTrigger::Now`、`At(SystemTime)` 或 `After(Duration)`。周期计划单独用 `CronSchedule`。

### Task 声明的写法

将 `#[task]` 标在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 上。为 `T` 派生 `Serialize` 和 `Deserialize`。

宏从方法签名 `Result<O, E>` 和关联类型 `type Child` 推导模式、输出、错误和子任务。在宏属性里指定 `mode`、`output`、`error` 或 `child` 会编译失败。

| 类型 | 异步方法 |
| --- | --- |
| Normal | `NormalTask::run(self, &TaskCtx)` |
| Map | `MapTask::map(self, &MapCtx<Self::Child>)` |
| MapReduce | `MapReduceTask::map(&mut self, &MapCtx<Self::Child>)` 和 `MapReduceTask::reduce(self, &ReduceCtx<..>)` |

MapReduce 在 `seal` 后把修改过的 `self` 存为检查点，供 `reduce` 重建。

要在失败时执行钩子，在 `impl NormalTask` 中定义 `async fn failed(self, ctx: &TaskCtx, failure: TaskFailure<E>)`。

- 结算为 `Failed`（含死信）时，同一事务接纳一条钩子任务。`ctx.origin()` 为 `TaskOrigin::Failed(原 TaskId)`。用 `ctx.delivery_key()` 去重。
- `Cancelled`、`DeadlineExceeded` 和 `Lost` 不触发钩子。钩子自身不重试。
- 显式内存模式返回 `TaskRegisterError::FailedHookRequiresDurable`。

声明属性中的参数均可省略。

| 属性参数 | 作用与约束 | 缺省值 |
|---|---|---|
| `name = ".."` / `aliases = [".."]` | 跨进程名称（1..=256 可见 ASCII，规则见 SPEC 第 7.12 节）与认领旧记录的别名列表（重名或自指启动失败） | 类型名 / 无 |
| `max_input`、`max_result` | 收紧编码后字节上限（越界返回 `InvalidInputLimit` / `InvalidResultLimit`） | `MAX_TASK_INPUT_BYTES` / `MAX_TASK_RESULT_BYTES` |
| `dead_letter` | 仅限持久存储上的 Normal Task（违例返 `DeadLetterRequiresDurable` / `DeadLetterNotNormal`） | 不进死信 |
| `encrypted` | 持久落库前用 `app.key` 加密输入与检查点（`0xFF` 前缀，计入 `max_input`；缺 `app.key` 启动失败；结果、错误与键模板不加密） | 明文 CBOR |
| `priority = "high" \| "normal" \| "low"` | 默认执行优先级 | `"normal"` |
| `queue = "name"` | 仅限 Normal Task（`QueueNotNormal`）；1..=64 位 `[A-Za-z0-9._-]`，自动建队列（并发取 `tasks.queues.default_concurrency`） | `"default"` |
| `retry = "at_least_once" \| "none"` | 声明级重试策略；`at_least_once` 编译期强制错误类型实现 `CallFailure` | `"none"` |
| `exclusive = "account:{id}"` / `exclusive_policy = "queue" \| "skip"` | 持久互斥键模板（`{{`/`}}` 转义字面括号）与占用冲突处置（`skip` 轮到时以 `Cancelled` 结束，见第 8 节） | 无 / `"queue"` |
| `unique = "order:{id}"` / `unique_until = "started" \| "finished"` | 持久唯一键模板与阻挡阶段（见第 8 节） | 无 / `"finished"` |
| `unique_period = "10m"` / `unique_on_conflict = "keep" \| "replace"` | 唯一锁有效时间窗（1ms..=365d 整毫秒）与冲突策略（`replace` 取消未开始的旧记录并入队新提交） | 挡到阶段结束 / `"keep"` |
| `rate = "60/1m"` / `global_concurrency = 2` | 仅限持久 Normal Task：全集群窗口限速（窗口 1ms..=24h）与全集群并发上限（1..=1024） | 不限速 / 仅本机并发 |
| `slow = "5s"` | 仅限 Normal Task：单次 attempt 超阈值限频写 WARN（`0s` 关闭，覆盖 `tasks.slow_threshold`） | `tasks.slow_threshold` |

- **开关 `encrypted`**：读方按首字节区分密文与明文，增删这个属性或配合 `aliases` 改名后，旧记录仍能读取；轮换密钥时旧 key 须留在 `app.previous_keys` 直至旧记录结束；幂等指纹使用 `app.key` 对明文做 keyed hash。
- **启动普查 `name_census`**：`TaskPlugin` 启动时扫描无声明或别名认领的未结束记录，按 `(键, 名字)` 写 warn 并更新 `kxed_task_unregistered_name_records`（超时仅 warn 不阻断启动）。

### 提交与计划注册

- **一次性提交**：`ctx.submit(task)` 返回 `Submit<'_, T>`，首次 `.await` 时编码接纳并返回 `Result<TaskHandle<T>, TaskSubmitError>`；丢弃 `TaskHandle` 不取消任务，仅 `cancel().await` 或 `.cancellation(token)` 传播取消。
- **批量提交**。用 `ctx.submit_all(tasks).await?` 一次提交同类型的任务，返回与输入同序的 `Vec<TaskHandle<T>>`。见[批量提交](#批量提交)。
- **周期计划注册**：`schedule_cron(schedule, task)` 按内容注册复用，`declare_cron(name, schedule, task)` 按名字对账替换（见第 5 节），每次触发才生成独立 `TaskId`。

`Submit<'_, T>` 链式选项均在准入时冻结（违规返回 `TaskSubmitError::InvalidOptions(TaskOptionsError)`）：

| 链式方法 | 作用与约束 |
|---|---|
| `.at(SystemTime)` / `.after(Duration)` | 延迟触发（缺省 `Now`） |
| `.key(impl Into<String>)` | 按请求去重的幂等键（第 4 节） |
| `.unique(k)` / `.unique_until_started(k)` / `.unique_until_finished(k)` | 唯一键阻挡重复入队，命中时直接返回原记录句柄（第 8 节） |
| `.unique_period(d)` / `.unique_on_conflict(c)` | 覆盖唯一键窗口与冲突策略（无唯一键返回 `UniqueTermsWithoutKey`，越界 400 `task_invalid_unique_period`） |
| `.retry(RetryPolicy)` / `.priority(TaskPriority)` | 覆盖声明的重试策略或优先级（优先级不计入幂等指纹） |
| `.timeout(Duration)` / `.deadline(SystemTime)` | 相对时限或绝对截止时刻（二选一，相对时限与单次 attempt 上限均为 24h） |
| `.affinity(TaskAffinity)` / `.max_result(bytes)` | 放置亲和选路（第 7 节）；收紧本次结果字节上限 |
| `.cancellation(CancellationToken)` | 绑定取消令牌（准入前已取消则同步拒绝；持久模式下由提交进程在存活期同步至存储） |
| `.within(&txn)` | 在调用方 SeaORM 写事务内原子接纳（须用 `db.begin_write()` 开启，第 4 节） |
| `.then(next)` / `.catch(fallback)` | 持久任务链：`Succeeded` 触发下一环，任一环 `Failed`（含死信）触发 `fallback`（内存模式返回 `ChainNeedsStorage`；支持作为 Map/MapReduce 整批完成回调） |

### 批量提交

例如，应用已经声明按订单生成回执的 `SendReceipt` 任务，可用 `ctx.submit_all([SendReceipt { order: 7 }, SendReceipt { order: 8 }]).await?` 同时接纳两条任务。每条独立执行，返回顺序与执行顺序无关。

- 一批最多 1000 条。空批返回空列表，超出上限整批返回 `TaskSubmitError::TooLarge`。拆成多批时每批独立提交。
- 任务立即入队，保留声明里的优先级、唯一键与互斥键等选项。需要给每条指定 `.key(..)`、延迟时间或加入业务事务时，改用单条 `submit`。
- 内置 SQL 和 Redis 后端[整批原子接纳](TASK-STORAGE.md#接纳与幂等)。确认丢失时返回 `TaskSubmitError::Storage(TaskStoreError::CommitUnknown(id))`：`id` 优先取第一条不带唯一键与幂等键的候选任务号，查到该记录即确认整批已落库；若全批任务都带唯一键或幂等键，则回退为第一条的候选任务号，当该条复用存量任务时该号不会落库。按 `id` 查不到记录不等于整批未执行，整批结果仍为未知；此时不得直接重发，应按业务结果或既有任务记录核对。显式内存模式逐条处理，中途失败时已入队的项继续执行。

核对[内存模式及数量上限](../tests/task/integration/submit_all.rs)和[SQL 批量提交与唯一键](../tests/task/storage_sql/submit_all.rs)。

### 互斥与唯一

按目的选键。三种键可以同时用。

| 想要的效果 | 用什么 |
| --- | --- |
| 客户端重发同一请求时只接纳一次 | `.key(..)`，见[重试与幂等](#4-deadlineretry-和幂等) |
| 同一业务对象已有一条在等或在跑时，不再入队 | 唯一键 `unique` |
| 同一业务对象可以排多条，但同一时刻只执行一条 | 互斥键 `exclusive` |

在声明上写键模板，`{sku}` 取任务自己的字段。下面的补货任务，同一商品只排一条待执行的记录。同一货架正在补货时，后到的任务直接跳过。

<!-- 不编译：摘自 ../../kxed/tests/submit_declared_strategy.rs，是测试里的任务声明 -->
```rust,ignore
#[task(
    unique = "restock:{sku}",
    unique_until = "started",
    exclusive = "shelf:{sku}",
    exclusive_policy = "skip"
)]
impl NormalTask for Restock {
    async fn run(self, _: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}
```

单次提交可以换键，阶段与处置仍取声明的值。

<!-- 不编译：摘自 ../../kxed/tests/submit_declared_strategy.rs，接上面的任务声明 -->
```rust,ignore
let rekeyed = app
    .app()
    .submit(Restock { sku: 2 })
    .unique("restock:2:retry")
    .exclusive("shelf:2:retry")
    .await;
```

- 唯一键默认挡到任务进入终态。`unique_until = "started"` 只挡到开始执行，执行期间新的提交可以入队。命中时返回已有记录的句柄，这次提交的输入被丢弃。
- `unique_on_conflict = "replace"` 改为取消尚未开始的旧记录，接纳新输入。旧记录已经开始时仍保留旧记录。
- `unique_period = "10m"` 限制挡住新提交的时长，从接纳时起算。
- 互斥冲突默认排队。`skip` 在轮到执行时发现键被占用，就以 `Cancelled` 结束，等待结果的调用方收到 409 `task_cancelled`。
- `.exclusive_or_queue(k)` 与 `.exclusive_or_skip(k)` 同时指定键和处置，不看声明。
- 两种键都要求持久 Task 存储。内存模式下声明了它们的任务让启动失败，提交时指定则返回 `InvalidOptions`。

取消任务后，框架在下一个 `.await` 处停止执行处理函数。长时间不 `.await` 的计算要在循环里检查 `ctx.is_cancelled()`，发现取消就返回。停机信号是另一回事，用 `ctx.is_draining()` 判断。

### 输入与结果上限

单机和多实例都按编码后的字节数校验。`kxed::limits` 中的上限已经扣除帧头、请求上下文和租约等开销。大文件先写入对象存储或数据库，Task 只传引用。

| 声明常量 | 上限 | 下限与用途 |
|---|---|---|
| `MAX_ENCODED_INPUT_BYTES` | `MAX_TASK_INPUT_BYTES`（62,837 bytes） | 1 byte |
| `MAX_ENCODED_RESULT_BYTES` | `MAX_TASK_RESULT_BYTES`（64,504 bytes） | `MIN_ENCODED_RESULT_BYTES`（64 bytes，保证框架错误总能写入终态） |

入站远端执行按接收端声明核对上限，不符返回 `RemoteRejection::SchemaMismatch`；kind `0` 专属于带租约帧，无租约使用 kind `0` 按 `Serialization` 拒收。

### TaskPlugin 与执行上下文

- **读取执行节点状态**：`TaskCtx`、`MapCtx` 与 `ReduceCtx` 读取实际执行进程的 `AppCtx`；连接池与请求身份不跨进程传输。
- **审计**。提交时捕获 `current_actor()`，任务在 `within_actor` 内运行，`TaskCtx::actor()` 读取操作者。无作用域时取 `system`，Cron 取 `cron`，子任务和 reducer 继承 root。
- **授权**。操作者只用于审计列。需要权限检查时使用 `task` 位置的 procedure，见 [SPEC 执行位置](../../../docs/reference/SPEC.md#执行位置)。

### TaskSettings 与 scheduler 存活

`TaskSettings` 要求所有时长非零且 `control_timeout <= storage_lease_duration / 3`（违规返回 `TaskSettingsError`）。`TaskPlugin` 通过受管 supervisor 监控后台调度器与全图激活屏障：

| 运行状态或异常 | 处置行为 |
|---|---|
| 全图 `Active` 之前调用 `submit` / `schedule_cron` 或收到远端执行 | 分别返回 `Closed` 与 `RemoteRejection::Closed`（不分配 `TaskId`） |
| 启动首次受控 `poll` 发现 scheduler 已停止 | 应用启动直接失败 |
| 运行期非停机退出，或持久 dispatcher 遇非暂时存储错误 / panic | 关闭准入并拉低 readiness；持久模式在 `control_timeout` 内并发释放已领租约供其他节点接管，内存模式将未完项置为 `Lost` |
| Cron 扫描遇单行损坏 vs 无法定位单行的错误 | 单行按 `(id, incarnation)` 排除一租期；无法定位则暂停本机 Cron 一租期（见 `TASK-STORAGE.md`） |
| 进入停机 `drain_for` | 停止接收外部任务和 Cron，允许已接纳的任务及子图继续运行。停机流程每次最多等待 3 秒，时间用尽时返回 `TaskControlError::Timeout` |
| 随后执行 `shutdown_for` | 取消剩余执行并释放持久租约。仅排空超时且清理成功时记录警告，清理出错才报告本阶段失败 |

## 2. TaskId、handle、状态和结果

`TaskId` 是 16 字节的不透明标识，携带 coordinator generation 与单调 attempt。JSON 和路径使用 32 位小写 hex，CBOR 和 postcard 使用二进制。

用 `ctx.lookup_task::<T>(id).await?` 或 `lookup_cron::<T>(id).await?` 回查。格式非法返回 400 `task_invalid_id`，未安装插件返回 503 `task_owner_unavailable`，类型不符返回 404。

`TaskStatus` 有 12 种状态，其中 6 种通过单次 CAS 进入终态。`outcome()` 映射到 5 种 `TaskOutcome`。

| 状态组 | 值 |
| --- | --- |
| 非终态 | `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing` |
| 对应同名结果的终态 | `Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost` |
| 死信终态 | `Dead`（状态码 11），结果为 `Failed` |

- **两阶段过期保留**：持久终态过 `tasks.results.ttl` 后先进入等长宽限期（查询回 410 `task_result_expired`，取消回 `NotFound`），宽限期结束物理回收后才回 404 `task_not_found`。
- **取消幂等与优先检查**：`cancel()` 对已取消回 `Cancelled`、其他终态回 `TooLate { status }`（持久模式同事务关闭未完 child）；worker 每次 `poll` 前优先检查取消与 deadline。

`TaskHandle::output().await` 返回 `T::Output` 或 `TaskOutputError<T::Error>`：

| `TaskOutputError` | 含义 | 转成的 `AppErr` |
|---|---|---|
| `Business(e)` | handler、mapper、reducer 返回业务错误（含重试耗尽末次） | `e.into()`，状态码由业务错误决定 |
| `Cancelled` | 任务被取消 | 409 `task_cancelled`（`Settled`） |
| `DeadlineExceeded` | 执行总期限到期 | 504 `task_deadline_exceeded`（`Indeterminate`） |
| `Lost` | 执行者丢失且超出接管上限 | 502 `task_lost`（`Indeterminate`） |
| `Failed(TaskFailure)` / `Read(ResultReadError)` | panic、编解码、超限、结果未知或读取过期/存储错误 | 按对应内部错误分类映射 |

### admission 期限

同一次准入的各阶段共用一个绝对期限。

| 容量满载位置 | 准入结局 |
|---|---|
| ready 或 scheduled 队列满 | 等待至 `tasks.admission_timeout`，仍满返回 `AdmissionTimeout` |
| 结果保留区满（仅随 TTL 释放） | 立即返回 `ResultsFull` 并计 `kxed_task_reject_total{reason="results_full"}`（Cron 按容量推迟） |
| 远端执行额度不足 / child 的父图 deadline 先到 | 立即返回 `Busy` / 返回 `DeadlineExceeded` |

### 一条 Task 从提交到结束

```mermaid
flowchart TD
    submit["ctx.submit(task).await"] --> admit["接纳：编码一次，预留配额，写入共享存储"]
    admit -->|"数据库确认后返回"| handle["TaskHandle：id、status、output"]
    admit --> trig{"触发方式"}
    trig -->|"Now"| q["Queued"]
    trig -->|"At、After、Cron"| sch["Scheduled"]
    sch -->|"到期"| q
    q --> claim["任一有执行资格的进程领取，取得租约"]
    claim --> run["Running：handler 在领取它的进程上执行"]
    run -->|"成功"| ok["Succeeded"]
    run -->|"失败"| cls{"按失败分类与重试策略判断"}
    cls -->|"还能重试"| back["按 backoff 等待"]
    back --> q
    cls -->|"不能重试，没声明 dead_letter"| failed["Failed"]
    cls -->|"不能重试，声明了 dead_letter"| dead["Dead：死信，可列出与重放"]
    run -.->|"进程崩溃，租约到期"| take["其他进程接管，至多 2 次，超出为 Lost"]
    take -.-> q
    dead -.->|"requeue_dead 或 task dead retry"| q
```

### Task 状态机

```mermaid
stateDiagram-v2
    state "terminal" as NormalDone
    state "terminal MapReport" as MapDone
    state "terminal output" as ReduceDone
    [*] --> Queued
    Queued --> Running: Normal
    Running --> NormalDone
    Queued --> Mapping: Map 与 MapReduce
    Mapping --> WaitingChildren
    WaitingChildren --> MapDone: Map
    WaitingChildren --> Reducing: MapReduce
    Reducing --> ReduceDone
```

## 3. Normal、Map 和 MapReduce

1. mapper 调用 `emit_child` 或 `emit_children`。运行时先整批检查重复键（`DuplicateKey`）与容量（`Capacity`），再按 64 条或 1MiB 分块，每块原子落盘。崩溃重放时复用已有记录。
2. 等待容量时临时交还执行槽，`concurrency = 1` 也能继续执行。
3. 产出全部子任务后调用 `seal()`，任务才进入 `WaitingChildren`。

- **Map** 返回定长 `MapReport`。全部成功时为 `Succeeded(report)`，有失败时为 `Failed(Children { report })`。
- **进度**。用 `TaskHandle::progress().await` 读取 `BatchProgress`。SQL 用索引聚合，Redis 以 O(1) 累加。见 [Task 存储协议](TASK-STORAGE.md#graphstore-协议)。
- **MapReduce 流式归约**：全部 child 终态后按 ordinal 逐条流式解码 `MapChildOutcome<T>` 运行 `reduce`；接管重跑时从 `map` 检查点与完整子结果序列重新归约，副作用须保持幂等。

### 后继与失败钩子的持久化

`.then`、`.catch` 与 `failed` 钩子经 `TaskStore::finish_with` 在赢得终态结算的同一 SQL 事务或同一 Redis `finish` 脚本内原子写入（见 [Task 存储协议](TASK-STORAGE.md#终态取消与保留)），保证恰好接纳一次且不因崩溃丢失。

## 4. Deadline、retry 和幂等

root 准入时冻结单一绝对 execution deadline（跨排队、map、child、重试与 reduce 共享，到期原子关闭整图置 `DeadlineExceeded`）。单次 attempt 失败先归入 `FailureClass`（SPEC 第 12.1 节），再按 `RetryPolicy` 裁决：

| attempt 失败情形 | `FailureClass` | 不再重试时的终态 |
|---|---|---|
| 亲和目标在 handler 前拒绝、停机未送达、领取后输入解码失败、或中间件未调 `next.run()` | `NotExecuted` | `NotExecuted { attempt }`（输入仍解不开为 `Codec`） |
| 传输超时、应答解不开、远端 `Aborted`/`Interrupted`、本机 attempt 超时、panic，或中间件在 handler 后报错 | `Indeterminate` | `Indeterminate { attempt }` / `AttemptTimeout { attempt }` / `Panic` |
| handler 返回 `Err(E)` | 取 `E` 的 `CallFailure::class()`（未实现时为 `Indeterminate`） | 首败不重试为 `Business(E)`；重试耗尽为 `RetryExhausted { attempts, last }` |
| 结果编码失败或超出 `max_result` | `Settled`（永不重试） | `Codec` / `ResultTooLarge` |

`RetryPolicy` 构造器与档位规则（次数限 1..=16，退避上限 1h 并带最多 25% 确定性延后抖动；已产生副作用后返回的 503 须写 `.after_side_effect()?`）：

| 构造器与修饰方法 | 行为与重试档位 |
|---|---|
| `RetryPolicy::none()` | 单次执行不重试（默认） |
| `fixed(max, backoff)` / `exponential(max, initial)` / `steps(max, &[..])` | 固定、指数翻倍或查表退避；默认普通档（仅重试 `NotExecuted`） |
| `.idempotent()` / `.with_attempt_timeout(d)` | 切换为幂等档（额外重试 `Indeterminate`）；设置单次 attempt 时限（`<= 24h`） |
| `RetryPolicy::at_least_once()` | 等价于 `exponential(10, 500ms).idempotent()`（同 durable 事件订阅） |

进程崩溃或失租留下的「已开始 attempt」按故障接管独立计数，不占业务重试次数：

| 接管场景 | 处置行为 |
|---|---|
| Normal 已开始 attempt，或 Map/MapReduce 的 mapper/reducer 运行期失联 | 在 `max_attempts` 之外至多接管 2 次；超出结算为 `Lost`（计 `kxed_task_terminal_total{state="lost"}`） |
| 等待 child 期间失联，或已开始检查点未确认且成功写回未开始 | 不计接管次数 |

`App::task_middleware(m)` 包裹 Normal Task 每次 attempt。调用 `ctx.snooze_for(delay)?` 后返回 `Ok`，记录回到 `Scheduled`，沿用当前 attempt 和检查点，不扣重试次数。delay 最长 30d，超限返回 400 `task_invalid_snooze`。

在租约内用 `ctx.checkpoint(&state)` 保存进度，`last_checkpoint::<S>()?` 读回。转发执行时，`KIND_TASK_PROGRESS` 将检查点发回租约持有方落盘。

| 检查点失败原因 | 返回值 |
| --- | --- |
| 超过 `max_input` | 413 `task_too_large` |
| 失租 | 503 `task_lease_lost` |
| 与持有方断连 | 503 `task_owner_unavailable` |
| Map 或 reducer 调用 | 500 `task_internal` |

- **停机时交还任务**。优雅停机或管理端口 `POST /drain/tasks` 触发 `ctx.is_draining()` 和 `ctx.drain_token()`。`TaskHandle::cancel()` 直接结算为 `Cancelled`。
  1. handler 返回 `Err(ctx.yield_for_handoff(&state).await)`，保存检查点并报告 503 `task_handoff_draining`。
  2. 调度器立即释放租约，任务回到 `Queued`。下一实例用 `last_checkpoint` 恢复进度。
  3. 交还只增加 `handoffs` 与 `kxed_task_handoff_total`。连续达到 `MAX_HANDOFFS`（8 次）后按 `RetryPolicy` 处理。失租返回 503 `task_lease_lost`，Map 或 reducer 返回 500 `task_internal`。

<!-- 不编译：省略业务函数 step_batch 的协作交还示例 -->
```rust,ignore
#[task(retry = "at_least_once")]
impl NormalTask for BackfillJob {
    async fn run(self, ctx: &TaskCtx) -> Result<u64, AppErr> {
        let mut cursor = ctx.last_checkpoint::<u64>()?.unwrap_or(0);
        let drain = ctx.drain_token();
        while cursor < self.total {
            if ctx.is_draining() {
                return Err(ctx.yield_for_handoff(&cursor).await);
            }
            tokio::select! {
                _ = drain.cancelled() => return Err(ctx.yield_for_handoff(&cursor).await),
                next = step_batch(self.id, cursor) => {
                    cursor = next?;
                    ctx.checkpoint(&cursor).await?;
                }
            }
        }
        Ok(cursor)
    }
}
```

`IdempotencyKeyHeader` 对登录请求使用 `<guard>:<len>:<subject>:<key>`，身份带租户时为 `<guard>:t:<len>:<tenant>:<len>:<subject>:<key>`，匿名请求用 `-:<key>`。格式非法返回 400 `task_invalid_idempotency_key`，认证不可用返回 503 `authentication_unavailable`。

使用 `.key(..)` 后，保留期内同键、同声明、同摘要复用句柄，同时带唯一键时也先核对幂等键，命中或冲突均零写入且不取消已有任务。摘要包含整条任务链（每环的业务内容、顺序及 `.then`/`.catch` 分支），忽略追踪 ID、请求号和加密随机密文等无关字段；任一环变动均返回 `IdempotencyConflict`，原链保持不变且只执行一次。

新旧进程混跑时，不带后继链的旧记录仍按原摘要规则比对并正常复用；带后继链的记录在新旧版本间摘要口径不同，跨版本以同键重提会返回 `IdempotencyConflict`，已接纳的原链只执行一次，不会重复执行或被替换。升级后给同一幂等键新增后继同样触发 `IdempotencyConflict`。

SQL 事务内提交 `.within(&txn)` 时，写入前[核对数据库](TASK-STORAGE.md#事务内接纳)的[身份](../../../docs/reference/GLOSSARY.md#db-identity)。SQLite 用 `db.begin_write()` 开启 IMMEDIATE 事务，避免升级锁时返回 503 `task_storage_unavailable`。

| `.within(&txn)` 条件 | 结局与状态码 |
|---|---|
| 同数据库与 schema（含 `App::task_store` 注入的 `SqlTaskStore`） | 随业务事务原子提交或回滚 |
| 异库、异 schema 或缺表无权限 | 500 `task_transaction_database_mismatch`（`TransactionWrongDatabase`，`Settled`） |
| Redis 存储或显式内存模式 / 同时传了 `.cancellation(..)` | 500 `task_transaction_unsupported` / `InvalidOptions(TransactionLinkedCancellation)` |
| 连接断开、锁超时或死锁 | 503 `Unavailable`（`NotExecuted`，回滚后可整体重试） |

## 5. Trigger 和 Cron occurrence

过去或当前时刻的 `At` 等价于 `Now`；`After(Duration::ZERO)` 与超 horizon 的延迟在编码前同步拒绝。

### Cron 表达式、时区与 day-of-week

`CronSchedule::parse` 支持 5、6、7 段表达式与 `CRON_TZ=<IANA 名>` 前缀（未知时区或 `TZ=` 拒绝；夏令时跳过时刻不触发，回拨重复时刻仅触发一次）：

- **5 段（crontab）**：补秒 `0` 与年 `*`，星期 `0` 与 `7` 均为周日；若月日与星期均非 `*`/`?` 则以 `CronSyntax` 拒绝（避免底层 AND 与 crontab OR 语义歧义）。
- **6 / 7 段**：星期仅接受英文缩写 `SUN`-`SAT`、`*`、`?` 与 `*/n`，写数字直接拒绝。

### 计划句柄与命名计划

- **单项注册**。`App::cron(schedule, task)` 默认以任务声明名命名，`App::cron_named(name, schedule, task)` 显式指定计划名。同一个任务类型可以安排不同计划，同名会在预检和启动时报错。
- **声明**。`declare_cron` 和 `App::cron` 的计划名限 1..=256 字节，越界返回 `CronScheduleError::InvalidName`。
- **持久模式**。ID 由 `(声明名, 计划名)` 派生。修改内容时调用 `replace_cron` 原子换代。旧句柄取消时返回 `Superseded`。低代次不能覆盖高代次。
- **内存模式**。按 `(声明时刻, id)` 保留最新计划，并广播墓碑。

### 批量声明计划

`App::crons` 把一组计划交给 [`CronRegistrar`](../src/task/cron/dsl.rs)。例如已声明 `SyncBilling` 任务，可同时指定触发周期、展示名和心跳。

<!-- 不编译：需要应用自行定义 SyncBilling 任务 -->
```rust,ignore
let app = App::new().crons(|cron| {
    cron.every_minutes(5, SyncBilling)
        .named("billing")
        .label("账单同步")
        .description("同步已确认的账单")
        .heartbeat("billing-sync");
});
```

`schedule(expression, task)` 接受表达式或 `CronSchedule`。`every_seconds(n, task)` 和 `every_minutes(n, task)` 的 `n` 为 1 到 59。整点内指定分钟用 `hourly_at`，每日定时用 `daily_at`，每周定时用 `weekly_on("MON", 9, 0, task)`。

每条声明可以链式设置 `timezone`、`misfire` 和 `overlap`。`CronEntryBuilder` 在语句结束、值被释放时登记计划，沿用与单项声明相同的校验和对账规则。

### App::cron 的对账与代次

持久调度进程启动后调用 `retire_undeclared_app_crons` 自动取消不再声明且代次不高于当前构建的遗留计划（重试 3 次失败计 `kxed_task_cron_reconcile_failure_total` 并转后台每租期重试）：

- **代次优先级**：`tasks.cron.generation`（非零覆盖值，回退上一版本计划时临时设为当前 `date +%s`，再次发版前移除） > `SOURCE_DATE_EPOCH`（提交时间） > `#[kxed::main]` 编译时刻 unix 秒。

### 列出计划

`cron_schedules::<T>(after, limit)` 按 ID 升序分页返回活跃 `CronScheduleInfo`。`limit` 取 1..=256，越界返回 `CronReadError::InvalidLimit`。暂停的计划仍在列表中。按声明查询看 `paused`，跨声明查询看 `rows[].info.paused`。

### 暂停和恢复计划

例如结算系统维护时，只暂停夜间对账，保持同一队列的其他工作运行。

1. 从计划列表取 `CronScheduleId`，调用 `tasks.pause_cron(id).await?`。调度器停止自动触发该计划，已提交的实例继续执行。
2. 重新查询计划，确认 `paused` 为 `true`。内存模式只影响本进程。持久模式按计划 ID 写入[共享控制行](TASK-STORAGE.md#队列控制与互斥键)，本机立即同步，其他进程轮询更新。暂停没有自动到期时间。
3. 调用 `tasks.resume_cron(id).await?` 清除暂停并唤醒本机调度器。持久计划恢复后按[错过触发与防重叠策略](#持久-cron-的扫描错过触发与防重叠)处理积压。

ID 无效返回 `CronLookupError::InvalidId`，不存在或已取消返回 `NotFound`。存储超时返回 `Storage(TaskStoreError::Unavailable)`，重新读取状态再决定是否重试。

`trigger_cron(id)` 单独提交一次 `Now` 任务，即使计划暂停也可以手动执行。它不沿用计划模板的幂等键，重复调用可能产生多份任务。

### 按执行结果报告心跳

在 [`App::crons` 的计划条目](#批量声明计划)上调用 `.heartbeat("billing-sync")`。每次定时实例成功结算时，框架向 `kxed::cron::heartbeat` 写一条 INFO 日志，包含 `service`、`heartbeat`、`task`、`task_id` 和 `status="info"`。

如果本次只做了降级处理，调用 `ctx.suppress_heartbeat()`，任务仍能成功返回。`ctx.is_heartbeat_suppressed()` 可检查本次执行的选择。失败、取消和手动提交的 `Now` 任务都不产生这条心跳。配置断档告警时要计入调度周期和任务耗时，计划暂停时也会停止上报。

### 不比对声明类型的运维方法

| `TaskService` 运维接口 | 用途 |
| --- | --- |
| `inspect_any(id)`、`cancel_any(id)` | 查看或取消任意声明的任务 |
| `cron_schedules_by_name(name, after, limit)` | 按名称列出计划，名称未知返回 404 `task_not_found` |
| `cron_schedule_page(task, after, limit)` | 跨声明分页查计划 |
| `pause_cron(id)`、`resume_cron(id)` | 暂停或恢复指定计划的自动触发 |
| `trigger_cron(id)` | 立即提交 `Now` 任务，内存模式返回 `ProcessLocal` |
| `dead_census()` | 统计死信 |

### 持久 Cron 的扫描、错过触发与防重叠

持久 Cron 按数据库时钟原子提交「Task + occurrence + 游标推进」：

- **错过触发（`with_misfire`）**：`Latest`（默认，合并跳过中间积压并计 `skipped`）、`CatchUp`（每轮最多补 32 个）、`Skip`（落后超 `tasks.cron.misfire_grace` 默认 1m 则跳过）。
- **防重叠（`with_overlap`）**：检查本代上次触发是否结束，未结束时 `Skip` 跳过或 `Queue` 暂停推进（内存模式传非默认策略回 `CronPolicyNeedsStorage`）。

### 持久计划 id 与 day-of-week 换算

5 段与等价展开的 7 段表达式共享同一 `CronScheduleId`（触发集合不同回 `IdempotencyConflict`）；低代次记录在升级后首次同 ID 调用时原子换代平滑认领。

### 两套 Cron 协调协议

| 对比维度 | 持久模式（共享 `TaskStore`，生产推荐） | 显式内存模式（Fabric HRW，开发测试用） |
|---|---|---|
| 触发与去重 | 任意 scheduling 节点竞争存储事务，跨节点严格单次 | HRW 唯一 owner 触发；接管至多重复末尾一个 occurrence |
| 停机与分区 | 游标持久化，恢复按 misfire 补跑；不受放置 quorum 影响 | 停机不补跑；放置未达 quorum 时暂停触发并计 `kxed_task_cron_placement_unavailable_total` |
| 取消传播 | 写共享存储立即可见 | 扇出 `KIND_TASK_CRON_CANCEL` + LRU 墓碑 + `resume_fence` 冻结自检（存在失联暂留或墓碑逐出边界） |

### 显式内存模式的 Cron HRW

- 成员变化时，旧 owner 经 `KIND_TASK_CRON_SEEN_HANDOFF` 移交容量为 8 的已触发窗口。计数见 `kxed_task_cron_seen_transfer_total`，实现见[第 9.5 节](#95-triggercron-occurrence-和-routing)。
- 本机容量满时推迟游标并计 `deferred`。
- 心跳延迟超出 `tasks.cron.resume_fence`（默认 3s）时，先向对端确认取消状态，再恢复触发。

## 6. 有界 ownership 和 Bytes

所有队列、子图、Cron 与结果保留区均受编译期与配置硬上限约束；输入与子任务结果在准入或完成时各做唯一一次无尾随字节 CBOR 编码生成 `Bytes`，后续排队、转发与重试均在锁外 `O(1)` 克隆共享，配额许可随记录持有至终态回收。

## 7. N=1、N>1、Fabric adapter 和 durability

- **优先级领取与亲和选路**：持久队列按 `High > Normal > Low` 及到期时间领取（满批自动发提示接力唤醒同伴）；`.affinity(TaskAffinity::new(R::NAME, key)?)`（上限各 256 字节）复用 Resident HRW 将任务优先路由至实体所在节点（degraded 时退回普通选路）。
- **远端执行**。`KIND_TASK_EXECUTE` 转发持久任务时携带完整租约。接收端持续[核对同一存储的租约](TASK-STORAGE.md#租约与执行权)，失租立即中止并返回 `Aborted`。
- **交还**。亲和目标不可达或停机时，将同一 attempt 写回未开始状态，计 `kxed_task_handoff_total`。最多交还 8 次，耗尽后交给 `RetryPolicy`。

| 亲和或远端异常条件 | 分类 | 持久任务处置 | 关键指标 |
|---|---|---|---|
| 目标在 handler 前因容量或声明拒绝 | `NotExecuted` | 直接交 `RetryPolicy` | `kxed_task_remote_execute_total{outcome="affinity_unavailable"}` |
| 目标停机（`Closed`）、不可达，或停机打断（`Interrupted`） | `NotExecuted` / `Indeterminate` | 至多指数退避交还 8 次，耗尽按对应分类交 `RetryPolicy` | `kxed_task_handoff_total{outcome="released\|exhausted"}` |
| 传输超时、应答损坏、确定性存储错误或本机 attempt 超时 | `Indeterminate` | 不交还，直接交 `RetryPolicy` | `kxed_task_attempt_total{outcome="indeterminate\|timeout"}` |

- **持久记录**。兼容的格式号、解不开的记录和未知格式的处理见 [Task 存储协议](TASK-STORAGE.md#taskservice-接入)。

Task 错误可按 HTTP 状态码和机器码定位。

| 错误情形 | HTTP | 机器码 `code` |
|---|---|---|
| 容量满、服务关闭或存储暂时不可用（`NotExecuted`） | 503 | `task_closed`、`task_no_executor`、`task_admission_timeout`、`task_result_capacity_exceeded`、`task_storage_unavailable`、`task_storage_busy`、`task_owner_unavailable` |
| 无共享存储时执行运维命令 / 检查点失租 / 协作交还 / 本地维护文件失败 | 503 | `task_shared_storage_required` / `task_lease_lost` / `task_handoff_draining` / `maintenance_unavailable` |
| 存储提交确认丢失 / 控制操作超时 / Map 图已关闭（`Indeterminate`） | 504 | `task_commit_unknown` / `task_timeout` / `task_map_closed` |
| 输入或结果超声明上限 | 413 | `task_too_large` |
| 触发器、推迟、分页、各类键、窗口、期限、ID、队列控制或维护参数非法 | 400 | `task_invalid_trigger`、`task_invalid_snooze`、`task_invalid_page`、`task_invalid_key`、`task_invalid_idempotency_key`、`task_invalid_affinity_key`、`task_invalid_exclusive_key`、`task_invalid_unique_key`、`task_invalid_unique_period`、`task_invalid_deadline`、`task_invalid_id`、`task_invalid_queue_control`、`maintenance_invalid` |
| 幂等键冲突、已取消、Map 子键重复或重复封口 | 409 | `task_idempotency_conflict`、`task_cancelled`、`task_map_key_conflict`、`task_map_seal_conflict` |
| 记录不存在或类型不符 / 结果已过 TTL 处于宽限期 | 404 / 410 | `task_not_found` / `task_result_expired` |
| 内部错误、`every_process` 违规提交、`.within` 后端不支持或异库、图满或 root 超期 | 500 | `task_internal`、`task_origin_forbidden`、`task_transaction_unsupported`、`task_transaction_database_mismatch`、`task_map_capacity_exceeded`、`task_deadline_exceeded` |

`TaskFailure` 各变体的 `CallFailure::code()` 对照表：

| `TaskFailure` 变体 | `code` | 含义 |
|---|---|---|
| `Business` / `RetryExhausted` | `task_business` / `task_retry_exhausted` | handler 返回业务错误 / 重试耗尽 |
| `AttemptTimeout` / `Panic` / `Codec` / `ResultTooLarge` | `task_attempt_timeout` / `task_panic` / `task_codec_failed` / `task_result_too_large` | 单次超时 / panic / 编解码失败 / 结果超限 |
| `NotExecuted` / `Indeterminate` / `Unreadable` | `task_not_executed` / `task_indeterminate` / `task_unreadable` | 远端未执行 / 结局未知 / 记录损坏无法解释 |
| `Map` / `MapNotSealed` / `MapperStateTooLarge` | `task_map_failed` / `task_map_seal_required` / `task_mapper_state_too_large` | mapper 报错 / 未调 `seal` / 检查点状态超限 |
| `Children` / `ChildFailed` / `Reduce` | `task_children_failed` / `task_child_failed` / `task_reduce_failed` | 子任务存在失败 / 子失败上报 / reducer 报错 |

## 8. 死信、优先级与队列分组

死信记录按 `tasks.dead_letter_retention`（默认 7d）保留，`TaskService` 提供四个管理方法（分页 `limit` 1..=256，首页锁定存储时钟上界防同轮重复扫出重放失败项）：

| 死信管理方法 | 行为说明 |
|---|---|
| `dead_letters(query)` | 按死信时刻分页返回 `DeadLetterPage`（并发读取失败摘要并截断至 1024B） |
| `requeue_dead(id)` | 原子删除死信并以原输入、幂等键与优先级分配新 `TaskId` 重新入队（attempt 归零） |
| `requeue_dead_letters(query)` | 整页逐条重投，返回 `DeadLetterReplay { replayed, failed, next, interrupted }` 支持断点续跑 |
| `purge_dead(ids)` | 单次至多 256 个 ID，立即置过期交回收循环物理删除 |

### 查询积压与控制队列

用 `ctx.tasks()?.backlog().await?` 按任务声明统计共享存储中的未结束记录。`scheduled` 包含尚未到点的计划，`due` 是其中已经到点的部分。判断当前是否仍有待处理工作用 `TaskBacklog::has_active_work()`。内存模式返回空列表，查看当前进程的待执行与运行中任务总量用 `TaskService::queue_depth()`。

SQL 后端做一次聚合查询。Redis 逐页读取状态，耗时随积压增长，不计被 Map 并发上限挡住且尚未入队的子任务。超过 `tasks.storage.startup_timeout` 时查询返回 `TaskControlError::Timeout`，请降低查询频率并检查存储负载。见[统计实现](../src/task/service/backlog.rs)。

暂停队列会阻止新领取，已运行的任务继续执行。`pause_queue_for(name, duration)` 到期后按存储时钟自动恢复，`pause_queue(name)` 则等显式调用 `resume_queue(name)`。`set_queue_concurrency(name, Some(n))` 修改每个进程的并发量，传入 `None` 恢复配置值。

- **队列与动态控制**。至多 16 个队列，用 `#[task(queue = "..")]` 或 `tasks.routes.<task>` 配置改投。各节点按 `poll_interval` 同步共享控制行，用 `queue_states()` 查询队列状态。
- **存储要求**。以下选项依赖持久存储，缺失时 `storage_refusal` 在预检与启动时拒绝。
  - `exclusive`（1..=128B）保证同键至多一个实例持租约执行。
  - `unique`（1..=256B）在阻挡期内复用句柄，或用 `Replace` 替换尚未开始的旧项。禁止与 `.cancellation` 同用。
  - `rate` 与 `global_concurrency` 分别限制集群速率和并发。超限时任务留队，不扣 attempt。
- **维护模式控制行**：`maintenance()` 与 `set_maintenance(..)` 优先写 Task 控制行（回退业务库 `kxed_task_control` 或本地 `kxed-maintenance` 文件）；放行口令（32..=128 字符）只存 blake3 哈希，错误口令按来源限流每分钟 10 次（超限回 429 `rate_limited`）。

## 9. 实现

### 9.1 Admission、TaskId 和 Bytes ownership

`Submit` 延迟至首次 `poll` 才执行选项校验、单次编码与全量配额预留，任何一步失败零残留；显式内存跨节点 `lookup_task` 扇出定位 `TaskOwnerTag` 后直连长轮询（独立占每 session 16 个控制面额度）。

### 9.2 Handle、状态、result TTL 和 cancel

状态列表和结果过期规则见[第 2 节](#2-taskidhandle状态和结果)。完成、取消与超时竞争单一终态 CAS，胜者将最大结果预留缩减为实际编码大小。

### 9.3 Deadline、retry 和幂等

所有重试都由 `class.can_retry(policy.is_idempotent())` 判定，规则见[第 4 节](#4-deadlineretry-和幂等)。

### 9.4 Normal、Map 和 MapReduce

Normal worker 原地轮询业务 future，不为每个任务单独 spawn。Map 的分块接纳和 MapReduce 的子结果解码见[第 3 节](#3-normalmap-和-mapreduce)。

### 9.5 Trigger、Cron occurrence 和 routing

显式内存 Cron 共用 8 并发扇出通道，配代次 `incarnation` 与 LRU 墓碑（逐出计 `kxed_task_cron_tombstone_evict_total{state}`）；心跳延迟超 `resume_fence` 后向对端发起只读探测，按优先级计入 `kxed_task_cron_fence_total{outcome}`：

| 判定优先级 | 对端应答条件 | `outcome` | 本机动作 |
|---|---|---|---|
| 1 | 任一对端不可达、解码失败或回 `Rejected` | `unresolved` | 保持暂停等待下一轮探测 |
| 2 | 任一对端确认本代或更高代次已取消 | `cancelled` | 本机落地取消 |
| 3 | 对端持有更高活跃代次 | `adopted` | 本机升级代次 |
| 4 | 对端确认存活、全回 `Unknown` 或无远端对端 | `confirmed` | 恢复正常触发 |

亲和转发持久请求携带 `trace_parent`，远端 `checkpoint` 经 `KIND_TASK_PROGRESS` 回送持有租约的协调节点落盘，防止写序号冲突。

### 9.6 双 admission gate、drain 和恢复

进程收到 `SIGTERM` 后先进入摘流段，即使 `server.shutdown.drain_delay = 0` 也会经过这一段。摘流段开始时，框架同时摘除 `/readyz`、关闭 `work_intake`，并调用 `TaskService::begin_shutdown_drain()` 与 `BackgroundDrain::enter_shutdown()`，这两个调用不可撤销。

本实例随即停止领取新任务、触发 Cron 和执行受管插件批次。`GET /drain/tasks` 报告 `draining=true`，恢复接口返回 409。业务 HTTP 照常服务到摘流结束。在途任务保持续租，并收到协作排空信号。

新任务提交取决于存储后端。纯内存和内存 SQLite 无法把任务交给其他实例，提交返回可重试错误 `TaskSubmitError::Closed`（HTTP 503）。文件 SQLite、MySQL、PostgreSQL、TiDB、Redis 等持久存储照常接收提交。

摘流与排空共用同一份时间预算。进入完整停机后，`MailboxPlugin` barrier 与 `TaskPlugin::drain` 会扣掉从收到信号起已经排空的时长，取消、租约归还与后续清理另有预算。单次等待任务结束默认最多 3 秒。排空或关闭超时、但取消和租约清理成功时只记警告，其他错误报告给插件宿主。连接池在清理任务之后关闭。

内网管理端口提供两阶段任务排空，不在业务端口挂载。

| 接口 | 对应 API | 行为 |
| --- | --- | --- |
| `POST /drain/tasks` | `TaskService::begin_task_drain()` | 本实例立即停止领取新任务与触发新 Cron，激活在途任务的 `drain_token`，供长任务协作交还 |
| `GET /drain/tasks` | `task_drain_status()` | 返回 `TaskDrainStatus { draining, in_flight }` |
| `DELETE /drain/tasks` 或 `POST /drain/tasks/resume` | `resume_task_drain()` | 取消预排空，恢复领取任务和触发 Cron。已进入停机阶段时返回 409，`draining` 仍为 `true` |

滚动升级时先发起预排空，再轮询到 `draining=true` 且 `in_flight=0`，最后发送停机信号。若取消升级，应在停机开始前恢复。预排空本身不取消已接纳的任务。

管理端口把 `TaskService` 和插件的 [`BackgroundDrain`](../../core/docs/PLUGIN.md) 合并计数。批处理还在运行时，即使所有 Task 都已结束，`in_flight` 仍可能大于零。进程内的 `TaskService::is_task_draining()` 和 `in_flight_tasks()` 只反映 Task。两种服务都未安装时，管理端口返回 `{"draining":false,"in_flight":0}`。
