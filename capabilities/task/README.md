# kxed-task

`kxed-task` 是 kxed 唯一的 Task capability crate，也是 Task 语义的唯一 owner。它拥有 declaration registry、trigger、mode、queue、Cron owner、Map/MapReduce coordinator、result ledger、幂等预留和 drain，通过唯一的 `TaskPlugin` 接入 Plugin lifecycle。Cron、Map 和 MapReduce 都不是独立 Plugin。

本 crate 不依赖 `kxed-fabric`。共享存储的进程通过原子操作和租约分担任务。亲和执行和显式内存模式的多进程放置经本 crate 定义的路由 SPI（`src/host/routing.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入。业务 API 不暴露 `NodeId`、`Dest`、`tell` 或 `ask`，同一份业务代码在 `N=1` 与 `N>1` 下写法相同。

应用可以直接依赖本 crate 并注册 `TaskPlugin`，也可以用 `kxed` facade 的默认 assembly，两条路径使用同一个 `TaskPlugin` 合同。

持久执行与显式内存执行各覆盖什么见 [SPEC 第 7 节](../../docs/SPEC.md#7-taskresult-dispatch-和-event)。SQL adapter 支持 SQLite、PostgreSQL 和 MySQL，Redis adapter 支持 Redis 和 Valkey。独立 assembly 使用 `TaskPlugin::with_sql_storage`、`TaskPlugin::with_redis_storage`、`TaskPlugin::with_storage` 或 `TaskService::with_storage`。共享同一存储的进程自动领取任务，并保留重试进度、图状态、结果与取消状态。MapReduce 恢复 mapper 完成态并重新读取有序子结果。Cron 计划恢复后按 misfire 策略处理已到期 occurrence（缺省只补最后一次，`CatchUp` 分批逐个补跑），触发事务同时提交任务与游标。`lookup_cron::<T>(id).await` 在内存与持久模式下使用相同异步入口。连接、幂等、fencing、容量及模式边界见 [Task 存储协议](STORAGE.md)，NoSQL 配置和持久化要求见 [Redis/Valkey Task 存储](REDIS.md)。

```toml
kxed-task = { git = "https://github.com/StringKe/kxed.git" }
```

kxed 还没有发布到 crates.io，依赖写成 git 依赖，写法见[仓库 README 快速开始](../../README.md#快速开始)；开 PostgreSQL 或 MySQL 存储 feature 时照抄[依赖补丁](../../README.md#依赖补丁)的 `[patch.crates-io]`。

## 声明与提交

在 handler 的 trait impl 上写 `#[task]` 声明，输出与错误类型取自 `run` 的签名，全部参数都可省略。参数与缺省值见 [SPEC 第 7.1 节](../../docs/SPEC.md#71-封闭类型和声明)，跨进程名字 `name` 与改名用的 `aliases` 见 [SPEC 第 7.12 节](../../docs/SPEC.md#712-跨进程名字与改名)，操作步骤见[后台任务教程](../../docs/guide/04-tasks.md)。

```rust
use kxed_core::{AppCtx, AppErr, StatusCode};
use kxed_task::{AppCtxTasks, NormalTask, TaskCtx};
use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize)]
struct Sum {
    values: Vec<u64>,
}

#[kxed_task::task]
impl NormalTask for Sum {
    async fn run(self, _ctx: &TaskCtx) -> Result<u64, AppErr> {
        self.values.into_iter().try_fold(0_u64, |total, value| {
            total.checked_add(value).ok_or_else(|| AppErr::new(StatusCode::BAD_REQUEST, "sum overflow"))
        })
    }
}

async fn sum(ctx: &AppCtx) -> Result<u64, AppErr> {
    let total = ctx.submit(Sum { values: vec![1, 2, 3] }).await?.output().await?;
    ctx.submit(Sum { values: vec![total] })
        .after(Duration::from_secs(5))
        .key(format!("sum-{total}"))
        .await?;
    Ok(total)
}
# fn main() {}
```

提交从任何带 `AppCtx` 的上下文发起：`ctx.submit(task)` 返回 builder `Submit`，`.await` 时才接纳。缺省立即入队，`.at(time)` 在绝对时刻触发，`.after(delay)` 在相对延迟后触发；`.key`、`.retry`、`.timeout`、`.deadline`、`.priority`、`.affinity`、`.cancellation` 与 `.max_result` 都可省略，省略时取 `#[task]` 声明。SQL 存储下 `.within(&txn)` 把接纳写进调用方事务，见[事务内提交](#事务内提交)；`.then` 与 `.catch` 串起成功后与失败后的后继，见[失败钩子与任务链](#失败钩子与任务链)。同一类型的一批 Task 用 `ctx.submit_all(tasks).await?` 一次立即接纳，至多 1000 条，持久存储下全成或全不成，合同见 [SPEC 的能力边界](../../docs/SPEC.md#11-能力边界)。`AppState` 里没有 `TaskService` 或 service 已停机时返回 `TaskSubmitError::Closed`（Cron 为 `CronScheduleError::Closed`）。

`handle.output().await?` 等到终态并取出 `T::Output`，其余结局进 `TaskOutputError`，`?` 转成 `AppErr`：handler 自己返回的错误（含 Map、Reduce 阶段与重试用尽）原样转换，`Cancelled` 为 409 `task_cancelled`，`DeadlineExceeded` 为 504 `task_deadline_exceeded`，`Lost` 为 502 `task_lost`，框架失败与结果读取错误沿用各自的分类。需要区分每一种结局时用 `handle.outcome()` 拿完整的 `TaskOutcome`。回查用 `ctx.lookup_task::<T>(id)`，收 `TaskId` 或它的文本，文本不合法为 400 `task_invalid_id`。`TaskId` 在 JSON、`Path` 与 `Query` 里是 32 位十六进制字符串，可以直接放进请求与响应。`TaskStatus` 的 serde 与 `Display` 都是 snake_case（如 `waiting_children`），可以直接写进响应。

运行期登记 Cron 用 `ctx.schedule_cron("0 */5 * * * *", task)`，按名字对账用 `ctx.declare_cron(name, schedule, task)`；计划参数接受表达式字符串或 `CronSchedule`，要设 misfire 或 overlap 策略时才传 `CronSchedule`。Cron occurrence 的优先级与重试取声明值。

`TaskMode` 有三种：`Normal` 单次执行，`Map` 扇出子任务，`MapReduce` 在子任务全部落定后再跑 reduce。handler 直接写成 `async fn`：`NormalTask::run(self, ..)`、`MapTask::map(self, ..)`、`MapReduceTask::map(&mut self, ..)` 与 `MapReduceTask::reduce(self, ..)`，trait 要求返回的 future 是 `Send`。MapReduce 的 `map` 改过的字段随 mapper 完成态持久化，`reduce` 从这个值开始。Map 与 MapReduce 的子任务归属、准入与结果回收由 `graph` 模块处理，不由业务维护。

三种上下文 `TaskCtx`、`MapCtx` 与 `ReduceCtx` 都按引用传给 handler，和 HTTP handler 同一写法读实际执行进程的依赖与配置：`ctx.state::<T>()`、`ctx.require_state::<T>()?`、`ctx.config::<C>()?`，`ctx.app()` 取 `&AppCtx` 传给业务辅助函数。这些方法来自 `kxed_core::AppCtxAccess`，facade prelude 已匿名引入，只依赖本 crate 时写 `use kxed_core::AppCtxAccess as _;`。`TaskCtx::delivery_key()` 对同一条记录的每次 attempt 都相同：提交带了键就是它，否则由 TaskId 派生，handler 用它给邮件、支付等外部副作用去重。`TaskPlugin` 注入所在 App 的状态，远端执行注入接收进程的状态，不传输 service 实例，也不继承 HTTP request 或授权 identity。`TaskCtx::actor()` 是随任务传递的审计操作者：提交方的 `current_actor()`，没有作用域时为 `system`，Cron occurrence 为 `cron`；handler、mapper 与 reducer 在该操作者的作用域内运行，本机、远端和持久领取后一致。独立 assembly 可用 `TaskService::with_app_state(settings, state)` 注入业务依赖。

## 生命周期与可观测状态

`TaskStatus` 是 12 个状态：`Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing`、`Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost` 与死信 `Dead`。进程内队列的 scheduler 异常退出时，本机将未完成任务结算为 `Lost`；coordinator 进程消失后，其他进程返回 `OwnerUnavailable` 或 `NotFound`。持久模式以数据库终态为准，未提交终态的任务在租约到期后可被其他进程恢复。

`TaskPlugin` 在 drain 阶段等待已接纳任务，并在窗口耗尽时取消和等待自有 handler 退出；等待窗口为其后的 plugin 留出四分之一总窗口（至少 1s，且不超过剩余预算的一半），划分见 [STORAGE.md](STORAGE.md)。到期时刻或下一次重试晚于 drain 窗口的任务不在等待之列：内存任务结算为 `Cancelled`，持久任务交还租约。窗口耗尽时写一条 warn 日志，列出仍在途的工作构成。该阶段是 completion barrier，把 Task 清理放在全部 plugin 的 shutdown 之前。零预算退出仍执行清理，超时与 owner 故障通过 lifecycle error 返回；远端 handler 未能在 join 窗口内析构时报告超时，不把 abort 信号视为完成。

`Submit` 的链式方法控制单次提交：`.deadline` 绝对截止、`.timeout` 总执行时限（两者二选一）、`.retry` 重试策略、`.key` 幂等键、`.affinity` 放置亲和、`.cancellation` 取消令牌。结果上限跟随声明的 `max_result`，`.max_result(bytes)` 只用于把这次提交的上限收得比声明更紧。单次尝试时限由 `RetryPolicy::with_attempt_timeout` 设置。上限是硬约束，构造时不报错，`.await` 时超出即 `TaskSubmitError::InvalidOptions(TaskOptionsError)`：总尝试至多 16 次、退避至多 1 小时、单次尝试与总执行时限各至多 24 小时、幂等键 1 到 256 字节（code `task_invalid_idempotency_key`）、结果编码至少 64 字节。

`kxed_task_attempt_total{outcome}` 统计 Normal 和子任务的每次执行，包括触发重试的失败。`kxed_task_panic_total{phase="normal|map|reduce"}` 统计协调者观测到的 panic，普通任务与子任务使用 `normal`。Mapper 和 Reducer 的 panic 不冒充 Normal attempt。panic 同时输出带 phase、mode、kind、TaskId 和声明名字的 ERROR 日志，不输出 panic message、payload 或 result。远端执行的 panic 在协调者收到结果后计数，持久任务的接管和重试分别按实际观测计数。

## 容量与背压

进程内队列按 `TaskSettings` 限制容量。ready 与 scheduled 队列满时提交等待到 admission deadline，仍没有空位返回 `AdmissionTimeout`；结果保留区只在 retention 到期时腾出，占满时提交立即返回 `ResultsFull`，`kxed_task_reject_total{reason="results_full"}` 单独计数。ready 与 scheduled 队列各有 item 数与字节数两个维度，scheduled 另有 `scheduled_horizon` 限制最远可排多久。`concurrency` 限本机并发，`remote_concurrency` 单独限本机接收的远端执行并发，`None` 时跟随 `concurrency`，不限制本机向外派发。result ledger 由 `result_items`、`result_bytes` 与 `result_ttl` 三者共同回收。进程内幂等预留由 `idempotency_items` 与 `idempotency_key_bytes` 限制。持久模式按这些容量恢复本机执行记录，数据库排队总量由数据源配额约束。

Cron 侧另有九项：`cron_schedules`、`cron_occurrences`、`cron_scan_limit`、`cron_catch_up_limit`、`cron_transfer_limit`、`cron_resume_fence`、`cron_misfire_grace`（`CronMisfire::Skip` 的宽限期）、`cron_generation`（`App::cron` 的代次，facade 缺省取 `#[kxed::main]` 记下的构建时刻，`tasks.cron.generation` 非零时取它）与 `scheduling_enabled`。图任务侧九项以 `graph_` 前缀限制子任务数量、载荷、结果、单 root 在途与总字节以及重排窗口：`map_child_items`、`map_child_payload_bytes`、`map_child_result_items`、`map_child_result_bytes`、`map_per_root_children`、`map_per_root_in_flight`、`map_per_root_bytes`、`map_total_bytes` 与 `map_reorder_window`。

远端执行的接收端不等待容量：ready、result 或 running 额度不足时立即应答 `Busy`，接收端不占用 session 的 ask 并发位排队。普通选路的协调者在同一 attempt 内回落本机；亲和任务不回落，计入 `affinity_unavailable`，按确定未执行（`NotExecuted`）把这次 attempt 交给 `RetryPolicy`。入站 Result long poll 同时最多 8 个，超出的请求立即返回 `Pending`，调用方按 `control_timeout` 补足间隔后重读。

容量满在 Task、Resident 与 dispatch 上用不同的名字，含义都是「确定没有执行，稍后重试可能成功」。名字的差别只表示是否先等待：

| 错误 | 触发条件 | 等待 | HTTP code | 指标 | `class() == NotExecuted` |
| --- | --- | --- | --- | --- | --- |
| `TaskSubmitError::AdmissionTimeout`（Cron 注册与 Map emit 同名） | ready 或 scheduled 队列满 | 等到 `admission_timeout` | 503 `task_admission_timeout` | `kxed_task_reject_total{reason="timeout"}` | true |
| `TaskSubmitError::ResultsFull` | 结果保留区满 | 不等 | 503 `task_result_capacity_exceeded` | `kxed_task_reject_total{reason="results_full"}` | true |
| `TaskStoreError::Overloaded` | SQLite 与 MySQL 的 group commit 队列满，或接纳在所在批次开始前到期；PostgreSQL、TiDB 接纳在取得许可、连接、BEGIN 前到期；SQL 连接池已满且没有空闲连接时等连接超时（包括 `connect` 自建池上 BEGIN 的本地期限到期），数据库黑洞期间连接被挂住的语句占满也算。池未满时的超时来自新建连接失败，仍是 `Unavailable`。Redis 与 Valkey 回 `BUSY`（长脚本占住服务器）或 `OOM`（noeviction 实例写满）时同样是它，`LOADING` 按结论未知处理，见 [Redis 存储](REDIS.md#服务器繁忙与写满) | 队列满与服务器拒绝不等；等许可或连接时到调用方期限为止 | 503 `task_storage_busy` | `kxed_task_reject_total{reason="overload"}` | true |
| 远端执行 `Busy`（内部应答） | 接收端 ready、result 或 running 额度不足 | 不等 | 不出现在 HTTP，协调者回落本机或交给 `RetryPolicy` | `kxed_task_remote_execute_total{outcome="fallback"}` 或 `{outcome="affinity_unavailable"}` | - |
| Resident `Busy` | 实例数、mailbox 深度或 id 字节预算已满 | 不等 | 503 `resident_busy` | `kxed_resident_activate_reject_total`、`kxed_resident_mailbox_reject_total` | true |
| dispatch `Reject::Busy` | 发送队列、在途预算或对端容量已满 | 不等 | 503 | - | true |

## 重试与错误分类

一次 attempt 失败后先归到 `FailureClass`，再按 `class.can_retry(policy.is_idempotent())` 决定是否重试：

| attempt 结果 | 分类 | 用尽或不重试时的结局 |
| --- | --- | --- |
| 亲和目标拒绝（容量、声明、runner 不符）、停机或请求未送达 | `NotExecuted` | `TaskFailure::NotExecuted { attempt }` |
| 远端结果未知（传输超时、应答解不开、接收端中止或停机打断） | `Indeterminate` | `TaskFailure::Indeterminate { attempt }` |
| 本机 attempt 期限到期 | `Indeterminate` | `TaskFailure::AttemptTimeout { attempt }` |
| handler panic | `Indeterminate` | `TaskFailure::Panic` |
| [Task 中间件](#task-中间件)返回 `Err(AppErr)` | 错误的分类；handler 跑完后的 `NotExecuted` 按 `Indeterminate` 计 | handler 没运行时 `NotExecuted { attempt }`，跑完后 `Indeterminate { attempt }` |
| 输入或结果编解码失败 | `Settled` | `TaskFailure::Codec` |
| handler 返回 `Err(E)` | `E` 的 `CallFailure::class()`；没有实现 `CallFailure` 时为 `Indeterminate` | `Settled` 首次即永久：`Business(E)`；重试用尽：`RetryExhausted { attempts, last }` |

重试策略只有两档。`RetryPolicy::fixed(max_attempts, backoff)` 与 `exponential` 只重试 `NotExecuted`；再加 `.idempotent()`（`#[task(retry = "at_least_once")]` 即 `RetryPolicy::at_least_once()`）后结果未知的 `Indeterminate` 也重试，handler 可能因此对同一条记录运行多次，外部副作用用 `TaskCtx::delivery_key()` 去重。提交不要求幂等键。持久任务在目标停机或不可达时先交还记录给其他进程，同一 attempt 连续交还 8 次后再按上表收尾。远端执行回来的业务错误由协调者用本地同名声明判定。`TaskFailure::business_error()` 对 `Business`、`RetryExhausted`、`Map` 与 `Reduce` 都返回 handler 的业务错误，调用方不必分别匹配。`TaskFailure::Unreadable` 表示存储里的记录无法被当前版本解释，见 [STORAGE.md](STORAGE.md)。

重试等待在 backoff 之上叠加最多 25% 的延后抖动，熵源是 TaskId 与尝试序号（子任务用其派生的 TaskId）：同一批同时失败的任务不会在同一时刻重试，同一任务的节奏可复现，抖动只延后不提前，等待仍受 root deadline 约束。`RetryPolicy::exponential(max_attempts, initial)` 的第 n 次重试前等待 `initial × 2^(n-1)`，封顶 1 小时，再叠加同样的抖动。`RetryPolicy::steps(max_attempts, &[..])` 的第 n 次重试前等待表的第 n 项，表用完后一直取最后一项，表 1 到 16 项、每项封顶 1 小时；退避表随记录写进执行信封（格式 6 起），子任务沿用 root 的策略。

后台领取、续租、检查点、结算、清理与 Cron 扫描把 `Overloaded` 与 `Unavailable` 同样当作瞬时错误，按存储重试间隔退避。

## Task 中间件

所有 Normal Task 共用的前后逻辑实现 `TaskMiddleware`，facade 下用 `App::new().task_middleware(WarehouseOnline)` 登记，多个中间件按登记顺序由外向内执行：

```rust
use kxed_core::{AppErr, StatusCode};
use kxed_task::{TaskCtx, TaskFuture, TaskMiddleware, TaskNext};

struct WarehouseOnline;

impl TaskMiddleware for WarehouseOnline {
    fn handle<'a>(&'a self, ctx: &'a TaskCtx, next: TaskNext<'a>) -> TaskFuture<'a, Result<(), AppErr>> {
        Box::pin(async move {
            if !warehouse_online(ctx).await {
                return Err(AppErr::new(StatusCode::SERVICE_UNAVAILABLE, "warehouse is offline"));
            }
            next.run().await
        })
    }
}

async fn warehouse_online(_ctx: &TaskCtx) -> bool {
    true
}
# fn main() {}
```

`next.run().await` 执行内层中间件与 handler，handler 跑完后返回 `Ok(())`，handler 自己的输出或业务错误照常结算。这里的 503 让这次 attempt 按确定未执行失败，handler 不运行，普通档与 idempotent 档都会重试；分类与终态的完整对照见 [SPEC 第 7.4 节](../../docs/SPEC.md#74-deadlineretry-和幂等)。

## 业务检查点

处理大批数据的 Task 每做完一段把进度写进记录，进程崩溃或重试后从最后一次写下的位置继续：

```rust
use kxed_core::AppErr;
use kxed_task::{NormalTask, TaskCtx};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Reindex {
    total: u64,
}

#[kxed_task::task]
impl NormalTask for Reindex {
    async fn run(self, ctx: &TaskCtx) -> Result<u64, AppErr> {
        let mut done = ctx.last_checkpoint::<u64>()?.unwrap_or(0);
        while done < self.total {
            reindex_batch(done).await?;
            done = (done + 1_000).min(self.total);
            ctx.checkpoint(&done).await?;
        }
        Ok(done)
    }
}

async fn reindex_batch(_from: u64) -> Result<(), AppErr> {
    Ok(())
}
# fn main() {}
```

一段做完到写下检查点之间崩溃时这一段会再做一次，段内的外部副作用仍用 `delivery_key()` 去重。条件还不满足时 `ctx.snooze_for(delay)?` 后返回 `Ok`，记录回到 `Scheduled`，`delay` 后以同一 attempt 再运行，不计重试，检查点照旧读回。进度编码后受声明的 `max_input` 约束，持久存储下随执行信封写进记录（写过进度的信封是格式 7），`#[task(encrypted)]` 的进度与输入一样只写密文；可用的上下文、错误与内存模式的行为见 [SPEC 第 7.4 节](../../docs/SPEC.md#74-deadlineretry-和幂等)。

提交、读取与控制错误的分类只有 `CallFailure` 一份实现（prelude 已匿名引入），错误类型上没有同名的 inherent 方法：`class()` 给出分类，只有确定没生效、稍后原样重试可能成功的错误（含存储 `Overloaded`）是 `NotExecuted`。`TaskSubmitError` 的 `may_have_executed()` 只对存储确认丢失（`CommitUnknown`）为 true，此时 `commit_unknown_id()` 给出 TaskId，应按它查询或用同一幂等键重提，而不是当作失败重做。在 `#[on(E, every_process)]` 订阅里提交得到的 `ForbiddenOrigin` 是写法问题，code 为 `task_origin_forbidden`（500，`Settled`），由这类订阅里 emit 触发的订阅沿用发布方来源，同样得到它；改法是改用缺省的 `#[on(E)]`、`#[on(E, durable)]`，或在发出 Event 的一侧提交。这些错误都实现 `From<_> for kxed_core::AppErr`：确定未执行的容量与关闭类为 503，确认丢失为 504 并带 `task_id`，请求本身非法为 4xx，存储内部错误为响应体固定 `internal error` 的 500，原文只写日志。

## 事务内提交

SQL 存储下 `ctx.submit(task).within(&txn).await?` 把接纳写进调用方的 sea-orm 事务：事务回滚则记录不存在，提交后才会被领取，Task 与业务写入同成同败。`.within` 只收 `&sea_orm::DatabaseTransaction`，传连接池或普通连接编译失败，与 `emit(..).within(..)` 同一约束。

限制与结局：

- 事务与 Task 存储（或注入的 SQL 存储）必须是同一个库、同一个 schema，sea-orm 版本与框架一致。
- 经 `kxed::App` 运行时，没写 `tasks.storage.url`、开了 `seaorm-*` 且 `database.url` 指向 SQL 库（内存 SQLite 除外）时 Task 存储就是业务库，只写 `database.url` 即可；都没有时 Task 存储是单独的 SQLite 文件 `kxed-tasks.sqlite`，业务数据在另一个库时把 `tasks.storage.url` 指到那个库。规则见 [配置参考](../../docs/CONFIGURATION.md) 的 `tasks.storage.url` 行。事务用 `kxed_task::storage::BeginWrite` 的 `db.begin_write()` 开（SQLite 上以 IMMEDIATE 开始，其他数据库等同 `begin()`）。
- 事务开在别的库上（方言、库或 schema 不同，同一服务器上另一个库里残留同名 Task 表也算；另一台 PostgreSQL 或 MySQL 服务器上的同名库也算，另一个 TiDB 集群上的同名库查不出来，见 [STORAGE.md](STORAGE.md#事务内接纳)）时，`.within` 返回 `TaskSubmitError::Storage(TaskStoreError::TransactionWrongDatabase)`（500，`Settled`，code `task_transaction_database_mismatch`），记录确定没有写入，重试同一个库不会成功。
- 调用方连接断开或语句因锁等待被拒时返回 `Unavailable`（503），调用方事务随之回滚。
- 不支持 `.cancellation`（返回 `InvalidOptions(TransactionLinkedCancellation)`）。
- 显式内存模式或 Redis 存储返回 `TransactionUnsupported`（500，code `task_transaction_unsupported`，文案写明改法）。
- SQL 存储不论按 `tasks.storage.url` 自建、经 `TaskService::with_storage` / `with_sql_storage` 传入还是经 `App::task_store` 注入都能加入事务。
- SQLite 下调用方事务持有写锁期间，Task 存储的写入等待 `busy_timeout`。Task 存储沿用 SQLite 业务库时，业务连接池与 Task 连接池争用同一个文件的写锁，Task 自己的 FIFO 写闸不覆盖业务写入；写入密集且不需要 `.within` 时，用 `tasks.storage.url` 把 Task 存储分到独立文件。
- handler 对外部系统的副作用仍要幂等。
- 包装 `SqlTaskStore` 的自定义存储转发 `TaskStore::sql_store()` 才能加入事务。

## 失败钩子与任务链

`NormalTask::failed` 对应 Laravel 的 `Job::failed`，`.then` 与 `.catch` 对应 `Bus::chain(..)->catch(..)`：

```rust
use kxed_core::{AppCtx, AppErr};
use kxed_task::{AppCtxTasks, NormalTask, TaskCtx, TaskFailure};
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct ImportOrders {
    batch: u64,
}

#[kxed_task::task]
impl NormalTask for ImportOrders {
    async fn run(self, _ctx: &TaskCtx) -> Result<u64, AppErr> {
        Ok(self.batch)
    }

    async fn failed(self, ctx: &TaskCtx, failure: TaskFailure<AppErr>) {
        tracing::warn!(batch = self.batch, origin = ?ctx.origin(), %failure, "order import failed");
    }
}

#[derive(Serialize, Deserialize)]
struct RebuildReport {
    batch: u64,
}

#[kxed_task::task]
impl NormalTask for RebuildReport {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

#[derive(Serialize, Deserialize)]
struct NotifyOperator {
    batch: u64,
}

#[kxed_task::task]
impl NormalTask for NotifyOperator {
    async fn run(self, _ctx: &TaskCtx) -> Result<(), AppErr> {
        Ok(())
    }
}

async fn import(ctx: &AppCtx, batch: u64) -> Result<(), AppErr> {
    ctx.submit(ImportOrders { batch })
        .then(RebuildReport { batch })
        .catch(NotifyOperator { batch })
        .await?;
    Ok(())
}
# fn main() {}
```

- `failed` 在 Task 结算为 `Failed`（含进入死信）后运行，参数是原 Task 的值与最终的 `TaskFailure`，`ctx.origin()` 是 `TaskOrigin::Failed(原 TaskId)`。impl 块里写了 `async fn failed` 时 `#[task]` 才登记钩子，手写 `TaskSpec` 要同时设 `FAILED_HOOK = true`。钩子不重试，钩子自己失败不再触发钩子；图的子任务失败同样运行子任务类型的 `failed`。
- `.then(next)` 在这一条 `Succeeded` 后提交 `next`，多次 `.then` 依次串成一条链；`.catch(fallback)` 在链上任一环结算为 `Failed` 或进入死信时提交，链上后面的环不再提交。Map 与 MapReduce 的 root 也接受 `.then` 与 `.catch`，图的整体结局就是这一批子任务的完成回调。
- `Cancelled`、`DeadlineExceeded` 与 `Lost` 不触发 `failed`、`.then` 或 `.catch`。
- 钩子记录与后继在提交时编码好，随前一环的信封持久化，前一环结算时与终态在同一次存储写入里接纳：内置 SQL 存储在同一个事务里，Redis/Valkey 在同一个脚本里。结算没有赢下（租约已失效）时一条也不写，因此每次最终失败只接纳一条钩子记录，后继不会重复也不会丢；接纳之后的执行是至少一次，handler 的外部副作用用 `TaskCtx::delivery_key()` 去重。
- `N>1` 时钩子记录与后继是共享存储里的普通记录，由任一有执行资格的进程领取，与提交方、前一环在哪个进程执行无关；结算方崩溃时前一环由下一个 owner 接管重跑，后继随那一次结算接纳。
- 需要持久 Task 存储：显式内存模式下注册写了 `failed` 的类型返回 `TaskRegisterError::FailedHookRequiresDurable`，带 `.then` 或 `.catch` 的提交返回 `TaskOptionsError::ChainNeedsStorage`。后继类型要在执行进程上注册，提交时按声明校验输入上限与互斥键；自定义 `TaskStore` 要覆盖 `finish_with` 才有同一写入的保证，缺省实现先结算再逐条接纳。
- 同一件事只保留一条待执行用唯一键 `.unique(key)` 或 `#[task(unique = "..")]`：同键那一条结束前（`.unique_until_started(key)` 与 `unique_until = "started"` 是开始执行前）再提交拿回它；客户端重发同一请求用幂等键 `.key(k)`，同键在保留期内一直拿回第一次的 Task；同一时刻只执行一条用 `#[task(exclusive = "..")]` 或 `.exclusive(key)`，`exclusive_policy = "skip"` 与 `.exclusive_or_skip(key)` 丢掉执行时撞上的重复。
- Map 与 MapReduce root 的 `TaskHandle::progress()` 按 root id 读批次进度 `BatchProgress`（总数、是否已 seal、成功、失败、取消），任一进程读到同一份。

## 多进程下的存储位置

`TaskPlugin` 按存储配置与进程拓扑提供 `storage::TaskStoreScope`：相对路径或内存 SQLite 在集群里每个进程各有一份队列与结果。启动时已在集群中（配置了 `fabric.seeds`）的进程在 build 阶段拒绝启动，此时尚未连接存储；单进程启动后才被加入集群的进程写一条 warn 并把 `kxed_task_storage_degraded` 置 1，不摘 readiness。显式内存模式经 Fabric 路由与 owner 查询，结果跨进程可见，不受这条约束。共享 PostgreSQL、MySQL、TiDB、Redis 或 Valkey 与绝对路径的 SQLite 文件不判分裂；确实需要按进程分裂时设 `fabric.allow_process_local = ["task_storage"]`。facade 默认 assembly 只在应用有 Task 声明时打开 Task 存储。

## 改名与遗留记录

存储记录按声明名字派生的 key 领取。改名或删除声明后，旧名字的未结束记录不会再被任何进程领取。改名时在新声明上写 `#[task(aliases = ["OldName"])]`，旧记录由新声明领取执行；两个声明认领同一个别名时启动前报错。`TaskPlugin` 启动时调用一次 `TaskStore::name_census()`，没有声明或别名认领的每组记录写一条 warn，提示补 `aliases` 或重新部署旧声明，并把条数写入 gauge `kxed_task_unregistered_name_records`；普查失败或超过 `storage_startup_timeout` 只写 warn，不拒绝启动。

## trace

`storage::TaskAdmission.trace` 记下提交时的 trace 上下文，SQL 存在可空列 `trace_parent`，Redis 存在记录的 `trace` 字段。执行端建 `task.run` span，并在其下建带 `task`、`task_id`、`attempt` 字段的 `task.attempt` span，handler 的日志都带这三个字段；在请求作用域里提交的 Task 另带 `request_id`（本机执行与持久记录领取后执行都带，持久记录把它存在执行信封里），以提交时的上下文为父节点，并以 follows-from 关联本次领取的 `task.claim` span；远端执行帧带上协调者 `task.run` 的上下文，接收端以它为父节点建同名 span。facade 未安装 trace 导出时只建本地 span，不传播上下文。

## 控制期限与轮询间隔

`TaskSettings::control_timeout` 与 `storage_poll_interval` 为 `None` 时分别取 1s、100ms 与 `storage_lease_duration / 3` 中较小者，读取用同名方法。显式值超过租期的三分之一时，校验以原字段名报错。

## 死信、优先级与队列

`#[task(dead_letter)]`、`#[task(priority = "..")]` 与 `#[task(queue = "..")]` 的合同见 [SPEC 第 7.11 节](../../docs/SPEC.md#711-死信优先级与队列分组)，存储侧的死信记录、优先级领取顺序与队列 lane 见 [STORAGE.md](STORAGE.md) 的「死信」「优先级与队列」两节，Redis 的 ready 与 dead 键布局见 [REDIS.md](REDIS.md)。

声明过的队列不用配置就存在：`TaskSettings::queues` 只用来给某个队列改并发或关闭领取，没有单独配置的声明队列并发取 `queues_default_concurrency`（`None` 跟随 `concurrency`）。配置了却没有任何声明使用的队列名在启动前失败，拼错的队列名因此不会静默生效。

设了重试的 Normal Task 在 `config check` 预检与启动时各检查一次，结论只取决于声明与是否有持久存储：没写 `dead_letter` 的列进一条 warn，重试耗尽后的失败只按 `tasks.results.ttl` 留存；重试策略不是 `idempotent()` 档的列进另一条 warn，结果未知的失败不会重试。`Tasks::retention_warnings` 返回同一份清单。

## 在自己的路由里处理死信

日常处理用内建的 `task dead list/retry/purge` 命令。要在应用自己的 HTTP 路由里做同样的事时，经 facade 的 `ctx.tasks()?` 取 `TaskService`，一次请求重放一页：

<!-- 不编译：facade 写法，AppCtx 的 tasks() 与 kxed::task 路径由 kxed facade 提供 -->
```rust,ignore
async fn replay_dead(
    ctx: AppCtx,
    Query(query): Query<kxed::task::DeadLetterQuery>,
) -> Result<Json<kxed::task::DeadLetterReplay>, AppErr> {
    let service = ctx.tasks()?;
    Ok(Json(service.requeue_dead_letters(query).await?))
}
```

`requeue_dead_letters(query)` 一次重放一页死信（`?name=` 填 `T::NAME`，省略为全部，`limit` 缺省 64），返回已重放的 `(旧 id, 新 TaskId)`、记录解不开而没能重放的条目（`failed`，它们仍是死信，不影响同页其余条目），以及下一页的起点 `next`。调用方把 `next` 作为下一次请求的 `?after=`，为 `null` 时这一轮已处理完。第一页不带 `after`，由框架按存储时钟定下这一轮：重放后再次失败的记录不算进这一轮。每次调用至多处理 `limit` 条，耗时上界为数个 `tasks.control_timeout`，所以能放进 HTTP handler。

存储不可用、超时这类整库错误发生在第一条之前时这次调用返回错误；重放过部分条目之后才发生时返回已重放的部分，错误放在 `interrupted`，`next` 指向第一条没处理的死信，带它接着请求不会重复重放。上面的 handler 原样返回这一页，这时状态码仍是 200：调用方不能只看状态码，`interrupted` 不为 `null` 时按存储故障退避，再带 `next` 接着请求。全量重放用 `task dead retry --all`，不在 HTTP 路由里循环。

`T::NAME` 来自 `TaskSpec`，facade 的 prelude 不带它，用到 `NAME` 的文件先写 `use kxed::task::TaskSpec;`。`DeadLetterCursor` 在 `Query` 与 `Json` 里是一个不透明字符串，原样往返。只重放一条时用 `requeue_dead(id)`，`id` 与 `lookup_task` 一样可以是 `TaskId` 或它的文本，文本不合法返回 400 `task_invalid_id`。

要先看原因再决定时用 `dead_letters(query)` 分页列出：每页至多 `limit` 条（默认 64，最大 256），`page.next` 为 `Some` 时从它接着翻，翻页同样停在第一页定下的这一轮。每条死信的 `failure` 给出最后一次失败的 code 与文本；整页读取超过 `tasks.control_timeout` 时没读完的条目是 `None`，重读这一页即可。durable 订阅的投递名字都是 `kxed.event.durable`，文本里写明订阅者与 Event，先按它判断原因修好了再重放。

`purge_dead(ids)` 让死信立即过期，一次至多 256 个 id，同样收 `TaskId` 或文本。`limit` 或 id 数越界返回 400 `task_invalid_page`，上限常量是 `kxed::limits::MAX_DEAD_LETTER_PAGE`。`backlog()` 统计共享存储里未结束的记录数，每项的 `name` 同样是 `T::NAME`，死信条目的 `name` 也一样，按声明过滤时与它比较。`DeadLetterPage`、`DeadLetterReplay` 与 `TaskBacklog` 都实现 `Serialize`，运维路由直接返回 `Json(page)`：id 是文本，死信时刻是 `failed_at_ms` 毫秒。

## 运行期队列控制与互斥键

`TaskService::pause_queue(name)`、`pause_queue_for(name, duration)`、`resume_queue(name)` 与 `set_queue_concurrency(name, Some(n) | None)` 在运行中暂停、恢复队列或覆盖它的并发，`queue_states()` 列出每个队列的状态；运维命令是 `task queue pause <queue> [--for 10m]`、`task queue resume <queue>`、`task queue update <queue> --concurrency <n>`（`--reset-concurrency` 撤销覆盖）与 `task queue list`。暂停的队列不再领取、不再开始执行，在执行的照常完成。`maintenance()` 与 `set_maintenance(..)` 读写应用的维护状态，供 HTTP 维护 stage 使用，不影响 Task 与 Cron。

`ctx.submit(task).exclusive("account:42")` 让同键的 Task 同一时刻至多执行一条，后到的等前一条结束；`.exclusive_or_skip("account:42")` 让后到的那一条在轮到执行时直接以 `Cancelled` 结束，handler 不运行。声明处 `#[task(exclusive = "account:{account_id}")]` 用 Task 自己的字段拼出键，加 `exclusive_policy = "skip"` 改为后一种处置；提交处 `.exclusive(key)` 只换键、处置沿用声明，`.exclusive_or_skip(key)` 换键并改为 `Skip`，`.exclusive_or_queue(key)` 换键并改为排队，唯一键的 `.unique(key)`、`.unique_until_started(key)` 与 `.unique_until_finished(key)` 同理；Cron occurrence 不带互斥键。互斥要靠持久存储看到其他进程在执行什么：显式内存模式注册声明了 `exclusive` 的 Task 时返回 `TaskRegisterError::ExclusiveRequiresDurable`（`config check` 预检同一结论），提交处带互斥键时返回 `TaskOptionsError::ExclusiveNeedsStorage`；声明的 `unique` 同理返回 `UniqueRequiresDurable`。

`#[task(rate = "60/1m", global_concurrency = 2)]` 是全集群的限额：每个窗口合计至多开始 60 条，同时至多 2 条在执行。dispatcher 把声明的 `ClaimLimit` 放进 `TaskClaim::limits`，存储在领取时判定，超限的记录留在队列里，不计 attempt；显式内存模式注册时返回 `TaskRegisterError::LimitRequiresDurable`。合同见 [SPEC 第 7.11 节](../../docs/SPEC.md#711-死信优先级与队列分组)。

| 状态 | 位置 | `N>1` 的语义 |
| --- | --- | --- |
| 队列暂停、并发覆盖、维护状态 | 共享控制行（SQL `kxed_task_control`、Redis `:control`） | 每个进程按 `storage_poll_interval` 读回并应用，写入方立即生效，其余进程至多晚一个轮询间隔；带期限的暂停按存储时钟到期 |
| 并发覆盖的数值 | 同上 | 是每个进程各自的上限，不是全集群合计 |
| 互斥键占用 | SQL 控制表里的占用行、Redis `:exclusive` | 全集群同键至多一条持有租约在执行；持有者崩溃后在租约到期时让出 |
| 全局并发名额与限速窗口 | SQL 控制表的名额行与计数行、Redis `:slots:<声明>` 与 `:rate:<声明>` | 全集群合计；名额随租约续期，持有者崩溃后在租约到期时让出；窗口按存储时钟 |
| 唯一键 | SQL 控制表的唯一键行、Redis `:unique` | 全集群同键至多一条处在挡住新提交的阶段；判定看持有者记录此刻的状态 |
| `consume`、`running`、`configured` | 进程内 | `queue_states` 与 `task queue list` 描述执行这条命令的进程 |
| 显式内存模式的控制行 | 进程内 | 只对本进程生效；互斥键、唯一键与限额不可用 |
| 没有打开 Task 存储时的维护状态 | `TaskPlugin::with_maintenance_storage(config)` 给出的 SQL 库的共享控制表 `kxed_task_control`（默认 assembly 对沿用的业务库打开，只建这张表），没有时是工作目录下的 `kxed-maintenance` 文件（`TaskPlugin::with_local_maintenance`） | 共享控制表与 Task 存储的控制行一样对共用这个库的全部进程生效，服务进程每秒读一次，不随 `tasks.storage.poll_interval`；文件只有同一台机器、同一工作目录的进程每个 `tasks.storage.poll_interval`（缺省 100ms）读一次，facade 的 `down` 与 `up` 在多进程配置下据 `TaskService::local_maintenance_file()` 拒绝执行；没有 Task 声明与 durable 订阅时，沿用的业务库与缺省 SQLite 文件都不作 Task 存储打开 |

存储协议见 [STORAGE.md](STORAGE.md) 的「队列控制与互斥键」，Redis 的键布局见 [REDIS.md](REDIS.md)。

## 单进程调度上限

本机 Normal handler 的 future 都在 scheduler 的一个 Tokio task 内 poll，`concurrency` 限制并发数而不是并行度：单个 Task 中长时间不让出的同步计算会占住这个 task，同一进程内的其他 handler 与调度一起停顿。handler 需要 CPU 密集计算时应交给 `spawn_blocking` 或独立线程池，并在 `.await` 处让出；吞吐需求超过单核 poll 能力时增加进程数，`N>1` 的执行面按核数横向扩展。

scheduler 每轮只扫描可能到期的对象：ready 队列缓存排队项最早截止时刻的下界，cron 缓存最早 due 并在任何 schedule 或 record 写入时失效，没有写入且未到期的空转轮次不再全量扫描。

## 多进程下的 Cron

持久 Cron 由具有 scheduling 资格的进程扫描共享数据库，事务同时提交 occurrence、Task 和游标。计划在重启后继续触发，积压按 misfire 策略处理，`CatchUp` 按有界批次补跑。下面的 `CronOwnership`、HRW 和跳过策略只适用于未安装存储的显式内存模式。

`CronOwnership` 有三个取值。`Owned` 表示本进程是这条 schedule 当前应该触发的进程。`Foreign` 表示 owner 是别人，本进程只推进 cursor 不触发。`Unavailable` 表示候选集为空或判定暂时不可得（例如 Fabric 尚未 primed），此时既不触发也不推进 cursor，记录经 `defer_for_placement` 推迟到下一轮重判，不丢弃。`Unavailable` 也不写 `last_ownership`：候选集暂时不可得不代表归属真的变了，下一次确定结果要与上一次确定结果比较，否则会比较出一次假迁移。

cursor 落后不止一个 instant 时按缺省的 `CronMisfire::Latest` 合并：只触发不晚于当前时刻的最后一个 occurrence，更早的积压计一次 skip。`Foreign` 进程用同样的合并推进 cursor，只是不触发。

`N=1` 走 `LocalCronPlacement`，恒为 `Owned`。

显式内存模式的命名计划（`declare_cron`）id 由内容与名字共同派生，名字与声明时刻随模板宣告；每个进程对同名计划只保留声明时刻最新的一条，旧的经取消协议停掉，语义与持久模式的按名替换一致，细节见 [SPEC 第 7.5 节](../../docs/SPEC.md#75-trigger-和-cron-occurrence)。

## 模块地图

提交的 builder `Submit` 与 Cron 计划参数 `IntoCronSchedule` 在 `src/submit/`，`TaskHandle` 在 `src/handle.rs`，`TaskOutputError` 在 `src/output_error.rs`。`TaskService` 的方法按职责分在 `src/service/` 下：

| 文件 | 内容 |
| --- | --- |
| `mod.rs` | 构造、注册、`lookup_task`、指标渲染 |
| `admission/` | 即时、定时与延时提交的接纳与共用的提交前校验 |
| `persistence.rs` | `with_storage`、持久接纳记录构造与持久提交 |
| `outbox.rs` | `with_sql_storage` 与 `.within(&txn)` 的事务内接纳 |
| `chain.rs` | `.then` 与 `.catch` 的一环按声明校验并编码，留到前一环结算时接纳 |
| `control/` | handle 的 `status`、结果读取、`cancel` 与远端控制；`queues.rs` 的队列暂停与并发调整，`rows.rs` 的控制行读写，`maintenance.rs` 的维护状态与快照，`maintenance_file.rs` 是没有打开存储时的本地维护文件 |
| `inspect.rs` | 只凭 id 读与取消的 `inspect_any`、`cancel_any` |
| `dead/` | 死信列表、重投、清理与按声明计数的 `dead_census` |
| `cron/` | `schedule_cron`、`declare_cron`、`declare_app_cron`、`check_cron_declaration`、`cron_schedules`、`cron_schedules_by_name`、运维列表的一页 `cron_schedule_page`、立即触发 `trigger_cron`、`lookup_cron`、`App::cron` 的启动对账 `retire_undeclared_app_crons` 与 Cron 控制 |
| `lifecycle.rs` | drain、shutdown 与 supervisor |
| `remote.rs` | 远端执行入口 `accept_remote_execution` 与带发帧进程的 `accept_remote_execution_from` |

`task list/show/cancel`、`task dead list/retry/purge`、`task queue pause/resume/update/list` 与 `cron list/run` 运维命令在 `src/commands/`，用 `#[derive(Command)]` 声明、owner 是 `TaskPlugin`。死信命令的 `--all` 逐页处理，一次运行至多 10000 条：`list` 与 `retry` 没处理完时结果带 `next`，用 `--all --after <next>` 接着跑；`purge` 没清完时结果的 `more` 为 true，重跑同一条命令接着清。`retry` 与 `purge` 被存储错误打断时先输出已处理的部分，再按那个错误退出。`task cancel --all` 按名字或队列取消还没开始执行的 Task，同样一次至多 10000 条，结果的 `more` 为 true 时重跑。

`cron list` 按计划 id 分页（`--limit` 缺省 64、最大 256），全部声明的计划合在一页里，后面确有计划时结果才带 `next`，用 `--after <next>` 接着读。存储里有、本 binary 已经没有声明的计划（声明被删除或改了版本）同表列出，`status` 列是 `undeclared`，其余是 `declared`；它们在这里不会触发，`cron run` 对它们报 `SchemaMismatch`。SQL 后端一条查询取全局前 `limit` 条，Redis/Valkey 读跨声明的 id 索引，两者都列遗留计划；Redis/Valkey 上早于这个索引写入、声明已删除的计划不在索引里，列不出来，见 [REDIS.md](REDIS.md)。`--task` 收声明名、别名或遗留计划存下的名字：声明名与别名列这个声明在主名与各别名下存下的计划，task 列写主名；遗留名列存储里这个名字的计划。代码里同一页由 `TaskService::cron_schedule_page(task, after, limit)` 返回。`cron run` 的实参是计划 id 时只读那一条计划；写 `<task>/<name>` 时只翻该 Task 的计划，`<task>` 也可以是遗留名；裸名字翻全部计划，只认有声明的那些。跨声明的读取受 `tasks.storage.startup_timeout` 约束，与 `stat` 的 Cron 一段相同。

执行面在 `src/runtime/`（内存队列、worker、图协调）与 `src/durable/`（存储领取、租约、结算、时钟观测，结算时接纳的钩子与后继在 `followers.rs`）；存储协议与后端在 `src/storage/`；错误类型与分类在 `src/error/`；重试策略在 `src/options/retry/`。

完整合同见仓库 `docs/SPEC.md` 的 Task 章节。API 文档在本地用 `cargo doc --locked -p kxed-task --open` 生成。
