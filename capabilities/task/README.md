# kxed-task

`kxed-task` 是 kxed 唯一的 Task capability crate，也是 Task 语义的唯一 owner。它拥有 declaration registry、trigger、mode、queue、Cron owner、Map/MapReduce coordinator、result ledger、幂等预留和 drain，通过唯一的 `TaskPlugin` 接入 Plugin lifecycle。Cron、Map 和 MapReduce 都不是独立 Plugin。

本 crate 不依赖 `kxed-fabric`。多进程放置经 `kxed-core` SPI（`src/adapter.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入。业务 API 不暴露 `NodeId`、`Dest`、`tell` 或 `ask`：`N=1` 时 `LocalTaskAdapter` 只返回本机 route，跳过 socket 与 Fabric frame，同一份业务代码在 `N>1` 下换成远端 route，写法不变。

应用可以直接依赖本 crate 并注册 `TaskPlugin`，也可以用 `kxed` facade 的默认 assembly，两条路径使用同一个 `TaskPlugin` 合同。

`TaskPlugin::with_storage` 和 `TaskService::with_storage` 为 Normal、Map、MapReduce 的 Now、At、After、Cron 接入持久执行，SQL adapter 支持应用选择的 SQLite、PostgreSQL 和 MySQL。共享同一存储的进程自动领取任务，并保留重试进度、图状态、结果与取消状态。MapReduce 恢复 mapper 完成态并重新读取有序子结果。Cron 计划恢复后分批补跑已到期 occurrence，触发事务同时提交任务与游标。`lookup_schedule::<T>(id).await` 在内存与持久模式下使用相同异步入口。连接、幂等、fencing、容量及模式边界见 [Task 存储协议](STORAGE.md)。`TaskService::new` 和 facade 默认 assembly 使用进程内队列。

```toml
kxed-task = "0.1"
```

## 声明与提交

用 `#[task(...)]` 声明，`kind` 必须大于 `kxed_fabric::KIND_RESERVED`（31）且在进程内唯一；经 facade 时 `kind` 可省略，由类型路径派生。

```rust
use kxed_task::{NormalTask, TaskContext, TaskFuture, TaskOptions, TaskOutcome, TaskService};

#[kxed_task::task(mode = "normal", output = u64, error = String, max_input = 4096, max_result = 64, kind = 6100)]
struct Sum {
    values: Vec<u64>,
}

impl NormalTask for Sum {
    fn run(self, _ctx: TaskContext) -> TaskFuture<'static, Result<u64, String>> {
        Box::pin(async move {
            self.values.into_iter().try_fold(0_u64, |total, value| {
                total.checked_add(value).ok_or_else(|| "sum overflow".to_owned())
            })
        })
    }
}

async fn sum(service: &TaskService) -> Result<u64, Box<dyn std::error::Error>> {
    let handle = Sum { values: vec![1, 2, 3] }.submit(service, TaskOptions::new(64)?).await?;
    match handle.result().await?.as_ref() {
        TaskOutcome::Succeeded(total) => Ok(*total),
        outcome => Err(format!("sum failed: {outcome:?}").into()),
    }
}
```

宏为每个声明生成四个入口：`submit` 立即入队，`submit_at` 在绝对时刻触发，`submit_after` 在相对延迟后触发，`schedule_cron` 注册 schedule。它们分别对应 `InstanceTrigger::Now`、`At`、`After` 与 `CronSchedule`。

`TaskMode` 有三种：`Normal` 单次执行，`Map` 扇出子任务，`MapReduce` 在子任务全部落定后再跑 reduce。Map 与 MapReduce 的子任务归属、准入与结果回收由 `graph` 模块处理，不由业务维护。

`TaskContext::app()` 读取实际执行进程的 typed state 和 config。Map 与 Reduce 用 `context.task().app()` 访问同一个入口。`TaskPlugin` 注入所在 App 的状态，远端执行注入接收进程的状态，不传输 service 实例，也不继承 HTTP request 或 identity。独立 assembly 可用 `TaskService::with_app_state(settings, state)` 注入业务依赖。

## 生命周期与可观测状态

`TaskStatus` 是 11 个状态：`Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing`、`Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`。进程内队列的 scheduler 异常退出时，本机将未完成任务结算为 `Lost`；coordinator 进程消失后，其他进程返回 `OwnerUnavailable` 或 `NotFound`。持久模式以数据库终态为准，未提交终态的任务在租约到期后可被其他进程恢复。

`TaskPlugin` 在 drain 阶段等待已接纳任务，并在窗口耗尽时取消和等待自有 handler 退出。该阶段是 completion barrier，把 Task 清理放在全部 plugin 的 shutdown 之前。零预算退出仍执行清理，超时与 owner 故障通过 lifecycle error 返回；远端 handler 未能在 join 窗口内析构时报告超时，不把 abort 信号视为完成。

`TaskOptions` 控制单次提交：`with_deadline` 绝对截止、`with_timeout` 总执行时限、`with_retry` 重试策略、`with_idempotency_key` 幂等键、`with_affinity` 放置亲和、`with_cancellation` 取消令牌。单次尝试时限由 `RetryPolicy::with_attempt_timeout` 设置。上限是硬约束，超出即 `TaskOptionsError`：总尝试至多 16 次、退避至多 1 小时、单次尝试与总执行时限各至多 24 小时、幂等键至多 256 字节、结果编码至少 64 字节。

## 容量与背压

进程内队列按 `TaskSettings` 限制容量，等待容量超过 admission deadline 时提交失败。ready 与 scheduled 队列各有 item 数与字节数两个维度，scheduled 另有 `scheduled_horizon` 限制最远可排多久。`running_concurrency` 限本机并发，`remote_running_concurrency` 单独限远端派发。result ledger 由 `result_items`、`result_bytes` 与 `result_ttl` 三者共同回收。进程内幂等预留由 `idempotency_items` 与 `idempotency_key_bytes` 限制。持久模式按这些容量恢复本机执行记录，数据库排队总量由数据源配额约束。

Cron 侧另有六项：`cron_schedules`、`cron_occurrences`、`cron_scan_limit`、`cron_catch_up_limit`、`cron_transfer_limit` 与 `scheduling_enabled`。图任务侧六项以 `graph_` 前缀限制子任务数量、载荷与在途数。

## 多进程下的 Cron

`CronOwnership` 有三个取值。`Owned` 表示本进程是这条 schedule 当前应该触发的进程。`Foreign` 表示 owner 是别人，本进程只推进 cursor 不触发。`Unavailable` 表示候选集为空或判定暂时不可得（例如 Fabric 尚未 primed），此时既不触发也不推进 cursor，记录经 `defer_for_placement` 推迟到下一轮重判，不丢弃。`Unavailable` 也不写 `last_ownership`：候选集暂时不可得不代表归属真的变了，下一次确定结果要与上一次确定结果比较，否则会比较出一次假迁移。

落后太多时由 `cron_catch_up_limit` 截断，超出限额的 occurrence 计入 skip 而不是逐个补触发。

`N=1` 走 `LocalCronPlacement`，恒为 `Owned`。

完整合同见仓库 `docs/SPEC.md` 的 Task 章节。API 文档：https://docs.rs/kxed-task
