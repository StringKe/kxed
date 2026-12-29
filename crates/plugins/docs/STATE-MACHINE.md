# 业务状态机

[官方插件](README.md)

本页用订单支付演示状态流转。第一次付款应把 `draft` 改成 `paid`，同一请求重试应复用结果。可运行示例见[状态机教程](../../../docs/guide/26-state-machine.md)。

## 快速接入

```toml
[dependencies]
kxed = { git = "https://github.com/StringKe/kxed.git", branch = "main", features = ["state-machine", "seaorm-sqlite"] }
```

示例使用 SQLite。设置 `database.url` 后，先注册 `SeaOrmPlugin::new()`，再注册 `StateMachinePlugin::new()`。只做单机测试时可省略数据库，使用默认内存存储。

```toml
# config/state_machine.toml
backend = "database"
backend_timeout = "5s"
max_history_per_entity = 256
```

用 `StateKey` 和 `EventKey` 定义持久化名称。下例只允许草稿订单执行付款。

<!-- 不编译：应用侧经 kxed 主包接入示例 -->
```rust,ignore
use kxed::plugins::state_machine::{
    EventKey, FireOptions, MachineDefinition, StateKey,
};
use kxed::prelude::*;

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum OrderState {
    Draft,
    Paid,
}

impl StateKey for OrderState {
    fn as_str(&self) -> &str {
        match self {
            Self::Draft => "draft",
            Self::Paid => "paid",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "draft" => Some(Self::Draft),
            "paid" => Some(Self::Paid),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum OrderEvent {
    Pay,
}

impl EventKey for OrderEvent {
    fn as_str(&self) -> &str {
        match self {
            Self::Pay => "pay",
        }
    }

    fn from_str(raw: &str) -> Option<Self> {
        match raw {
            "pay" => Some(Self::Pay),
            _ => None,
        }
    }
}

async fn pay_order(ctx: &AppCtx, order_id: &str, payment_id: &str) -> Result<String, AppErr> {
    let def = MachineDefinition::<OrderState, OrderEvent, ()>::builder("order", OrderState::Draft)
        .transition(OrderState::Draft, OrderEvent::Pay, OrderState::Paid)
        .build()?;
    let sm = ctx.state_machine()?.bind(def);
    sm.create_if_absent(order_id, ()).await?;
    let outcome = sm
        .fire(order_id, OrderEvent::Pay, FireOptions::new().with_key(payment_id))
        .await?;
    Ok(outcome.to.as_str().to_owned())
}
```

这里的 `Pay` 只推进订单状态。实际收款由应用完成。服务端应先核实支付结果，再用真实交易标识触发流转。

## 事件、并发与幂等

`MachineDefinition` 的状态和事件名会写入存储。部署新版本时保留已持久化名称的解析逻辑。用 `definition().to_mermaid()` 查看状态图，`allowed_events` 和 `can_transition` 查询定义中存在的路径。执行时还会检查同步或异步条件，分别通过 `guarded_transition` 和 `async_guarded_transition` 注册。

| 操作或结果 | 如何处理 |
| --- | --- |
| 首次处理交易 | 用 `with_key(payment_id)` 绑定本次业务动作。可通过 `with_actor` 和 `with_metadata` 保存操作人与审计信息，`with_next_data` 更新状态机数据 |
| 同一实体、同一事件和相同键 | 返回原转移结果，`outcome.idempotent_replay` 为真，不重复执行提交后回调 |
| 同一实体把同一个键用于不同事件 | 返回 409 `IdempotencyConflict`。检查调用方的键分配，避免给不同业务动作复用同一交易标识 |
| 目标状态不支持该事件 | 返回 409 `InvalidTransition`。例如新键重复支付已付款订单。先用 `load` 确认当前状态 |
| 操作要求指定版本 | 用 `with_expected_version(version)`。版本过期或并发写入冲突时返回 409 `VersionConflict`。重读后再判断操作是否仍适用 |
| 守卫拒绝 | 返回 422 `GuardRejected`，先修正业务条件 |

用 `history(order_id, 50, None)` 查看最近的转移记录，下页传入上一页最小版本号作为 `before_version`。行为边界见[幂等与版本测试](../src/state_machine/tests/invariants.rs)。

## 存储适配器（Adapter 模式）

使用内置后端时由 `StateMachinePlugin::new()` 读取配置。要直接读写业务表字段，实现 `StateMachineStore`，改用 `StateMachinePlugin::adapter(custom)`。**使用自定义适配器时必须移除显式的 `state_machine.backend`**，否则[启动预检](../src/state_machine/plugin.rs)会拒绝配置。

| `backend` 取值 | 存储 | 启用条件 |
| --- | --- | --- |
| `memory`（默认） | `MemoryStateMachineStore` | `state-machine`。进程重启丢失记录，集群默认拒绝启动 |
| `database` | `SqlStateMachineStore` | `state-machine` 和对应 `seaorm-*` 驱动。注册 `SeaOrmPlugin` 并设置 `database.url` |
| `redis` | `RedisStateMachineStore` | `state-machine-redis` 或 `cluster-backends`。注册 `RedisPlugin` 并设置 `redis.url`（支持单机、主备、Sentinel 和 Cluster） |

SQL 后端启动时按当前表名执行迁移，默认使用 `kxed_sm_instances` 和 `kxed_sm_transitions`。多应用共用数据库时，可以用 `with_table_prefix` 或 `with_tables` 分开表名。重复或非法表名会在启动时被拒绝。

## 外部 SQL 事务协同

1. 用 SeaORM 开启业务事务 `tx`，在事务中更新业务表。
2. 调用 `BoundMachine::fire_in_tx(&tx, ...)`，保留返回的 `PendingTxTransition`。状态与审计日志会写入同一事务。
3. `tx.commit().await?` 成功后执行 `pending.run_hooks().await?`。回滚则丢弃 `pending`，跳过回调。

需要在同一事务创建或读取实例时，使用 `create_in_tx`、`load_in_tx`。以下片段复用示例里的 `sm`，假设实例已经创建。

<!-- 不编译：应用侧已创建订单状态实例，业务写入与错误映射由应用提供 -->
```rust,ignore
let db = ctx.db()?;
let tx = kxed::plugins::seaorm::begin_transaction(&db).await?;
let pending = sm.fire_in_tx(
    &tx,
    order_id,
    OrderEvent::Pay,
    FireOptions::new().with_key(payment_id),
).await?;
tx.commit().await?;
let outcome = pending.run_hooks().await?;
```

`on_after_transition` 在状态落库后执行。若返回 `HookFailed`，先查状态和历史，再补偿失败的回调。已提交的流转不会自动撤销。需要跨进程重试的通知可在同一业务事务内[登记通知](NOTIFY.md#快速接入)。提交和回滚示例见 [SQL 事务测试](../src/state_machine/tests/sql_tx.rs)。

## 多步骤流程

发布、迁移这类由多步外部操作组成的任务，用绑定在同一状态机上的 `Flow`：运行与每一步的状态、输入输出摘要、错误和时间都存在状态机实例数据里，沿用上面的存储适配器、乐观锁与审计历史。可运行示例见[发布流程示例](../../../crates/kxed/examples/release-flow/main.rs)，从仓库根目录运行 `cargo run --locked -p kxed --features state-machine-sql,seaorm-sqlite --example release-flow`。

<!-- 不编译：应用侧已取得状态机句柄，业务动作由应用提供 -->
```rust,ignore
use kxed::plugins::state_machine::{
    FlowDefinition, FlowError, StepCtx, StepDone, StepEffect, StepFailure, StepStatus,
};

fn release_flow() -> Result<FlowDefinition, FlowError> {
    FlowDefinition::builder("release")
        .step("snapshot", StepEffect::ReadOnly, |ctx: StepCtx| {
            Box::pin(async move {
                let commit = ctx.input["commit"].clone();
                Ok(StepDone::new(json!({ "sha": commit })).with_input(json!({ "commit": commit })))
            })
        })
        .step("upload", StepEffect::ExternalWrite, |ctx| {
            Box::pin(async move {
                let key = ctx.idempotency_key();
                upload_artifact(&key, &ctx.output("snapshot").unwrap()).await?;
                Ok(StepDone::new(json!({ "key": key })))
            })
        })
        .fan_out(
            "deploy",
            |_| Box::pin(async move { Ok(list_targets().await?) }),
            |children| {
                children
                    .step("assemble", StepEffect::Idempotent, |ctx| {
                        Box::pin(async move { assemble(&ctx).await.map(StepDone::new) })
                    })
                    .step("switch", StepEffect::ExternalWrite, |ctx| {
                        Box::pin(async move { switch_traffic(&ctx).await.map(StepDone::new) })
                    })
            },
        )
        .build()
}

async fn start(ctx: &AppCtx) -> Result<(), AppErr> {
    let flow = ctx.state_machine()?.flow(release_flow()?)?;
    flow.create("rel-42", json!({ "commit": "3f9c2a1" })).await?;
    match flow.run("rel-42").await {
        Ok(snapshot) => tracing::info!(status = ?snapshot.status, "release finished"),
        Err(FlowError::Busy { .. }) => tracing::warn!("另一个执行者正在运行这次发布"),
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

async fn approve(ctx: &AppCtx) -> Result<(), AppErr> {
    let flow = ctx.state_machine()?.flow(release_flow()?)?;
    flow.resume("rel-42", "alice").await?;
    Ok(())
}
```

### 规则与状态

| 场景 | 行为 |
| --- | --- |
| 步骤记录 | 每条 `StepRecord` 保存 `status`（`pending`/`running`/`succeeded`/`failed`）、`effect`、`attempts`、`input`、`output`、`error`、`started_at_unix_ms` 与 `finished_at_unix_ms`，与运行状态同一次 CAS 落库 |
| 可自动重试的步骤 | `StepEffect::ReadOnly` 和 `StepEffect::Idempotent` 在同一轮内自动重试，默认最多 3 次，用 `.max_attempts(n)` 调整，间隔由 `.retry_delay(..)` 设置 |
| 写外部资源的步骤 | `StepEffect::ExternalWrite` 失败后立即停住，不自动重试；`run` 再次调用返回 `NeedsResume` |
| 人工续跑 | `resume(run_id, actor)` 只能用于 `Failed`，把失败步骤改回待做并清零本轮重试额度，从该步骤继续；已成功的步骤不重做，`actor` 写入审计历史 |
| 取消 | `cancel(run_id, actor)` 在无人执行或租约已过期时立即生效；执行中则记录 `cancel_requested`，当前步骤结束后停下，不打断在途外部写入 |
| 单执行者 | `run` 通过状态机 CAS 抢占租约；同一时刻其他实例拿到 `Busy`。租约默认 30 秒，执行中每三分之一租期续租一次，可用 `.lease(..)` 调整 |
| 执行者丢失 | 租约过期后新的 `run` 接管：停在执行中的读或幂等步骤回待做并重试；停在写外部资源步骤则标为失败（`error` 说明结果未知），等待人工确认 |
| 按目标展开 | `fan_out(name, discover, children)`：`discover` 只读地返回目标列表并落库，每个目标按顺序展开子步骤记录，ID 为 `<扇出步骤>/<目标>/<子步骤>`，状态互相独立；失败后续跑只从失败的子步骤继续 |
| 幂等键 | `StepCtx::idempotency_key()` 返回 `{run_id}/{step_id}`，同一运行同一步骤的所有尝试和续跑保持不变，供外部系统去重 |

存储后端沿用状态机：`memory` 进程重启丢失记录，`database`（`state-machine-sql`，SQLite/PostgreSQL/MySQL/TiDB）与 `redis`（`state-machine-redis`，`valkey` 为别名）可跨重启、跨实例查询与续跑。`Flow` 没有单独的配置段或独立后端。

`FlowError` 映射到 `AppErr`：`flow_not_found` 404，`flow_busy`、`flow_needs_resume`、`flow_invalid_state`、`flow_lease_lost` 409，`flow_actor_required` 422。流程定义无效和步骤不存在返回 500 `flow_error`。底层状态机返回的错误沿用状态机自己的状态码和错误码，例如版本冲突返回 409 `state_machine_version_conflict`。`create` 对同一 `run_id` 幂等，返回已有记录。

### 在 Fly 后台展示与触发续跑

`flow.status(run_id)` 返回 `FlowSnapshot`，可直接投影为后台的资源列表或详情字段：运行状态、`current_step()`、每条 `StepRecord` 的状态与错误、`cancel_requested`、`lease_owner`。按[Fly 自定义页面](../../livecell/docs/FLY.md#pagecontract-与运行时壳层)注册只读页，用 `FlyTable` 列出步骤。

「续跑」「取消」挂成页面动作：在 `PageContract::actions()` 声明 `ResourceAction::page("resume")` 并加 `.popconfirm("确认从失败步骤续跑？")`，在 `authorize_action` 里只放行状态为 `Failed`（或 `Running` 且租约已过期）的运行，在 `run_action` 里取当前操作人作为 `actor`。续跑会执行到结束，可能超过页面请求时限，按[页面动作调用 kxed 能力](../../livecell/docs/LIVECELL.md#页面动作调用-kxed-能力)在 `call` 里提交后台任务，由任务调用 `flow.resume(run_id, actor)`，页面刷新时重新读取 `flow.status`。任务与页面实例都要绑定同一个共享状态机后端；`memory` 后端无法在多实例后台间共享运行状态。

## 配置

| 键 | 默认 | 含义 |
| --- | --- | --- |
| `state_machine.backend` | `memory` | 仅用于 `StateMachinePlugin::new()`，自定义适配器不得显式配置 |
| `state_machine.backend_timeout` | `5s` | 单次存储操作超时，范围 `1ms..=5m` |
| `state_machine.max_history_per_entity` | `256` | 内存与 Redis 后端单实体最大历史条数，范围 `1..=10000` |
| `state_machine.redis_key_prefix` | `kxed:sm` | Redis 键前缀，`1..=128` 字节且不含空白字符；与状态机名、实体 ID 经 `escape_hash_tag` 转义后以 `{<machine>:<entity_id>}` 绑定实例、历史和幂等键到同一 Cluster 槽位 |
