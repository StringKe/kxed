# Task

> [!NOTE]
> Task 是 kxed 唯一的后台任务与定时调度能力。本文定义 Task 声明、提交构建器、状态机、重试与幂等、Cron 协调、跨进程亲和路由及死信运维的完整合同。Task、Result dispatch 与 Event 的选型分工见 [SPEC 第 7 节](../../../docs/SPEC.md#7-taskresult-dispatch-和-event)，持久存储底层协议见 [STORAGE](STORAGE.md)。

```mermaid
flowchart LR
    trig["触发来源：Now / At / After / Cron"] --> admit["TaskService 接纳（持久 TaskStore 或显式内存队列）"]
    admit --> mode{"TaskMode"}
    mode -->|"Normal"| norm["单次 handler 执行 -> Succeeded / 重试 / Dead"]
    mode -->|"Map"| map["map 产出 Normal child -> 等全部结束生成 MapReport"]
    mode -->|"MapReduce"| mr["map 产出 child -> 流式 reduce 汇总结果"]
```

## 1. 封闭类型和声明

`TaskMode` 封闭为 `Normal`、`Map`、`MapReduce` 三种模式；触发器封闭为一次性 `Now`、`At`、`After` 与周期计划 `CronSchedule` 两套独立公开类型（不把 `reduce` 拆成第四种模式，也不设合一的公开 `Trigger` 枚举）：

<!-- 不编译：封闭类型的形状摘要，CronSchedule 的私有字段省略 -->
```rust,ignore
pub enum TaskMode { Normal, Map, MapReduce }
pub enum InstanceTrigger { Now, At(SystemTime), After(Duration) }
pub struct CronSchedule { /* validated expression, UTC or CRON_TZ=<IANA name> */ }
```

### Task 声明的写法

`#[task]` 直接标注在 `impl NormalTask for T`、`impl MapTask for T` 或 `impl MapReduceTask for T` 块上（`T` 自行派生 `Serialize` 与 `Deserialize`）：

- **签名自动推导**：模式、输出 `O`、错误 `E` 与子任务 `type Child` 从方法签名 `Result<O, E>` 唯一推导（在宏属性中手写 `mode`、`output`、`error` 或 `child` 会编译报错）。
- **异步方法形态**：`NormalTask::run(self, &TaskCtx)`、`MapTask::map(self, &MapCtx<Self::Child>)`、`MapReduceTask::map(&mut self, &MapCtx<Self::Child>)`（修改后的 `&mut self` 在 `seal` 后持久化为检查点供 `reduce` 重建）与 `MapReduceTask::reduce(self, &ReduceCtx<..>)`。
- **失败钩子 `failed`**：在 `impl NormalTask` 内定义 `async fn failed(self, ctx: &TaskCtx, failure: TaskFailure<E>)` 即可在结算为 `Failed`（含死信）时同事务原子接纳一条钩子任务（`ctx.origin()` 为 `TaskOrigin::Failed(原 TaskId)`，用 `ctx.delivery_key()` 去重；`Cancelled`、`DeadlineExceeded`、`Lost` 不触发，钩子自身不重试；显式内存模式返回 `TaskRegisterError::FailedHookRequiresDurable`）。

声明属性参数全部可选：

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

加密兼容与未认领普查：

- **平滑开关 `encrypted`**：读方按首字节区分密文与明文，增删属性或配合 `aliases` 改名均可平滑读取；轮换密钥时旧 key 须留在 `app.previous_keys` 直至旧记录结束；幂等指纹使用 `app.key` 对明文做 keyed hash。
- **启动普查 `name_census`**：`TaskPlugin` 启动时扫描无声明或别名认领的未结束记录，按 `(键, 名字)` 写 warn 并更新 `kxed_task_unregistered_name_records`（超时仅 warn 不阻断启动）。

### 提交与计划注册

- **一次性提交**：`ctx.submit(task)` 返回 `Submit<'_, T>`，首次 `.await` 时编码接纳并返回 `Result<TaskHandle<T>, TaskSubmitError>`；丢弃 `TaskHandle` 不取消任务，仅 `cancel().await` 或 `.cancellation(token)` 传播取消。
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

### 输入与结果上限

单机与多实例共用统一的编码上限常量（经 `kxed::limits` 导出，预留 1KiB wire 帧头；更大载荷应存入对象存储或数据库，Task 仅传引用）：

| 声明常量 | 上限 | 下限与用途 |
|---|---|---|
| `MAX_ENCODED_INPUT_BYTES` | `MAX_TASK_INPUT_BYTES`（63,000 bytes） | 1 byte |
| `MAX_ENCODED_RESULT_BYTES` | `MAX_TASK_RESULT_BYTES`（64,504 bytes） | `MIN_ENCODED_RESULT_BYTES`（64 bytes，保证框架错误总能写入终态） |

入站远端执行按接收端声明核对上限，不符返回 `RemoteRejection::SchemaMismatch`；kind `0` 专属于带租约帧，无租约使用 kind `0` 按 `Serialization` 拒收。

### TaskPlugin 与执行上下文

- **读取执行节点状态**：`TaskCtx`、`MapCtx` 与 `ReduceCtx` 读取实际执行进程的 `AppCtx`；连接池与请求身份不跨进程传输。
- **审计操作者传递**：`TaskCtx::actor()` 在提交时捕获 `current_actor()`（无作用域为 `system`，Cron 为 `cron`，子任务与 reducer 继承 root）并在 `within_actor` 内运行；它仅用于审计列记录而非业务授权（授权任务请用 `task` 位置 procedure，见 [SPEC 执行位置](../../../docs/SPEC.md#执行位置)）。

### TaskSettings 与 scheduler 存活

`TaskSettings` 要求所有时长非零且 `control_timeout <= storage_lease_duration / 3`（违规返回 `TaskSettingsError`）。`TaskPlugin` 通过受管 supervisor 监控后台调度器与全图激活屏障：

| 运行状态或异常 | 处置行为 |
|---|---|
| 全图 `Active` 之前调用 `submit` / `schedule_cron` 或收到远端执行 | 分别返回 `Closed` 与 `RemoteRejection::Closed`（不分配 `TaskId`） |
| 启动首次受控 `poll` 发现 scheduler 已停止 | 应用启动直接失败 |
| 运行期非停机退出，或持久 dispatcher 遇非暂时存储错误 / panic | 关闭准入并拉低 readiness；持久模式在 `control_timeout` 内并发释放已领租约供其他节点接管，内存模式将未完项置为 `Lost` |
| Cron 扫描遇单行损坏 vs 无法定位单行的错误 | 单行按 `(id, incarnation)` 排除一租期；无法定位则暂停本机 Cron 一租期（见 `STORAGE.md`） |
| 进入停机 `drain_for`（完成屏障） | 关闭外部与 Cron 准入，已接纳任务与子图经内部闸门跑完；超时返 `TaskControlError::Timeout` 并打细分计数 warn |

## 2. TaskId、handle、状态和结果

- **不透明标识与回查**：`TaskId` 为 16 字节（JSON/路径序列化为 32 位小写 hex，CBOR/postcard 为二进制），携带 coordinator generation 与单调 attempt。`ctx.lookup_task::<T>(id).await?` 与 `lookup_cron::<T>(id).await?` 对非法格式回 400 `task_invalid_id`，未装插件回 503 `task_owner_unavailable`，类型不符回 404。
- **12 种状态与 5 种终态**：`TaskStatus` 含 `Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing` 及六个单次 CAS 终态 `Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`、`Dead`（状态码 11，其 `outcome()` 仍映射为五终态 `TaskOutcome` 中的 `Failed`）。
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

同一次准入共享单一绝对期限，满载结局如下：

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
flowchart LR
    AtAfter["InstanceTrigger::At/After"] --> Scheduled
    Cron["Cron occurrence"] --> Scheduled
    Now["InstanceTrigger::Now"] --> Queued
    Scheduled --> Queued
```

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

- **分批追加与单槽防死锁**：mapper 通过 `emit_child` / `emit_children`（先整批验重 `DuplicateKey` 与容量 `Capacity`，再按 64 条 / 1MiB 分块原子落盘，崩溃重放幂等复用）产出子任务，完成后必须调用 `seal()` 才进入 `WaitingChildren`；等容量期间临时交还执行槽，故 `concurrency = 1` 也不会死锁。
- **Map 汇总与进度查询**：`Map` 结束后产出定长 `MapReport`（全成回 `Succeeded(report)`，有败回 `Failed(Children { report })`）；`TaskHandle::progress().await` 读取 `BatchProgress`（SQL 索引聚合、Redis O(1) 累加，见 [Task 存储协议](STORAGE.md#graphstore-协议)）。
- **MapReduce 流式归约**：全部 child 终态后按 ordinal 逐条流式解码 `MapChildOutcome<T>` 运行 `reduce`；接管重跑时从 `map` 检查点与完整子结果序列重新归约，副作用须保持幂等。

### 后继与失败钩子的持久化

`.then`、`.catch` 与 `failed` 钩子经 `TaskStore::finish_with` 在赢得终态结算的同一 SQL 事务或同一 Redis `finish` 脚本内原子写入（见 [Task 存储协议](STORAGE.md#终态取消与保留)），保证恰好接纳一次且不因崩溃丢失。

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

中间件、检查点、推迟与事务同提交规则：

- **中间件与推迟**：`App::task_middleware(m)` 包裹 Normal Task 每次 attempt；`ctx.snooze_for(delay)?`（`<= 30d`，超限 400 `task_invalid_snooze`）配 `Ok` 返回可将记录放回 `Scheduled` 同一 attempt，不扣重试且保留检查点。
- **业务检查点 `ctx.checkpoint(&state)`**：在租约下保存进度（超 `max_input` 回 413 `task_too_large`），`last_checkpoint::<S>()?` 读回；失租回 503 `task_lease_lost`（转发执行的任务经 `KIND_TASK_PROGRESS` 回送持有方落盘，断连回 503 `task_owner_unavailable`；Map/reducer 调它回 500 `task_internal`）。
- **滚动预排空与协作交还**：`ctx.is_draining()` 与 `ctx.drain_token()` 仅在实例优雅停机或管理端口触发 `POST /drain/tasks`（`TaskService::begin_task_drain`）时生效，与业务 `TaskHandle::cancel()` 严格解耦（业务取消不会触发 `is_draining()`，直接使任务结算为 `Cancelled`）。handler 调用 `return Err(ctx.yield_for_handoff(&state).await)` 先在当前租约保存检查点并返回 503 `task_handoff_draining`，调度器随即零延迟释放租约并将持久记录置回 `Queued`，供其他存活实例秒级读回 `last_checkpoint` 续跑；交还递增 `handoffs` 与 `kxed_task_handoff_total` 而不消耗业务 `attempt` 重试次数，连续交还达 `MAX_HANDOFFS`（8 次）后回落 `RetryPolicy` 处置（失租返 503 `task_lease_lost`，Map/reducer 返 500 `task_internal`）。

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
- **幂等键格式**：`IdempotencyKeyHeader` 将登录请求编码为 `<guard>:<len>:<subject>:<key>`、匿名请求编码为 `-:<key>`（非法回 400 `task_invalid_idempotency_key`，认证不可用回 503 `authentication_unavailable`）；`.key(..)` 在保留期内对同声明同摘要复用句柄，异内容回 `IdempotencyConflict`。
- **SQL 事务内提交 `.within(&txn)`**：写入前核对[库身份](../../../docs/GLOSSARY.md#db-identity)（见 [STORAGE.md 的事务内接纳](STORAGE.md#事务内接纳)），SQLite 须用 `db.begin_write()` 以 IMMEDIATE 开启防升级锁回 503 `task_storage_unavailable`：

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

- **原子换代**：`declare_cron` / `App::cron` 的计划名限 1..=256 字节（越界回 `CronScheduleError::InvalidName`）。持久 ID 由 `(声明名, 计划名)` 派生，内容变化调 `replace_cron` 换新代次（旧句柄取消回 `Superseded`，高代次记录不被低代次覆盖）；内存模式按 `(声明时刻, id)` 保留最新并广播墓碑。

### App::cron 的对账与代次

持久调度进程启动后调用 `retire_undeclared_app_crons` 自动取消不再声明且代次不高于当前构建的遗留计划（重试 3 次失败计 `kxed_task_cron_reconcile_failure_total` 并转后台每租期重试）：

- **代次优先级**：`tasks.cron.generation`（非零覆盖值，回退上一版本计划时临时设为当前 `date +%s`，再次发版前移除） > `SOURCE_DATE_EPOCH`（提交时间） > `#[kxed::main]` 编译时刻 unix 秒。

### 列出计划

`cron_schedules::<T>(after, limit)` 按 ID 升序分页返回活跃 `CronScheduleInfo`（`limit` 1..=256，越界回 `CronReadError::InvalidLimit`）。

### 不比对声明类型的运维方法

`TaskService` 提供供 CLI 使用的五个无类型入口：`inspect_any(id)`、`cancel_any(id)`、`cron_schedules_by_name(name, after, limit)`（未知名字 404 `task_not_found`）、`trigger_cron(id)`（立即接纳一条 `Now` 任务，内存模式回 `ProcessLocal`）、`dead_census()` 与跨声明目录 `cron_schedule_page(task, after, limit)`。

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

成员变化时旧 owner 经 `KIND_TASK_CRON_SEEN_HANDOFF` 移交容量 8 的已触发窗口（计 `kxed_task_cron_seen_transfer_total`，实现细节见[第 9.5 节](#95-triggercron-occurrence-和-routing)）；本机容量满时推迟游标并计 `deferred`；心跳延迟超 `tasks.cron.resume_fence`（默认 3s）时先向对端探测确认取消状态再恢复触发。

## 6. 有界 ownership 和 Bytes

所有队列、子图、Cron 与结果保留区均受编译期与配置硬上限约束；输入与子任务结果在准入或完成时各做唯一一次无尾随字节 CBOR 编码生成 `Bytes`，后续排队、转发与重试均在锁外 `O(1)` 克隆共享，配额许可随记录持有至终态回收。

## 7. N=1、N>1、Fabric adapter 和 durability

- **优先级领取与亲和选路**：持久队列按 `High > Normal > Low` 及到期时间领取（满批自动发提示接力唤醒同伴）；`.affinity(TaskAffinity::new(R::NAME, key)?)`（上限各 256 字节）复用 Resident HRW 将任务优先路由至实体所在节点（degraded 时退回普通选路）。
- **远端执行与租约观察**：`KIND_TASK_EXECUTE` 转发持久任务时携带完整租约，接收端持续观察同一存储上的租约状态（失租立即中止回 `Aborted`，见 [`STORAGE.md`](STORAGE.md)）；亲和目标不可达或停机时，持久任务最多将同一 attempt 写回未开始交还 8 次（计 `kxed_task_handoff_total`），耗尽再交 `RetryPolicy`：

| 亲和或远端异常条件 | 分类 | 持久任务处置 | 关键指标 |
|---|---|---|---|
| 目标在 handler 前因容量或声明拒绝 | `NotExecuted` | 直接交 `RetryPolicy` | `kxed_task_remote_execute_total{outcome="affinity_unavailable"}` |
| 目标停机（`Closed`）、不可达，或停机打断（`Interrupted`） | `NotExecuted` / `Indeterminate` | 至多指数退避交还 8 次，耗尽按对应分类交 `RetryPolicy` | `kxed_task_handoff_total{outcome="released\|exhausted"}` |
| 传输超时、应答损坏、确定性存储错误或本机 attempt 超时 | `Indeterminate` | 不交还，直接交 `RetryPolicy` | `kxed_task_attempt_total{outcome="indeterminate\|timeout"}` |

- **信封版本与损坏隔离**：持久信封读写格式 7/6、兼容读格式 5；未知格式不结算并计 `kxed_task_unexplained_records_total{outcome="foreign_format"}`（触发 `KxedTaskForeignFormatReleased`，用 `task list/cancel --foreign-format` 处置）；损坏记录在第 5 次领取时结算为 `Failed(Unreadable)`。

Task 公开错误的 HTTP 状态码与机器码映射汇总如下：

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

队列控制、并发隔离与维护状态合同：

- **队列与动态控制**：至多 16 个队列（`#[task(queue = "..")]` 或 `tasks.routes.<task>` 配置改投）；`pause_queue[_for]`、`resume_queue`、`set_queue_concurrency` 与 `queue_states()` 读写共享控制行，各节点按 `poll_interval` 同步。
- **互斥、唯一与全局限额**：均依赖持久存储（缺存储时在预检与启动期由 `storage_refusal` 拦截）：`exclusive`（1..=128B）保证同键至多单实例持租约执行；`unique`（1..=256B，禁与 `.cancellation` 同用）在阻挡期内复用句柄或 `Replace` 替换未开始旧项；`rate` 与 `global_concurrency` 跨全集群限速限并发（超限留队不扣 attempt）。
- **维护模式控制行**：`maintenance()` 与 `set_maintenance(..)` 优先写 Task 控制行（回退业务库 `kxed_task_control` 或本地 `kxed-maintenance` 文件）；放行口令（32..=128 字符）只存 blake3 哈希，错误口令按来源限流每分钟 10 次（超限回 429 `rate_limited`）。

## 9. 实现

### 9.1 Admission、TaskId 和 Bytes ownership

`Submit` 延迟至首次 `poll` 才执行选项校验、单次编码与全量配额预留，任何一步失败零残留；显式内存跨节点 `lookup_task` 扇出定位 `TaskOwnerTag` 后直连长轮询（独立占每 session 16 个控制面额度）。

### 9.2 Handle、状态、result TTL 和 cancel

```text
Scheduled, Queued, Running, Mapping, WaitingChildren, Reducing,
Succeeded, Failed, Cancelled, DeadlineExceeded, Lost, Dead
```

完成、取消与超时竞争单一终态 CAS，胜者将最大结果预留缩减为实际编码大小；`TaskStore::inspect` 分离逻辑过期（410）与 `2 × result_ttl` 后的物理删除（404）。

### 9.3 Deadline、retry 和幂等

所有重试统一收敛至 `class.can_retry(policy.is_idempotent())`（见[第 4 节](#4-deadlineretry-和幂等)）；`SqlTaskStore::admit_within` 写入前查询比对库身份防误写同实例其他库的同名表。

### 9.4 Normal、Map 和 MapReduce

Normal worker 原地轮询业务 future 免逐任务 spawn；Map 分块接纳见[第 3 节](#3-normalmap-和-mapreduce)；MapReduce 通过有界流逐条解码子结果免全量装入内存。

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

运行时分设外部根任务闸门与内部子图闸门：`begin_shutdown` 先置 `work_intake=false` 并关外部闸门切走新流量，让在途图任务经内部闸门跑完收尾，最后由 `TaskTracker` 汇合全部协程后再关闭存储连接池。

两阶段任务预排空入口通过 `TaskService::begin_task_drain()`、`is_task_draining()`、`in_flight_tasks()` 与 `task_drain_status()`（返回 `TaskDrainStatus { draining, in_flight }`）暴露，并由内网管理端口 `GET /drain/tasks` 与 `POST /drain/tasks` 代理（绝不挂载业务端口）：触发后立即停止本实例领取新任务与新 Cron 触发，同时激活在途任务的 `drain_token` 驱动长任务协作交还。
