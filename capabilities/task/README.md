# kxed-task

`kxed-task` 是 kxed 唯一的 Task capability crate，也是 Task 语义的唯一 owner。它拥有 declaration registry、trigger、mode、queue、Cron owner、Map/MapReduce coordinator、result ledger、幂等预留和 drain，通过唯一的 `TaskPlugin` 接入 Plugin lifecycle。Cron、Map 和 MapReduce 都不是独立 Plugin。

本 crate 不依赖 `kxed-fabric`。多进程放置经 `kxed-core` SPI（`src/adapter.rs` 的 `TaskRouteAdapter`）由 facade 私有 assembly 反向注入。业务 API 不暴露 `NodeId`、`Dest`、`tell` 或 `ask`：`N=1` 时 `LocalTaskAdapter` 只返回本机 route，跳过 socket 与 Fabric frame，同一份业务代码在 `N>1` 下换成远端 route，写法不变。

应用可以直接依赖本 crate 并注册 `TaskPlugin`，也可以用 `kxed` facade 的默认 assembly，两条路径使用同一个 `TaskPlugin` 合同。

```toml
kxed-task = "0.1"
```

## 声明与提交

用 `#[task(...)]` 声明，`kind` 必须大于 `kxed_fabric::KIND_RESERVED`（31）且在进程内唯一；经 facade 时 `kind` 可省略，由类型路径派生。

```rust
use kxed_task::{NormalTask, TaskContext, TaskFuture, TaskOptions, TaskService};

#[kxed_task::task(mode = "normal", output = (), error = String, max_input = 4096, max_result = 4096, kind = 6100)]
struct DeliverReport {
    uid: String,
    report: String,
}

impl NormalTask for DeliverReport {
    fn run(self, _ctx: TaskContext) -> TaskFuture<'static, Result<(), String>> {
        Box::pin(async move { Ok(()) })
    }
}

async fn dispatch(service: &TaskService) -> Result<(), Box<dyn std::error::Error>> {
    let task = DeliverReport { uid: "u1".into(), report: "done".into() };
    task.submit(service, TaskOptions::new(4096)?).await?;
    Ok(())
}
```

宏为每个声明生成四个入口：`submit` 立即入队，`submit_at` 在绝对时刻触发，`submit_after` 在相对延迟后触发，`schedule_cron` 注册 schedule。它们分别对应 `InstanceTrigger::Now`、`At`、`After` 与 `CronSchedule`。

`TaskMode` 有三种：`Normal` 单次执行，`Map` 扇出子任务，`MapReduce` 在子任务全部落定后再跑 reduce。Map 与 MapReduce 的子任务归属、准入与结果回收由 `graph` 模块处理，不由业务维护。

## 生命周期与可观测状态

`TaskStatus` 是 11 个状态：`Scheduled`、`Queued`、`Running`、`Mapping`、`WaitingChildren`、`Reducing`、`Succeeded`、`Failed`、`Cancelled`、`DeadlineExceeded`、`Lost`。`Lost` 表示执行进程消失且结果无法确认，不是重试中。

`TaskOptions` 控制单次提交：`with_deadline` 绝对截止、`with_timeout` 单次尝试超时、`with_retry` 重试策略、`with_idempotency_key` 幂等键、`with_affinity` 放置亲和、`with_cancellation` 取消令牌。上限是硬约束，超出即 `TaskOptionsError`：重试至多 16 次、退避至多 1 小时、单次尝试与总执行各至多 24 小时、幂等键至多 256 字节、结果编码至少 64 字节。

## 容量与背压

`TaskSettings` 的每一项都是容量上限，不是建议值，超限时提交失败而不是无界堆积。ready 与 scheduled 队列各有 item 数与字节数两个维度，scheduled 另有 `scheduled_horizon` 限制最远可排多久。`running_concurrency` 限本机并发，`remote_running_concurrency` 单独限远端派发。result ledger 由 `result_items`、`result_bytes` 与 `result_ttl` 三者共同回收。幂等预留由 `idempotency_items` 与 `idempotency_key_bytes` 限制。

Cron 侧另有六项：`cron_schedules`、`cron_occurrences`、`cron_scan_limit`、`cron_catch_up_limit`、`cron_transfer_limit` 与 `scheduling_enabled`。图任务侧六项以 `graph_` 前缀限制子任务数量、载荷与在途数。

## 多进程下的 Cron

`CronOwnership` 有三个取值。`Owned` 表示本进程是这条 schedule 当前应该触发的进程。`Foreign` 表示 owner 是别人，本进程只推进 cursor 不触发。`Unavailable` 表示候选集为空或判定暂时不可得（例如 Fabric 尚未 primed），此时既不触发也不推进 cursor，记录经 `defer_for_placement` 推迟到下一轮重判，不丢弃。`Unavailable` 也不写 `last_ownership`：候选集暂时不可得不代表归属真的变了，下一次确定结果要与上一次确定结果比较，否则会比较出一次假迁移。

落后太多时由 `cron_catch_up_limit` 截断，超出限额的 occurrence 计入 skip 而不是逐个补触发。

`N=1` 走 `LocalCronPlacement`，恒为 `Owned`。

完整合同见仓库 `docs/SPEC.md` 的 Task 章节。API 文档：https://docs.rs/kxed-task
