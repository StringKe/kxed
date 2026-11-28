# Task 能力（`kxed-task`）

> 属于 [kxed](https://crates.io/crates/kxed) 全栈 Rust 后端框架生态：[官网](https://kxed.dev) | [在线文档](https://kxed.dev/docs) | [源码仓库](https://github.com/StringKe/kxed) | [主包 crates.io](https://crates.io/crates/kxed)

`kxed-task` 提供持久后台任务（`Normal`、`Map`、`MapReduce`）与 `Cron` 周期调度，负责任务准入、队列消费、失败重试、死信留存与停机排空。在 `kxed` 主包中已默认装配本能力，直接通过 `use kxed::prelude::*;` 即可用 `#[task]` 声明并用 `ctx.submit` 提交任务。

深入合同见 [TASK 合同](docs/TASK.md)、[存储协议](docs/STORAGE.md)、[Redis/Valkey 存储](docs/REDIS.md) 与 [后台任务教程](../../docs/guide/04-tasks.md)。

## 快速上手

业务应用直接使用主包 `kxed = "0.0.1-alpha"` 即可（SQL 或 Redis 持久化按需开启 `task-sqlite`、`task-postgres`、`task-mysql` 或 `task-redis`，见[仓库 README 快速开始](../../README.md#快速开始)）。单独依赖底层 crate 时在 `Cargo.toml` 中声明：

```toml
[dependencies]
kxed-task = "0.0.1-alpha"
```

在 trait 实现上标注 `#[task]` 即可声明任务，输出与错误类型自动从 `run` 签名推断（属性参数见 [TASK 第 1 节](docs/TASK.md#1-封闭类型和声明)，跨进程名字与 `aliases` 见 [SPEC 第 7.12 节](../../docs/SPEC.md#712-跨进程名字与改名)）：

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
```

## 核心入口

| 入口 | 作用 |
| --- | --- |
| `#[task]`、`NormalTask`、`MapTask`、`MapReduceTask` | 声明单次任务、分片映射任务与流式归约任务 |
| `AppCtxTasks`、`Submit`、`TaskHandle` | 链式提交（`ctx.submit`）、批量提交（`ctx.submit_all`）、按 ID 回查（`ctx.lookup_task`）、等待输出或取消 |
| `CronSchedule`、`CronHandle` | 注册按内容去重的 `schedule_cron` 或按名称对账替换的 `declare_cron` |
| `TaskCtx`、`MapCtx`、`ReduceCtx` | 读取执行端状态与配置、获取恒定去重键 `delivery_key()`、写入 `checkpoint` 与推迟 `snooze_for` |
| `TaskPlugin`、`TaskService`、`TaskStore` | 装配 SQL（SQLite / PostgreSQL / MySQL / TiDB）、Redis / Valkey 或显式内存存储，提供死信与队列控制接口 |

## 声明与提交

日常提交、回查与上下文使用的核心规则：

- **链式与批量提交**：`ctx.submit(task)` 默认立即入队，支持 `.at(time)`、`.after(delay)`、`.key(k)`、`.retry(..)`、`.timeout(..)`、`.deadline(..)`、`.priority(..)`、`.affinity(..)`、`.cancellation(..)` 与 `.max_result(bytes)`；同类型批量提交 `ctx.submit_all(tasks).await?` 单次最多 1000 条且原子接纳（见 [SPEC 第 1.1 节](../../docs/SPEC.md#11-能力边界)）。
- **单次提交上限**：总尝试最多 16 次，退避上限 1 小时，单次尝试（`RetryPolicy::with_attempt_timeout`）与总 `deadline` 各最多 24 小时，幂等键 1..=256 字节（越界回 `task_invalid_idempotency_key`），`.max_result` 至少 64 字节且只能比声明值收紧。
- **读取结果与回查**：`handle.output().await?` 等待终态并取出输出（`Cancelled` 转 409 `task_cancelled`，`DeadlineExceeded` 转 504 `task_deadline_exceeded`，`Lost` 转 502 `task_lost`），完整分支调 `handle.outcome()`；`ctx.lookup_task::<T>(id)` 接收 `TaskId` 或 32 位十六进制字符串（非法回 400 `task_invalid_id`）。
- **三种模式与审计传递**：`Normal` 单次执行，`Map` 扇出子任务，`MapReduce` 在子任务完成后读取持久化的 `self` 字段做流式归约；`TaskCtx` 经 `AppCtxAccess` 读取接收端 `AppState`（不跨进程传请求身份），并沿用提交方的 `current_actor()`（无作用域为 `system`，Cron 为 `cron`）。
- **禁止来源拦截**：在 `#[on(E, every_process)]` 订阅内提交任务或 Cron 会直接返回 500 `ForbiddenOrigin`（`task_origin_forbidden`），防止按节点数 N 倍重复入队。

## 生命周期与可观测状态

- **12 种状态（`TaskStatus`，序列化为 snake_case）**：`Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing`、`Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost` 与死信 `Dead`。持久执行与显式内存模式的边界见 [SPEC 第 7 节](../../docs/SPEC.md#7-taskresult-dispatch-和-event)。
- **停机排空屏障**：`TaskPlugin` 在停机 `drain` 阶段先于业务插件等待在途任务，并为后续插件预留四分之一总停机窗口（至少 1s，划分见 [STORAGE.md](docs/STORAGE.md)）；触发时刻晚于窗口的内存任务标为 `Cancelled`，持久任务立即归还租约供存活节点接管。
- **链路追踪与脱敏指标**：`TaskAdmission.trace` 自动跨存储传递调用方 trace 上下文，执行端建立 `task.run` 与 `task.attempt` span；指标 `kxed_task_attempt_total{outcome}` 与 `kxed_task_panic_total{phase}` 不记录业务载荷或 panic 原文。
- **控制期限与轮询约束**：`TaskSettings::control_timeout` 与 `storage_poll_interval` 缺省分别取 `1s`、`100ms` 与 `storage_lease_duration / 3` 的较小值，显式配置超过租期三分之一时启动报错。

## 容量与背压

进程内队列由 `TaskSettings` 按条数与字节数双维限流（含 ready/scheduled 队列、result 保留区、`concurrency` / `remote_concurrency`、幂等预留、9 项 `cron_*` 配额与 9 项 `map_*` 配额）。各子系统容量满时统一归类为可重试的 `NotExecuted`：

| 错误 | 触发条件 | 等待行为 | HTTP 与错误码 | 指标 |
| --- | --- | --- | --- | --- |
| `TaskSubmitError::AdmissionTimeout` | ready 或 scheduled 队列满 | 等至 `admission_timeout` | 503 `task_admission_timeout` | `kxed_task_reject_total{reason="timeout"}` |
| `TaskSubmitError::ResultsFull` | 结果保留区满 | 不等待 | 503 `task_result_capacity_exceeded` | `kxed_task_reject_total{reason="results_full"}` |
| `TaskStoreError::Overloaded` | 连接池/许可/group commit 饱和，或 Redis 返 `BUSY`/`OOM` | 队列满与服务端拒绝不等；连接与许可等至期限 | 503 `task_storage_busy` | `kxed_task_reject_total{reason="overload"}` |
| 远端执行 `Busy` | 接收端队列或并发额度不足 | 不等待 | 普通选路回落本机；亲和选路交 `RetryPolicy` | `kxed_task_remote_execute_total{outcome="fallback"\|"affinity_unavailable"}` |
| Resident / dispatch `Busy` | 实体槽位、信箱或发送预算已满 | 不等待 | 503 `resident_busy` / 503 | `kxed_resident_*_reject_total` |

`TaskStoreError::Overloaded` 细分：SQLite / MySQL 为 group commit 队列满或批次前超时；PostgreSQL / TiDB 为取许可或开启事务前超时；连接池满且等待超时计 `Overloaded`（池未满但建连失败仍为 `Unavailable`）；Redis 的 `LOADING` 按结果未知处理（见 [Redis 存储](docs/REDIS.md#服务器繁忙与写满)）。

## 重试与错误分类

每次尝试失败后先映射为 `FailureClass`，再按 `class.can_retry(policy.is_idempotent())` 决定是否重试：

| 单次尝试结果 | `FailureClass` | 不重试或重试耗尽后的终态 `TaskFailure` |
| --- | --- | --- |
| 亲和目标拒绝、停机或请求未送达 | `NotExecuted` | `NotExecuted { attempt }` |
| 远端超时/断连、本机 attempt 超时或 handler panic | `Indeterminate` | `Indeterminate { attempt }`、`AttemptTimeout { attempt }` 或 `Panic` |
| [Task 中间件](#task-中间件)返回错误 | 跑 handler 前按原分类，跑完后 `NotExecuted` 升为 `Indeterminate` | `NotExecuted { attempt }` 或 `Indeterminate { attempt }` |
| 载荷编解码失败或当前版本无法解释的记录 | `Settled` | `Codec`（无法解释的未知格式记录为 `Unreadable`） |
| handler 返回 `Err(E)` | `E::class()`（未实现 `CallFailure` 时按 `Indeterminate`） | 首次即终局为 `Business(E)`，重试耗尽为 `RetryExhausted { attempts, last }` |

- **两档重试策略**：`RetryPolicy::fixed`、`exponential`、`steps` 默认只重试 `NotExecuted`；叠加 `.idempotent()`（或 `#[task(retry = "at_least_once")]`）后同时重试 `Indeterminate`，此时外部副作用必须用 `ctx.delivery_key()` 去重。
- **退避抖动与交还**：退避支持指数增长或最多 16 步自定义序列（封顶 1 小时），并叠加最多 25% 的确定性抖动；持久任务遇目标停机先交还记录，同一 attempt 连续交还 8 次才按上表结算。提交遇到 `TaskSubmitError::CommitUnknown`（HTTP 504 带 `task_id`）时，用 `commit_unknown_id()` 回查或带原 `.key` 重提。

## Task 中间件

实现 `TaskMiddleware` 并通过 `App::new().task_middleware(..)` 注册，即可为全部 `NormalTask` 挂载前置检查与后置收尾（按注册顺序由外向内包裹）：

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
```

前置检查返回 503 时 `next.run()` 未执行，本次尝试归为 `NotExecuted` 并触发重试，详见 [TASK 第 4 节](docs/TASK.md#4-deadlineretry-和幂等)。

## 业务检查点

大批量处理任务可通过 `ctx.checkpoint(&progress)` 持久化阶段进度，崩溃接管或重试时从 `ctx.last_checkpoint()` 续跑；外部条件未就绪时调用 `ctx.snooze_for(delay)?` 推迟重跑且不扣减重试次数：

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
```

检查点数据受 `max_input` 限制（开启 `#[task(encrypted)]` 时自动加密落盘），段内外部副作用仍须使用 `delivery_key()` 去重。

## 事务内提交

SQL 存储下调用 `ctx.submit(task).within(&txn).await?`（事务须经 `kxed_task::storage::BeginWrite` 的 `db.begin_write()` 开启），可将任务接纳写入当前业务事务，实现同提交同回滚：

- **同库自动复用**：未显式配置 `tasks.storage.url` 且业务启用了非内存 SQL `database.url` 时，Task 自动复用业务库；若传入异库事务则返回 500 `TransactionWrongDatabase`（`task_transaction_database_mismatch`，详见 [STORAGE.md](docs/STORAGE.md#事务内接纳)）。
- **后端与选项限制**：Redis 或显式内存模式不支持 `.within`，调用返回 500 `TransactionUnsupported`（`task_transaction_unsupported`）；事务内提交不可连用 `.cancellation`（否则返回 `TransactionLinkedCancellation`）。

## 失败钩子与任务链

`NormalTask::failed` 定义任务最终失败后的单次兜底回调，提交链上的 `.then` 与 `.catch` 串联跨进程持久任务链：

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
```

- **触发时机**：`failed` 钩子与 `.catch` 仅在结算为 `Failed`（含进入死信）时触发，`.then` 在 `Succeeded` 后推进，`Cancelled`、`DeadlineExceeded`、`Lost` 不触发后继；两者均要求持久存储，由存储事务或 Lua 脚本随终态原子接纳。
- **三种去重互斥键分工**：防同一业务事项重复入队用 `.unique(key)` / `#[task(unique = "..")]`；防客户端网络重发用幂等键 `.key(k)`；保证全集群同键串行或冲突跳过用 `.exclusive(key)` / `.exclusive_or_skip(key)`。

## 在自己的路由里处理死信

死信、优先级与队列分组规则见 [TASK 第 8 节](docs/TASK.md#8-死信优先级与队列分组)（持久重试任务未配 `dead_letter` 或 `idempotent()` 时启动会输出提醒 warn）。除内建 CLI `task dead list/retry/purge` 外，业务管理接口可经 `ctx.tasks()?` 分页查询与重放死信：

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

- **分轮游标重放**：首页省略 `after` 锁定本轮时间上界（默认每页 64 条，上限 `MAX_DEAD_LETTER_PAGE` = 256，超限回 400 `task_invalid_page`），后续凭返回的 `next` 翻页直至 `null`；单条重放调 `requeue_dead(id)`，清理调 `purge_dead(ids)`。
- **断点续跑**：处理部分条目后若遇存储故障，返回 `Ok` 并在响应中携带 `interrupted` 与断点 `next`；`durable` 事件进入死信时的声明名统一为 `kxed.event.durable`。

## 运行期队列控制、多进程与模块地图

`TaskService` 提供 `pause_queue`、`pause_queue_for`、`resume_queue`、`set_queue_concurrency`、`queue_states()` 与 `set_maintenance(..)`（对应 CLI `task queue` 与 `down` / `up`）。多进程（`N>1`）下各状态的共享范围如下：

| 状态项 | 存储位置 | 多进程（`N>1`）语义 |
| --- | --- | --- |
| 队列暂停、并发覆盖、HTTP 维护状态 | 共享控制行（SQL `kxed_task_control`、Redis `:control`） | 写入进程立即生效，其余进程按 `storage_poll_interval` 同步 |
| 并发覆盖数值 | 同上 | 作用于每个进程各自的本地并发上限，非全集群总和 |
| 互斥键（`exclusive`）与唯一键（`unique`） | 共享控制表或 Redis 对应键 | 全集群跨进程互斥或防重；显式内存模式不支持 |
| 全集群限速（`rate`）与 `global_concurrency` | 共享控制表名额/窗口行或 Redis `:slots` / `:rate` | 全集群合计配额，超限留在队列等待而不消耗尝试次数 |
| 未启用 Task 存储时的维护状态 | 业务库 `kxed_task_control` 或本地 `kxed-maintenance` 文件 | 无共享 SQL 库时本地文件仅作用于同目录进程，集群模式下 `down` / `up` 拒绝执行 |

多进程与工程维护补充：

- **存储一致性与改名认领**：开启了 `fabric.discovery.mode` 或配置了 `fabric.seeds` 时禁止使用内存或相对路径 SQLite（确需独立队列须显式设 `fabric.allow_process_local = ["task_storage"]`）；任务改名后添加 `#[task(aliases = ["OldName"])]` 认领存量记录，未认领记录在启动时计入 `kxed_task_unregistered_name_records`。
- **单进程并发与多进程 Cron**：本机 Normal 任务在单个 scheduler 协程内并发轮询，CPU 密集任务应放入 `spawn_blocking` 或横向扩容进程数；持久 Cron 通过共享存储事务竞争触发，显式内存模式按 HRW `CronOwnership` 选主触发（见 [TASK 第 5 节](docs/TASK.md#5-trigger-和-cron-occurrence)）。
- **源码与 CLI 批处理**：核心代码按 `src/submit/`、`src/runtime/`、`src/durable/`、`src/storage/` 与 `src/commands/` 组织；`task dead ... --all` 与 `task cancel --all` 单次最多处理 10000 条，`cron list` 与 `cron run` 支持查看遗留 `undeclared` 计划与手动触发。

## 本地验证

```bash
cargo test --locked -p kxed-task
cargo doc --locked -p kxed-task --no-deps
```
